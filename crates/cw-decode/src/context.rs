//! Revision of a finished transmission with a language scorer (T8.5).
//!
//! The decoder keeps the log-probabilities of the output frames of the current transmission.
//! When the transmission ends (1.5 s of blanks, or the 60 s limit) a CTC beam search with the
//! scorer runs over them. The result never replaces the raw text silently: it is reported as a
//! [`Revision`] that carries both, and it is dropped when it is acoustically much worse than raw.
//!
//! With a second reader ([`ContextBuf::second`]) a transmission of which the network is not sure is read again from its sound, and
//! that text is the one of the revision; with `SecondConfig::by_hand` one that a hand keyed also when the network is sure. With
//! [`ContextBuf::in_parts`] it reads a transmission in short parts while that goes on, so that its text comes soon (T67.29).

use crate::jobs::{AfterJobs, Step, MAX_PENDING};
use crate::neural::WORD_OVER_QUIET_FRAMES;
use crate::second::{
    before_thanks, dots, Border, End, HeardCalls, Job, SecondReader, Sound, Trust,
};
use cw_core::consts::VOCAB;
use cw_core::decoder::{ChannelMemory, Revision, Transmission};
use cw_core::score::callsign_shaped;
use cw_core::timing::out_time;
use cw_core::token::{decode, BLANK, SPACE};
use cw_lang::revised::match_map;
use cw_lang::{beam_search, ctc_log_prob, ctc_places, CallBook, MemoryScorer, Scorer};
use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;

/// Output frames per second (stride 4 of the 250 feature frames per second).
const OUT_FPS: f64 = 62.5;
/// A transmission ends after this many frames without a non-blank token (1.5 s).
pub const END_BLANK_FRAMES: u64 = 94;

/// Output frames without a character (3 s) after which a transmission ends also while the key is still heard ([`Sound::is_keyed`], T67.79).
pub const KEYED_BLANK_FRAMES: u64 = 188;
/// A transmission longer than this (60 s) is cut at the next blank frame ...
pub const MAX_FRAMES: usize = 3750;
/// ... and in any case after this many frames (8 s more), which bounds the memory.
pub const HARD_MAX_FRAMES: usize = 4250;
/// Target length of a segment of a transmission cut by [`ContextBuf::rolling`] (T48.2): 500 output
/// frames, 8.0 s at 62.5 frames a second. A shorter segment is never cut; the end of the
/// transmission ends it as before.
pub const ROLL_TARGET_FRAMES: usize = 500;
/// A segment of at least this many frames (10.0 s) is cut at the nearest blank frame, whichever
/// it is, without waiting for the end of a run of blanks.
pub const ROLL_HARD_FRAMES: usize = 625;
/// Safeguard: a segment that reaches this many frames (10.88 s) is cut even without a blank frame.
/// Practically unreachable (a character of the slowest speed the decoder reads has blanks inside
/// it, far apart from 55 frames); it only bounds the buffer when the model gives no blank at all.
pub const ROLL_FORCE_FRAMES: usize = 680;
/// A run of blank frames is a word boundary when the peak of the space probability in it
/// (`exp` of the log-softmax of the `SPACE` column) is at least this much.
pub const ROLL_SPACE_PROB: f32 = 0.05;
/// A run of blank frames longer than this many dots (dot = 1.2 / WPM s, the speed set with
/// [`ContextBuf::set_wpm`]) is a word boundary too; the last resort, since the length of a silence
/// between CTC labels is unreliable (T47.2c). Without a speed this rule does not apply.
pub const ROLL_GAP_DOTS: f64 = 4.5;
/// With [`ContextBuf::in_parts`] (T67.29): a part is looked for when so many frames (5.0 s) have come since the last cut ...
pub const PART_LONGEST_FRAMES: usize = 312;
/// ... it is not shorter than this (2.0 s) ...
pub const PART_SHORTEST_FRAMES: usize = 125;
/// ... and at least so many frames (0.64 s) after its end have been heard: the second reading needs them for its last character.
pub const PART_AFTER_FRAMES: usize = 40;
/// No part is cut while the last so many frames (0.72 s) are blank: the transmission may be about to end.
const PART_QUIET_FRAMES: usize = 45;
/// Without a gap to cut at, a part ends at the first blank frame after this many (6.5 s), and after 55 more at any.
const PART_HARD_FRAMES: usize = PART_LONGEST_FRAMES + 94;
const PART_FORCE_FRAMES: usize = PART_HARD_FRAMES + 55;
/// A text that may be keyed by hand is corrected early only where the mean confidence of the network is below this: a part tells the second
/// reader less than a segment, which costs strong stations characters, above all behind the CW filter of a receiver.
const CLEARLY_UNSURE: f64 = 0.80;
/// Parts that may wait for readings made elsewhere: more than fit in [`ROLLING_HORIZON_S`], after which they are left out.
const PARTS_PENDING: usize = 8;
/// Searches of a channel on the air that may run at once on threads, in place of [`MAX_PENDING`]: most only wait for the one before them.
const LIVE_THREADS: usize = 16;
/// With [`SecondConfig::later_sound`](crate::second::SecondConfig::later_sound) (T74.1b) a segment or a part of a conversation is searched and read
/// when so many frames after it have come (2.0 s): a character at its end is heard with the sound on both sides ...
const LATER_FRAMES: usize = 125;
/// ... the search has as many frames before it, too ...
const EARLIER_FRAMES: usize = 125;
/// ... and a segment ends so much sooner (1.0 s) than [`ROLL_TARGET_FRAMES`] ...
const LATER_TARGET_LESS: usize = 62;
/// ... and at most so much sooner (1.5 s) than [`ROLL_HARD_FRAMES`] and [`ROLL_FORCE_FRAMES`]. It waits no longer than until so many frames have come
/// since it began: its text has as much time until [`ROLLING_HORIZON_S`] as that of a segment of [`ROLL_HARD_FRAMES`] without this.
const LATER_HARD_LESS: usize = 94;
const LATER_LONGEST_FRAMES: usize = ROLL_HARD_FRAMES;
/// Speed (WPM) for the length of a gap as long as nobody knows that of the station.
const PART_WPM: f64 = 20.0;
/// A revision is dropped when its acoustic log-probability is this much below the raw one.
pub const MAX_AM_LOSS: f32 = 3.0;
/// How far behind the stream a revision may still change text, seconds (T48.3; M48, the
/// hard limit): with [`ContextBuf::rolling`] on, the engine drops and counts a revision whose first
/// frame is older than this when it is handed out, and never reports it.
pub const ROLLING_HORIZON_S: f64 = 12.0;
/// A segment or a part on the air waits for its second reading until so long before that (s); then the first reading stays (T67.33e).
const HORIZON_MARGIN_S: f64 = 0.25;
/// Transmissions whose rows are kept for the caller (oldest dropped beyond this).
pub const MAX_KEPT_ROWS: usize = 8;
/// Ends of transmissions kept in [`Ends::joined`]; each is asked for soon after.
const MAX_JOINED: usize = 8;
/// Default beam width (prefixes kept per frame) of the revision search; see
/// [`ContextBuf::search_width`].
pub const DEFAULT_BEAM: usize = 16;
/// Default number of hypotheses kept by the revision search.
pub const DEFAULT_N_BEST: usize = 3;
/// Bonus of a word that the channel's memory holds (T38.4, stage 4), paid once per word. A word
/// that is also in the callsign book gets only the bigger of the two bonuses (see [`MemoryScorer`]).
pub const MEMORY_BONUS: f32 = 2.0;
/// The memory holds the words of the transmissions that ended within this many seconds of stream
/// time (not of the clock) before the transmission being revised.
pub const MEMORY_WINDOW_S: f64 = 600.0;
/// Most words the memory of a channel holds; the oldest are dropped first.
pub const MEMORY_MAX: usize = 64;

/// The log-probability rows of one finished transmission, for a caller that scores hypotheses
/// itself (`CallPosterior`, T21.7; P2). Nothing is kept unless [`ContextBuf::keep_rows`] asks for it.
pub use cw_core::decoder::TransmissionRows;

/// A stretch of a transmission that is over and waits for the rows after it ([`LATER_FRAMES`]).
struct Held {
    rows: Vec<f32>,
    start: u64,
    last: u64,
    end: End,
    /// Whether it is only a part of a segment ([`Sound::is_early`]).
    early: bool,
    /// Whether it is a part after which the segment goes on (T67.79).
    part_ends: bool,
}

/// Buffer of the current transmission and the revisions made so far.
pub struct ContextBuf {
    scorer: Arc<dyn Scorer>,
    rows: Vec<f32>,
    start: u64,
    last: u64,
    revisions: Vec<Revision>,
    /// Every finished transmission with its final text (revised or not).
    transmissions: Vec<Transmission>,
    /// Beam searches running on their own threads: they must not stall the audio processing.
    jobs: AfterJobs<Tag, Outcome>,
    /// Keep a copy of the rows of every finished transmission for [`ContextBuf::take_rows`].
    keep_rows: bool,
    kept: Vec<TransmissionRows>,
    /// Beam width of the revision search (see [`ContextBuf::search_width`]).
    beam: usize,
    /// Hypotheses kept by the revision search.
    n_best: usize,
    /// Whether the channel's memory is on (see [`ContextBuf::memory`]); off, nothing below is used.
    memory_on: bool,
    /// A word the memory never takes (the expedition call of a DX profile, T38.4 stage 4): its bonus
    /// would add to the callsign book's, which the context already pays for (see [`ContextBuf::memory_skip`]).
    memory_skip: Option<String>,
    /// Callsign book of the callsign scorer of the context, for the memory (see [`MemoryScorer`]).
    memory_book: Option<Arc<CallBook>>,
    /// Bonus of the callsign scorer for a word of `memory_book`.
    memory_book_bonus: f32,
    /// Words of the finished transmissions of this channel with their end times (stream seconds),
    /// oldest first, each word once (see [`ContextBuf::remember`]).
    memory: VecDeque<(f64, String)>,
    /// Cut a long transmission into segments (see [`ContextBuf::rolling`]); everything below is
    /// used only with it on.
    rolling: bool,
    /// Speed of the channel in WPM for the rule of [`ROLL_GAP_DOTS`] (see [`ContextBuf::set_wpm`]).
    wpm: Option<f64>,
    /// Rows of the segments of the current transmission that were already cut off.
    done_frames: usize,
    /// Segments of the current transmission handed to a search so far.
    seg_no: usize,
    /// The last word that the network wrote in the transmissions before the one that goes on (T67.80).
    word_before: Vec<u8>,
    /// Trailing rows of `rows` that are blank (argmax) according to the `blank_run` of the caller.
    tail_blank: usize,
    /// Number of the current transmission (group of segments).
    group: u64,
    /// The scorer of the current transmission, fixed when its first segment is searched, so that
    /// the memory it holds does not depend on the threads (see `submit_segment`).
    group_scorer: Option<Arc<dyn Scorer>>,
    /// Transmissions whose segments are not all collected yet.
    groups: Vec<Group>,
    /// Number given to the next transmission or segment handed to a search, counted over the whole stream (T48.3).
    next_seq: u64,
    /// Number of the one whose result is released next: the results leave in this order.
    out_seq: u64,
    /// Results that came back before an earlier one did, by number: the revision of a segment if any, and the channel time at
    /// which the transmission or segment ends.
    finished: BTreeMap<u64, (Option<Revision>, f64, Border)>,
    /// What is known about the words at the ends of the transmissions (see [`ContextBuf::word_end`]).
    ends: Ends,
    /// End (channel time) of the last one released: everything before it is searched and handed out.
    settled_s: Option<f64>,
    /// The part of `settled_s` that [`ContextBuf::take`] has handed out with its revisions.
    handed_s: Option<f64>,
    /// The value of `handed_s` that [`ContextBuf::take_settled`] has reported.
    reported_s: Option<f64>,
    /// The value of `handed_s` that [`ContextBuf::take_judged`] has reported.
    judged_s: Option<f64>,
    /// The second reader and the sound kept for it (see [`ContextBuf::second`]).
    sound: Option<Sound>,
    /// Cut a transmission into short parts for the second reader (see [`ContextBuf::in_parts`]).
    parts: bool,
    /// One of many channels (see [`ContextBuf::one_of_many`]), and one that ends while the others go on.
    many: bool,
    hurried: bool,
    /// How sure the network is of the rows since the last cut; only in parts, for texts that may be keyed by hand.
    trust: Option<Trust>,
    /// Rows of the segment that is going on that were cut off as early parts; only with `trust`.
    early_frames: usize,
    /// Whether a stretch waits for the rows after it, those that wait, and the last rows before the first of them.
    later: bool,
    held: VecDeque<Held>,
    earlier: Vec<f32>,
    /// The first row after the last cut of the sound.
    earlier_from: u64,
    /// The row where the word began that the last cut lies inside, and the rows that the segment counts of a word that it has taken over (T67.79).
    inside_from: Option<u64>,
    taken_frames: usize,
    /// The rows since the key was down ([`ContextBuf::heard_key`]).
    key_quiet: u64,
}

/// Whether the word before the end of a transmission is over there ([`ContextBuf::word_end`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WordEnd {
    Over,
    /// The next text goes on with it.
    GoesOn,
    /// The next text will tell.
    Waits,
}

/// The ends of transmissions whose last word may be the first piece of a callsign of a slow hand (T67.74).
#[derive(Default)]
struct Ends {
    /// The time of the last row that came.
    now_s: f64,
    /// When the stretches begin that are searched and not released, in their order.
    begins: VecDeque<f64>,
    /// The end that waits for the next text, and until when that one has to begin (channel time).
    waits: Option<(f64, f64)>,
    /// The ends over which a word goes on, until somebody has asked for them; the oldest first.
    joined: VecDeque<f64>,
}

impl Ends {
    /// The next text in the order, which ends at `t_end`, has told `border`.
    fn release(&mut self, t_end: f64, border: Border) {
        self.begins.pop_front();
        if let Some((end, _)) = self.waits.take().filter(|_| border.joined) {
            self.joined.push_back(end);
            if self.joined.len() > MAX_JOINED {
                self.joined.pop_front();
            }
        }
        self.waits = border.open_s.map(|until_s| (t_end, until_s));
    }
}

/// What is searched, a transmission or one of its segments, and what the ordered release of the results needs to know about it.
#[derive(Clone, Copy)]
struct Tag {
    /// The transmission (group of segments) and the number of the segment in it; `None` = a whole transmission.
    part: Option<(u64, usize)>,
    /// Number over the whole stream.
    seq: u64,
    /// Channel time at which it ends (`out_time` of its last frame).
    t_end: f64,
}

/// The segments of one transmission collected so far; composed into a [`Transmission`] when the
/// transmission has ended and all its segments are in.
struct Group {
    id: u64,
    parts: Vec<(usize, Transmission)>,
    /// Segments whose search panicked (the transmission is then not reported, as for one search).
    lost: usize,
    /// Number of segments, known when the transmission has ended.
    total: Option<usize>,
}

/// What the search of one transmission gives: its final text, the revision if any, and what the text tells about the words at its borders.
type Outcome = (Transmission, Option<Revision>, Border);

/// `log_softmax` of one frame of logits, appended to `out`.
fn push_log_softmax(logits: &[f32], out: &mut Vec<f32>) {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !max.is_finite() {
        out.extend(std::iter::repeat_n(f32::NEG_INFINITY, logits.len()));
        return;
    }
    let lse = max + logits.iter().map(|&v| (v - max).exp()).sum::<f32>().ln();
    out.extend(logits.iter().map(|&v| v - lse));
}

impl ContextBuf {
    /// A buffer that revises with `scorer`.
    pub fn new(scorer: Arc<dyn Scorer>) -> Self {
        ContextBuf {
            scorer,
            rows: Vec::new(),
            start: 0,
            last: 0,
            revisions: Vec::new(),
            transmissions: Vec::new(),
            jobs: AfterJobs::new(),
            keep_rows: false,
            kept: Vec::new(),
            beam: DEFAULT_BEAM,
            n_best: DEFAULT_N_BEST,
            memory_on: false,
            memory_skip: None,
            memory_book: None,
            memory_book_bonus: 0.0,
            memory: VecDeque::new(),
            rolling: false,
            wpm: None,
            done_frames: 0,
            seg_no: 0,
            word_before: Vec::new(),
            tail_blank: 0,
            group: 0,
            group_scorer: None,
            groups: Vec::new(),
            next_seq: 0,
            out_seq: 0,
            finished: BTreeMap::new(),
            ends: Ends::default(),
            settled_s: None,
            handed_s: None,
            reported_s: None,
            judged_s: None,
            sound: None,
            parts: false,
            many: false,
            hurried: false,
            trust: None,
            early_frames: 0,
            later: false,
            held: VecDeque::new(),
            earlier: Vec::new(),
            earlier_from: 0,
            inside_from: None,
            taken_frames: 0,
            key_quiet: u64::MAX,
        }
    }

    /// Reads every transmission of which the network is not sure a second time, from its sound (T67.7; SPEC §35): the text of
    /// `reader` takes the place of the one of the context, which becomes the first of the alternatives. With
    /// [`ContextBuf::rolling`] each segment is read by itself. The sound comes through [`ContextBuf::push_sound`]; without it
    /// nothing is read. `heard` is what the channel remembers of the callsigns of the texts that are sure; `temperature` is the one
    /// of the confidence of the raw characters (`conf_temperature` of the model). A reader whose readings may be made elsewhere
    /// ([`SecondReader::with_desk`]) is for a program without threads: the searches run on the calling thread ([`ContextBuf::inline`]).
    pub fn second(
        mut self,
        reader: Arc<SecondReader>,
        heard: HeardCalls,
        temperature: f32,
    ) -> Self {
        if reader.has_desk() {
            self.jobs.set_inline(true);
        }
        let mut sound = Sound::new(reader, heard, temperature);
        sound.in_segments(self.rolling);
        self.sound = Some(sound);
        self.in_time();
        self
    }

    /// Cuts every transmission into short parts, each of which is searched and read a second time as soon as it is over, or in a conversation when
    /// two seconds more have come ([`SecondConfig::later_sound`](crate::second::SecondConfig::later_sound)) (T67.29; SPEC §35, "W silniku",
    /// "Części"), in place of the segments of [`ContextBuf::rolling`] and of whole transmissions. For a channel of a live engine, after
    /// [`ContextBuf::second`] and [`ContextBuf::rolling`]: without a second reader it has no effect. Off by default.
    ///
    /// When [`PART_LONGEST_FRAMES`] rows have come since the last cut and the network does not write blanks for [`PART_QUIET_FRAMES`], the part ends in the best gap that lies
    /// between [`PART_SHORTEST_FRAMES`] and [`PART_AFTER_FRAMES`] before the last row (`best_cut`); the rows after it, which the second
    /// reader hears as well, begin the next part. The end of a transmission, its limits and the [`Transmission`] of all its parts are those of
    /// [`ContextBuf::rolling`]. [`ContextBuf::take_settled`] belongs to that option alone.
    pub fn in_parts(mut self, on: bool) -> Self {
        if let Some(sound) = &mut self.sound {
            self.parts = on;
            self.trust = sound.trust().filter(|_| on);
            self.later = on && sound.hears_later();
            self.jobs
                .set_most_here(if on { PARTS_PENDING } else { MAX_PENDING });
            sound.in_parts(on);
            sound.in_segments(on || self.rolling);
        }
        self.in_time();
        self
    }

    /// The text of a segment or of a part comes in time or not at all when the channel is on the air ([`Sound::in_time`]).
    fn in_time(&mut self) {
        if let Some(sound) = &mut self.sound {
            let is_cut = self.rolling || self.parts;
            sound.in_time(is_cut.then_some(ROLLING_HORIZON_S - HORIZON_MARGIN_S));
            // the sound does not wait for a reading that is left out anyway
            self.jobs.set_most_threads(match sound.is_in_time() {
                true => LIVE_THREADS,
                false => MAX_PENDING,
            });
        }
    }

    /// The channel listens to one station (T67.40, T67.56; SPEC §35, "Obca stacja obok"): another one that sends close to it at the same time is taken out
    /// of the sound before the second reading, and where that cannot be done the text of the network stays. After [`ContextBuf::second`]; without a second reader it has no effect. Off by default.
    pub fn one_station(mut self, on: bool) -> Self {
        if let Some(sound) = &mut self.sound {
            sound.one_station(on);
        }
        self
    }

    /// The channel is one of many that the same thread decodes (T67.32; SPEC §35): the sound of all of them goes before the second reading of one.
    /// On threads a reading waits longer for its turn ([`MANY_WAIT`](crate::second::MANY_WAIT)), and a channel that ends while the others go on
    /// ([`ContextBuf::hurry`]) waits for no reading made elsewhere; no stretch waits for the sound after it
    /// ([`SecondConfig::later_sound`](crate::second::SecondConfig::later_sound)). After [`ContextBuf::second`]: without a second reader it has no effect. Off by default.
    pub fn one_of_many(mut self, on: bool) -> Self {
        if let Some(sound) = &mut self.sound {
            self.many = on;
            sound.one_of_many(on);
            self.later = self.parts && sound.hears_later();
        }
        self
    }

    /// The channel ends while others go on: with [`ContextBuf::one_of_many`], [`ContextBuf::finish`] waits for no reading made elsewhere.
    pub fn hurry(&mut self) {
        self.hurried = self.many;
    }

    /// The sound (8 kHz) of the frames that come next, from the start of the channel on without gaps, and the tone the channel
    /// listens at (Hz). Only for [`ContextBuf::second`].
    pub fn push_sound(&mut self, audio: &[f32], tone_hz: f64) {
        let open = self.is_open().then_some(self.first());
        if let Some(s) = &mut self.sound {
            s.push(audio, tone_hz, open);
        }
    }

    /// The sound is cut here (the dial of the radio was turned, samples are missing): the transmission that is going on is not
    /// read a second time.
    pub fn sound_cut(&mut self) {
        // what is over was sent before the cut
        self.release_held(true);
        self.earlier.clear();
        self.earlier_from = self.last + 1;
        if let Some(s) = &mut self.sound {
            s.cut();
        }
    }

    /// Whether a transmission is going on.
    fn is_open(&self) -> bool {
        self.seg_no > 0 || !self.rows.is_empty() || !self.held.is_empty()
    }

    /// The first row that no search has got.
    fn first(&self) -> u64 {
        self.held.front().map_or(self.start, |h| h.start)
    }

    /// A row outside a transmission.
    fn silent(&mut self, index: u64, logits: &[f32]) {
        if let Some(s) = &mut self.sound {
            let mut row = Vec::with_capacity(VOCAB);
            push_log_softmax(logits, &mut row);
            s.keep(&row, index);
        }
    }

    /// Cuts a long transmission into segments of about [`ROLL_TARGET_FRAMES`] frames (T48.2) and
    /// searches each segment as a whole transmission is searched without this option (`search`,
    /// `revise`, `beam_search`; [`MAX_AM_LOSS`] counts per segment), so the revisions come while the
    /// transmission is still going on. Off by default; off, the buffer works exactly as before.
    ///
    /// The cut. A segment shorter than [`ROLL_TARGET_FRAMES`] is not cut. After that the segment is
    /// cut at the first word boundary: a run of blank frames (argmax = blank) that ends, and in
    /// which (a) the greedy decoder writes a space, meaning that a frame whose argmax is the space
    /// token is next to the run (the next frame or the one before the run; chosen over a message
    /// from `WordGap`, which inserts a space only after 3 s of quiet, longer than a transmission
    /// lasts), or (b) the space probability peaks at [`ROLL_SPACE_PROB`] or more in the run, or (c)
    /// the run is longer than [`ROLL_GAP_DOTS`] dots at the speed given with
    /// [`ContextBuf::set_wpm`]. The cut is in the middle of the run (the first half, rounded up,
    /// ends the segment, the rest and the current frame begin the next one), and is made when the
    /// run ends, so a run that reaches [`END_BLANK_FRAMES`] ends the transmission as before. At
    /// [`ROLL_HARD_FRAMES`] the cut is at the nearest blank frame (that frame ends the segment); at
    /// [`ROLL_FORCE_FRAMES`] it is made at any frame. The segments do not overlap and have no gaps:
    /// the next one begins at the output frame after the last of the previous one.
    ///
    /// A [`Transmission`] stays the unit of the whole transmission: it is made when the
    /// transmission ends for real (silence of [`END_BLANK_FRAMES`], `finish`, or the limits
    /// [`MAX_FRAMES`] and [`HARD_MAX_FRAMES`], which count the whole transmission) from the
    /// texts of its segments joined in order without a separator, from the start of the first to
    /// the end of the last. The memory takes that text. The revisions are per segment, in time
    /// order, one per fragment of time, and none overlaps another. With [`ContextBuf::keep_rows`]
    /// the rows are kept per segment (the unit of the search), not per transmission.
    ///
    /// With the memory on, the search of a segment uses the memory of the transmissions that ended
    /// before the transmission of the segment began, never the segments of its own transmission:
    /// the scorer is made once, when the first segment is searched (after waiting for every search
    /// still running, as the memory has always done), and the later segments take that same scorer.
    pub fn rolling(mut self, on: bool) -> Self {
        self.rolling = on;
        if let Some(s) = &mut self.sound {
            s.in_segments(on);
        }
        self.in_time();
        self
    }

    /// Sets the speed of the channel in WPM, or `None` when it is not known, for the third
    /// condition of [`ContextBuf::rolling`] ([`ROLL_GAP_DOTS`]). The caller sets it as often as it
    /// likes; a value that is not finite and positive counts as unknown. No effect without
    /// `rolling`.
    pub fn set_wpm(&mut self, wpm: Option<f64>) {
        self.wpm = wpm.filter(|w| w.is_finite() && *w > 0.0);
    }

    /// Turns the memory of the channel on (T38.4, stage 4): the words of each finished
    /// transmission (its text after revision, or the raw text when there was none) give a bonus
    /// to the revisions of the later transmissions on this channel, for [`MEMORY_WINDOW_S`] of
    /// stream time and at most [`MEMORY_MAX`] words. `book` is the callsign book of the callsign
    /// scorer of the same context and `book_bonus` its bonus (see [`MemoryScorer`]); `None` when
    /// there is no such scorer. Off by default; with it on, the revisions are the same whether the
    /// searches run on threads or inline. The shared scorer keeps no state of the channel.
    pub fn memory(mut self, book: Option<Arc<CallBook>>, book_bonus: f32) -> Self {
        self.memory_on = true;
        self.memory_book = book;
        self.memory_book_bonus = book_bonus;
        self
    }

    /// The word the memory never takes (the expedition call of a DX profile, given in upper case); `None`
    /// takes every word. Only meaningful with the memory on.
    pub fn memory_skip(mut self, word: Option<String>) -> Self {
        self.memory_skip = word;
        self
    }

    /// Whether the memory of the channel is on (see [`ContextBuf::memory`]).
    pub fn memory_on(&self) -> bool {
        self.memory_on
    }

    /// The memory of the channel as it stands after the searches still running (they are waited
    /// for): the words with their end times in this buffer's time base. Empty when the memory is
    /// off. The buffer keeps its memory.
    pub fn take_memory(&mut self) -> ChannelMemory {
        self.wait();
        ChannelMemory {
            words: self.memory.iter().cloned().collect(),
        }
    }

    /// Replaces the memory of the channel by `memory`, the memory of another channel whose end
    /// times are already on this buffer's time base (see [`ChannelMemory::shifted`]). Only the
    /// words within [`MEMORY_WINDOW_S`] of the next transmission count, as for any memory; the
    /// newest [`MEMORY_MAX`] words are kept. Ignored when the memory is off.
    pub fn set_memory(&mut self, memory: ChannelMemory) {
        if !self.memory_on {
            return;
        }
        self.memory = memory.words.into_iter().collect();
        while self.memory.len() > MEMORY_MAX {
            self.memory.pop_front();
        }
    }

    /// Sets the beam width (prefixes kept per frame) and the number of hypotheses kept by the
    /// revision search. The defaults are [`DEFAULT_BEAM`] and [`DEFAULT_N_BEST`]. The caller
    /// checks the range (the engine accepts a beam of 1 to 256 and `n_best` of 1 to `beam`); a
    /// beam of 0 or `n_best` of 0 is still safe: the search returns at least one hypothesis for
    /// the first and none for the second, and no revision is made.
    pub fn search_width(mut self, beam: usize, n_best: usize) -> Self {
        self.beam = beam;
        self.n_best = n_best;
        self
    }

    /// Keeps a copy of the rows of every finished transmission (at most [`MAX_KEPT_ROWS`], the
    /// oldest dropped) until [`ContextBuf::take_rows`] hands them out. Off by default; it does
    /// not change the revisions, the transmissions or the events.
    pub fn keep_rows(mut self, keep: bool) -> Self {
        self.keep_rows = keep;
        self
    }

    /// Turns the keeping of [`ContextBuf::keep_rows`] on or off on a buffer already built (P2).
    pub fn set_keep_rows(&mut self, keep: bool) {
        self.keep_rows = keep;
    }

    /// Hands out the rows of the finished transmissions kept so far, oldest first.
    pub fn take_rows(&mut self, out: &mut Vec<TransmissionRows>) {
        out.append(&mut self.kept);
    }

    /// Chooses where the beam search of a finished transmission runs: `true` on the calling
    /// thread (the revision is ready at once, no thread is spawned), `false` on its own thread.
    /// The default is `true` on `wasm` targets, where threads are not available, and `false`
    /// elsewhere. The revisions are the same either way; with [`ContextBuf::rolling`] or
    /// [`ContextBuf::in_parts`] their order is, too; whole transmissions come out as their searches end.
    pub fn inline(mut self, inline: bool) -> Self {
        self.jobs.set_inline(inline);
        self
    }

    /// The rows since the key head heard the key, the row that comes next included (0 = it hears it there). Call it before every
    /// [`ContextBuf::frame`]; a buffer that is never told takes the key as silent.
    pub fn heard_key(&mut self, quiet: u64) {
        self.key_quiet = quiet;
    }

    /// Whether a transmission ends at a row with `blank_run` rows without a character up to it (0 = a character): after [`END_BLANK_FRAMES`] of
    /// them, or, where [`Sound::is_keyed`], only once the key has been silent for [`WORD_OVER_QUIET_FRAMES`] rows too, and in any case after
    /// [`KEYED_BLANK_FRAMES`].
    pub fn ends_at(&self, blank_run: u64) -> bool {
        let keyed = blank_run < KEYED_BLANK_FRAMES
            && self.key_quiet < WORD_OVER_QUIET_FRAMES
            && self.sound.as_ref().is_some_and(Sound::is_keyed);
        blank_run >= END_BLANK_FRAMES && !keyed
    }

    /// Whether the searches run on the calling thread.
    #[cfg(test)]
    pub(crate) fn is_inline(&self) -> bool {
        self.jobs.is_inline()
    }

    /// Feeds one output frame. `blank_run` is the number of blank frames up to and including this
    /// one (0 when the frame's best token is not blank).
    pub fn frame(&mut self, index: u64, logits: &[f32], blank_run: u64) {
        self.ends.now_s = out_time(index);
        if self.rolling || self.parts {
            self.frame_rolling(index, logits, blank_run);
            return;
        }
        if self.rows.is_empty() {
            if blank_run > 0 {
                self.silent(index, logits);
                return; // silence before the first character
            }
            self.start = index;
        }
        push_log_softmax(logits, &mut self.rows);
        self.last = index;
        let frames = self.rows.len() / VOCAB;
        // a long transmission is cut at a blank (so no character is split), or at the hard limit
        let cut = frames >= HARD_MAX_FRAMES || (frames >= MAX_FRAMES && blank_run > 0);
        if self.ends_at(blank_run) {
            self.end_transmission(End::Silence);
        } else if cut {
            self.end_transmission(End::Inside(None));
        }
    }

    /// Ends the current transmission: its revision is computed on another thread.
    fn end_transmission(&mut self, end: End) {
        if self.rows.is_empty() {
            return;
        }
        if self.memory_on {
            // the memory of this transmission holds the earlier ones only: all of them are
            // collected, in time order, before its search takes the memory
            self.wait();
        }
        let rows = std::mem::take(&mut self.rows);
        let (start, last) = (self.start, self.last);
        let again = self.again(&rows, start, last, end, &[]);
        let before = self.take_word_before(&rows);
        let scorer = self.scorer_for(out_time(last));
        let (beam, n_best) = (self.beam, self.n_best);
        if self.keep_rows {
            if self.kept.len() >= MAX_KEPT_ROWS {
                self.kept.remove(0);
            }
            self.kept.push(TransmissionRows {
                start,
                last,
                rows: rows.clone(),
            });
        }
        let width = (beam, n_best);
        let tag = self.tag(None, [start, last]);
        let done = self.jobs.submit_steps(tag, move || {
            let own = 0..rows.len() / VOCAB;
            search(
                &rows,
                own,
                &before,
                scorer.as_ref(),
                [start, last],
                width,
                again,
            )
        });
        self.collect(done);
    }

    /// The word that the network wrote before `rows`, those of the next transmission, whose own last word it remembers (T67.80).
    fn take_word_before(&mut self, rows: &[f32]) -> Vec<u8> {
        let written = greedy_tokens(rows);
        match written.split(|t| *t == SPACE).rfind(|w| !w.is_empty()) {
            Some(word) => std::mem::replace(&mut self.word_before, word.to_vec()),
            None => self.word_before.clone(),
        }
    }

    /// The tag of the next search, of the rows from `start` to `last`.
    fn tag(&mut self, part: Option<(u64, usize)>, [start, last]: [u64; 2]) -> Tag {
        self.ends.begins.push_back(out_time(start));
        let seq = self.next_seq;
        self.next_seq += 1;
        Tag {
            part,
            seq,
            t_end: out_time(last),
        }
    }

    /// What a second reading of the rows `start..=last` needs, and of `later`, those after them; `None` without a second reader.
    fn again(
        &mut self,
        rows: &[f32],
        start: u64,
        last: u64,
        end: End,
        later: &[f32],
    ) -> Option<Job> {
        let sound = self.sound.as_mut()?;
        Some(sound.stretch(rows, start, last, end, later))
    }

    fn collect(&mut self, done: impl IntoIterator<Item = (Tag, Option<Outcome>)>) {
        for (tag, outcome) in done {
            // a panicked search simply yields no revision
            match outcome {
                Some(o) => self.keep(tag, o),
                None => self.lose(tag),
            }
        }
    }

    /// Ends the current transmission and waits for every running search (end of stream).
    pub fn finish(&mut self) {
        if self.rolling || self.parts {
            self.end_rolling(End::Stream);
        } else {
            self.end_transmission(End::Stream);
        }
        self.wait();
        self.ends.waits = None;
    }

    /// Waits for the searches that are still running.
    pub fn wait(&mut self) {
        // only the jobs of this thread: one that runs on another is waited for below
        while self.hurried && self.jobs.next_here().is_some() {
            let done = self.jobs.give_up_first();
            self.collect(done);
        }
        while let Some(done) = self.jobs.join_oldest() {
            self.collect([done]);
        }
    }

    /// Hands out the revisions that are ready (searches still running are collected later).
    pub fn take(&mut self, out: &mut Vec<Revision>) {
        // finished searches are joined without waiting; order by the transmission they belong to
        let done = self.jobs.take_finished();
        self.collect(done);
        self.revisions
            .sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
        out.append(&mut self.revisions);
        self.handed_s = self.settled_s;
    }

    /// With [`ContextBuf::rolling`] on: the channel time up to which every segment is searched and
    /// its revision, if any, handed out by [`ContextBuf::take`], when it has moved since the last
    /// call (T48.3); the end of the last segment of the stretch that is complete. Segments are
    /// released in their order, so a segment is never reported before an earlier one. `None` when
    /// it has not moved, and always without `rolling`.
    pub fn take_settled(&mut self) -> Option<f64> {
        if !self.rolling || self.handed_s == self.reported_s {
            return None;
        }
        self.reported_s = self.handed_s;
        self.handed_s
    }

    /// The channel time up to which every transmission (with [`ContextBuf::rolling`] every segment) is searched, read a second time when it
    /// needs that, and its revision, if any, handed out by [`ContextBuf::take`], when it has moved since the last call (T67.16). The searches may end
    /// in any order; the time moves in the order of the transmissions, and a search that failed holds nothing back.
    pub fn take_judged(&mut self) -> Option<f64> {
        if self.handed_s == self.judged_s {
            return None;
        }
        self.judged_s = self.handed_s;
        self.handed_s
    }

    /// Whether the word before the end of a transmission at `t_end`, a time that [`ContextBuf::take_judged`] has told, is over there; it tells each word that goes on once.
    /// It waits as long as the next text may begin in time or has done so and is not judged (T67.74).
    pub(crate) fn word_end(&mut self, t_end: f64) -> WordEnd {
        if let Some(i) = self.ends.joined.iter().position(|t| *t == t_end) {
            self.ends.joined.remove(i);
            return WordEnd::GoesOn;
        }
        let Some((_, until_s)) = self.ends.waits.filter(|w| w.0 == t_end) else {
            return WordEnd::Over;
        };
        let open_s = || self.is_open().then(|| out_time(self.first()));
        let next_s = self.ends.begins.front().copied().or_else(open_s);
        if next_s.unwrap_or(self.ends.now_s) <= until_s {
            return WordEnd::Waits;
        }
        self.ends.waits = None;
        WordEnd::Over
    }

    /// Puts the result of a transmission or segment in its place in the order and releases the results that are
    /// next: their revisions become ready for [`ContextBuf::take`], and `settled_s` moves to the
    /// end of the last of them.
    fn release(&mut self, tag: Tag, rev: Option<Revision>, border: Border) {
        self.finished.insert(tag.seq, (rev, tag.t_end, border));
        while let Some((rev, t_end, border)) = self.finished.remove(&self.out_seq) {
            // the word at its end may wait for the next one (T67.79)
            let t_end = border.left_s.unwrap_or(t_end);
            self.out_seq += 1;
            self.ends.release(t_end, border);
            self.revisions.extend(rev);
            self.settled_s = Some(self.settled_s.map_or(t_end, |s| s.max(t_end)));
        }
    }

    fn keep(&mut self, tag: Tag, (t, rev, border): Outcome) {
        let Some((group, seg)) = tag.part else {
            if self.memory_on {
                self.remember(&t);
            }
            self.transmissions.push(t);
            // the revision of a whole transmission is out at once
            self.revisions.extend(rev);
            self.release(tag, None, border);
            return;
        };
        // a segment: its revision is out when the earlier segments are, the transmission when all
        // segments are in
        self.release(tag, rev, border);
        self.group_mut(group).parts.push((seg, t));
        self.try_compose(group);
    }

    /// A search that panicked: no outcome for its transmission or segment.
    fn lose(&mut self, tag: Tag) {
        // no revision, but the later ones do not wait for it for ever
        self.release(tag, None, Border::default());
        if let Some((group, _)) = tag.part {
            self.group_mut(group).lost += 1;
            self.try_compose(group);
        }
    }

    fn group_mut(&mut self, id: u64) -> &mut Group {
        let i = match self.groups.iter().position(|g| g.id == id) {
            Some(i) => i,
            None => {
                self.groups.push(Group {
                    id,
                    parts: Vec::new(),
                    lost: 0,
                    total: None,
                });
                self.groups.len() - 1
            }
        };
        &mut self.groups[i]
    }

    /// Makes the [`Transmission`] of a group when it has ended and all its segments are in.
    fn try_compose(&mut self, id: u64) {
        let Some(i) = self.groups.iter().position(|g| g.id == id) else {
            return;
        };
        let g = &self.groups[i];
        if !g.total.is_some_and(|n| g.parts.len() + g.lost == n) {
            return;
        }
        let mut g = self.groups.remove(i);
        if g.lost > 0 {
            return;
        }
        g.parts.sort_by_key(|p| p.0);
        let (Some(first), Some(last)) = (g.parts.first(), g.parts.last()) else {
            return;
        };
        let t = Transmission {
            t_start: first.1.t_start,
            t_end: last.1.t_end,
            text: g.parts.iter().map(|p| p.1.text.as_str()).collect(),
        };
        if self.memory_on {
            self.remember(&t);
        }
        self.transmissions.push(t);
    }

    /// One output frame with [`ContextBuf::rolling`] or [`ContextBuf::in_parts`] on.
    fn frame_rolling(&mut self, index: u64, logits: &[f32], blank_run: u64) {
        if !self.is_open() && blank_run > 0 {
            self.silent(index, logits);
            return; // silence before the first character
        }
        // a run of blanks ends with this frame: decide, before the frame is stored, whether the
        // run is the word boundary at which the segment is cut
        let in_segments = !self.parts || self.trust.is_some();
        if blank_run == 0 && self.tail_blank > 0 && in_segments {
            if let Some(cut) = self.word_cut(logits) {
                self.cut_segment(cut, Some((index, argmax(logits) as u8)), false);
            }
        }
        if self.rows.is_empty() {
            self.start = index;
        }
        push_log_softmax(logits, &mut self.rows);
        if let Some(trust) = &mut self.trust {
            trust.push(index, &self.rows[self.rows.len() - VOCAB..]);
        }
        self.last = index;
        self.release_held(false);
        self.tail_blank = if blank_run > 0 {
            self.tail_blank + 1
        } else {
            0
        };
        let seg = self.rows.len() / VOCAB;
        let whole = self.done_frames + seg;
        // the limits of the whole transmission are the ones of the buffer without `rolling`
        if self.ends_at(blank_run) {
            self.end_rolling(End::Silence);
            return;
        }
        if whole >= HARD_MAX_FRAMES || (whole >= MAX_FRAMES && blank_run > 0) {
            self.end_rolling(End::Inside(None));
            return;
        }
        let segment = self.early_frames + self.taken_frames + seg;
        let less = if self.later { LATER_HARD_LESS } else { 0 };
        if in_segments
            && (segment + less >= ROLL_FORCE_FRAMES
                || (segment + less >= ROLL_HARD_FRAMES && blank_run > 0))
        {
            self.cut_segment(seg, None, false);
            return;
        }
        if self.parts && seg >= PART_LONGEST_FRAMES && self.tail_blank < PART_QUIET_FRAMES {
            let is_long = seg >= PART_FORCE_FRAMES || (seg >= PART_HARD_FRAMES && blank_run > 0);
            match self.best_cut(seg - PART_AFTER_FRAMES) {
                Some((cut, next)) if !self.waits(cut) => {
                    self.cut_segment(cut, Some(next), true);
                }
                // only a part without any gap is cut where it stands: one with a gap that waits is not divided inside a word
                None if is_long && !self.waits(seg) => self.cut_segment(seg, None, true),
                _ => {}
            }
        }
    }

    /// Whether the first `n` rows since the last cut need no early correction ([`CLEARLY_UNSURE`]); only a text that may be keyed by hand.
    fn waits(&self, n: usize) -> bool {
        (self.trust.as_ref()).is_some_and(|t| t.until(self.start + n as u64) >= CLEARLY_UNSURE)
    }

    /// Where a part ends: the number of its rows, from [`PART_SHORTEST_FRAMES`] to `most`, and the frame after the gap with its token. The gap is a
    /// run of blank frames with a character after it, and the cut is in its middle. The last one between two words is the best: the network
    /// has written a space beside the run. Without one it is the gap where a space is likeliest
    /// ([`ROLL_SPACE_PROB`] at least), and then the longest one, the last of equals. The network writes a character when it is over, so its length does
    /// not count.
    fn best_cut(&self, most: usize) -> Option<(usize, (u64, u8))> {
        let rows = self.rows.as_chunks::<VOCAB>().0;
        let tokens: Vec<u8> = rows.iter().map(|r| argmax(r) as u8).collect();
        let dot_s = 1.2 / self.wpm.unwrap_or(PART_WPM);
        let mut best: Option<([f64; 2], usize, usize)> = None;
        let mut at = 0;
        for run in tokens.chunk_by(|a, b| (*a == BLANK) == (*b == BLANK)) {
            let (from, to) = (at, at + run.len());
            at = to;
            let cut = from + run.len().div_ceil(2);
            let is_gap = run[0] == BLANK && to < tokens.len();
            if !is_gap || !(PART_SHORTEST_FRAMES..=most).contains(&cut) {
                continue;
            }
            let space = rows[from..to]
                .iter()
                .map(|r| r[usize::from(SPACE)].exp())
                .fold(0.0f32, f32::max);
            let is_written = tokens[to] == SPACE || from > 0 && tokens[from - 1] == SPACE;
            let worth = if is_written {
                [2.0, cut as f64]
            } else if space >= ROLL_SPACE_PROB {
                [1.0, f64::from(space)]
            } else {
                [0.0, run.len() as f64 / OUT_FPS / dot_s - dots(tokens[to])]
            };
            if best.is_none_or(|b| worth >= b.0) {
                best = Some((worth, cut, to));
            }
        }
        best.map(|(_, cut, to)| (cut, (self.start + to as u64, tokens[to])))
    }

    /// The number of rows of the segment to end when the run of blanks at the end of `rows` has
    /// just ended with a frame of `logits`, or `None` when it is no place to cut.
    fn word_cut(&self, logits: &[f32]) -> Option<usize> {
        let n = self.rows.len() / VOCAB;
        let run = self.tail_blank.min(n);
        if run == 0 {
            return None;
        }
        let cut = n - run + run.div_ceil(2);
        let less = if self.later { LATER_TARGET_LESS } else { 0 };
        if self.early_frames + self.taken_frames + cut + less < ROLL_TARGET_FRAMES {
            return None;
        }
        let rows = self.rows.as_chunks::<VOCAB>().0;
        let spoken = |row: &[f32]| argmax(row) == usize::from(SPACE);
        let space_next_to_run = spoken(logits) || (n > run && spoken(&rows[n - run - 1]));
        let peak = rows[n - run..]
            .iter()
            .map(|r| r[usize::from(SPACE)].exp())
            .fold(0.0f32, f32::max);
        let long = self
            .wpm
            .is_some_and(|w| run as f64 > ROLL_GAP_DOTS * 1.2 / w * OUT_FPS);
        (space_next_to_run || peak >= ROLL_SPACE_PROB || long).then_some(cut)
    }

    /// Ends the current segment after its first `cut` rows and searches it; the other rows begin
    /// the next one. `next` = the frame that comes after the run of blanks in which it is cut, and its token.
    /// `early` = only a part of the segment ends, which goes on.
    fn cut_segment(&mut self, cut: usize, next: Option<(u64, u8)>, early: bool) {
        let in_a_run = self.tail_blank > 0;
        if let Some(most) = self.sound.as_ref().and_then(Sound::carries) {
            let inside = self.is_inside_word(cut, next, in_a_run);
            self.inside_from = self.word_from(cut).filter(|_| inside);
            // after a part the count of the segment has the word already
            if !early {
                let end = self.start + cut as u64;
                let rows = self.inside_from.map_or(0, |from| end - from);
                self.taken_frames = (rows as usize).min(most);
            }
        }
        let rest = self.rows.split_off(cut * VOCAB);
        let rows = std::mem::replace(&mut self.rows, rest);
        // within a transmission every output frame is stored and the caller numbers them one by
        // one (the stream keeps its numbering across a reset), so row k is frame `start + k`
        let (start, last) = (self.start, self.start + cut as u64 - 1);
        self.start = last + 1;
        self.done_frames += cut;
        self.tail_blank = self.tail_blank.min(self.rows.len() / VOCAB);
        if let Some(trust) = &mut self.trust {
            trust.restart(self.start, &self.rows);
        }
        let is_part = early || self.early_frames > 0;
        self.early_frames = match early && self.trust.is_some() {
            true => self.early_frames + cut,
            false => 0,
        };
        self.held.push_back(Held {
            rows,
            start,
            last,
            end: End::Inside(next),
            early: is_part,
            part_ends: early,
        });
        self.release_held(!self.later);
    }

    /// Whether a cut after the first `cut` rows lies inside a word (T67.79): the network has written a space neither at `next`, the token after the run of blanks,
    /// nor before that run; without a run (`in_a_run`) nothing tells that the word is over.
    fn is_inside_word(&self, cut: usize, next: Option<(u64, u8)>, in_a_run: bool) -> bool {
        let Some((_, token)) = next else {
            return !in_a_run;
        };
        let rows = self.rows.as_chunks::<VOCAB>().0;
        let tokens = rows.iter().take(cut).rev().map(|r| argmax(r) as u8);
        let before = tokens.clone().find(|t| *t != BLANK);
        token != SPACE && before != Some(SPACE)
    }

    /// The row of the first letter of the last word of the first `cut` rows: after the last space of the network, or where that word began before them.
    fn word_from(&self, cut: usize) -> Option<u64> {
        let rows = self.rows.as_chunks::<VOCAB>().0;
        let tokens: Vec<u8> = rows.iter().take(cut).map(|r| argmax(r) as u8).collect();
        let from = match tokens.iter().rposition(|t| *t == SPACE) {
            Some(i) => i + 1,
            None if self.inside_from.is_some() => return self.inside_from,
            None => 0,
        };
        let letter = |t: &u8| *t != BLANK && *t != SPACE;
        let at = tokens.get(from..)?.iter().position(letter)?;
        Some(self.start + (from + at) as u64)
    }

    /// Searches the stretches after which [`LATER_FRAMES`] rows have come, or `all` that wait.
    fn release_held(&mut self, all: bool) {
        while let Some(first) = self.held.front() {
            let after = self.last.saturating_sub(first.last) as usize;
            let long = first.rows.len() / VOCAB + after >= LATER_LONGEST_FRAMES;
            if !all && after < LATER_FRAMES && !long {
                return;
            }
            let Some(held) = self.held.pop_front() else {
                return;
            };
            self.submit_segment(held);
        }
    }

    /// The end of a transmission with [`ContextBuf::rolling`] on: the segment that is open is the
    /// last one, and the group of segments is closed.
    fn end_rolling(&mut self, end: End) {
        if !self.is_open() {
            return;
        }
        self.release_held(true);
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            let (start, last) = (self.start, self.last);
            self.submit_segment(Held {
                rows,
                start,
                last,
                end,
                early: self.early_frames > 0,
                part_ends: false,
            });
        }
        self.earlier.clear();
        self.early_frames = 0;
        (self.inside_from, self.taken_frames) = (None, 0);
        let (id, total) = (self.group, self.seg_no);
        self.group += 1;
        self.seg_no = 0;
        self.done_frames = 0;
        self.tail_blank = 0;
        if let Some(trust) = &mut self.trust {
            trust.restart(0, &[]);
        }
        self.group_scorer = None;
        self.group_mut(id).total = Some(total);
        self.try_compose(id);
    }

    /// Searches one segment (on a thread, or inline) as `end_transmission` searches a transmission.
    fn submit_segment(&mut self, held: Held) {
        let Held {
            rows,
            start,
            last,
            end,
            early,
            part_ends,
        } = held;
        if let Some(sound) = &mut self.sound {
            sound.is_early(early);
            sound.part_ends(part_ends);
        }
        let seg = self.seg_no;
        let tag = self.tag(Some((self.group, seg)), [start, last]);
        self.seg_no += 1;
        let mut later: Vec<f32> = Vec::new();
        if self.parts {
            let waiting = self.held.iter().map(|h| &h.rows);
            for r in waiting.chain([&self.rows]) {
                later.extend_from_slice(r);
            }
        }
        if self.later {
            later.truncate(LATER_FRAMES * VOCAB);
        }
        let again = self.again(&rows, start, last, end, &later);
        let before = self.take_word_before(&rows);
        // the search hears more than the stretch, too, and gives the text of its own rows only
        let from = self.earlier.len();
        let own = from / VOCAB..(from + rows.len()) / VOCAB;
        let (heard, own) = match self.later {
            true => ([&self.earlier[..], &rows, &later].concat(), own),
            false => (Vec::new(), 0..rows.len() / VOCAB),
        };
        if self.later {
            self.earlier.extend_from_slice(&rows);
            // nothing from before a cut of the sound
            let most = EARLIER_FRAMES.min((last + 1).saturating_sub(self.earlier_from) as usize);
            let gone = self.earlier.len().saturating_sub(most * VOCAB);
            self.earlier.drain(..gone);
        }
        let scorer = match (&self.group_scorer, seg) {
            (Some(s), n) if n > 0 => Arc::clone(s),
            _ => {
                if self.memory_on {
                    // the memory holds the transmissions that ended before this one, all of them
                    self.wait();
                }
                let s = self.scorer_for(out_time(last));
                self.group_scorer = Some(Arc::clone(&s));
                s
            }
        };
        let (beam, n_best) = (self.beam, self.n_best);
        if self.keep_rows {
            if self.kept.len() >= MAX_KEPT_ROWS {
                self.kept.remove(0);
            }
            self.kept.push(TransmissionRows {
                start,
                last,
                rows: rows.clone(),
            });
        }
        let width = (beam, n_best);
        let done = self.jobs.submit_steps(tag, move || {
            let heard = if heard.is_empty() { &rows } else { &heard };
            search(
                heard,
                own,
                &before,
                scorer.as_ref(),
                [start, last],
                width,
                again,
            )
        });
        self.collect(done);
    }

    /// The scorer of a transmission that ends at stream second `now_s`: the shared scorer, and with
    /// the memory on, that scorer plus the words of this channel remembered within
    /// [`MEMORY_WINDOW_S`] of `now_s`. Only the transmissions finished before it are in the memory
    /// (see `end_transmission`), so the result does not depend on the threads.
    fn scorer_for(&mut self, now_s: f64) -> Arc<dyn Scorer> {
        if !self.memory_on {
            return Arc::clone(&self.scorer);
        }
        self.memory
            .retain(|(t_end, _)| now_s - t_end <= MEMORY_WINDOW_S);
        Arc::new(WithMemory {
            shared: Arc::clone(&self.scorer),
            memory: MemoryScorer::new(
                self.memory.iter().map(|(_, w)| w.clone()),
                MEMORY_BONUS,
                self.memory_book.clone(),
                self.memory_book_bonus,
            ),
        })
    }

    /// Adds the callsign-shaped words of a finished transmission to the memory. A word that is
    /// already there moves to the newest place; beyond [`MEMORY_MAX`] the oldest words are dropped.
    fn remember(&mut self, t: &Transmission) {
        let skip = self.memory_skip.clone();
        for w in t
            .text
            .split(' ')
            .filter(|w| callsign_shaped(w) && skip.as_deref() != Some(*w))
        {
            self.memory.retain(|(_, m)| m.as_str() != w);
            self.memory.push_back((t.t_end, w.to_string()));
        }
        while self.memory.len() > MEMORY_MAX {
            self.memory.pop_front();
        }
    }

    /// Hands out every finished transmission (revised or not) collected so far, in time order.
    /// Searches still running are collected by a later `take` or `take_transmissions`.
    pub fn take_transmissions(&mut self, out: &mut Vec<Transmission>) {
        let handed = self.handed_s;
        let mut tmp = Vec::new();
        self.take(&mut tmp);
        self.revisions = tmp; // `take` handed the revisions out; keep them for the next `take`
        self.handed_s = handed; // and what they settle with them
        self.transmissions
            .sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
        out.append(&mut self.transmissions);
    }

    /// How many second readings were made with the knowledge of foreign conversations ([`SecondReader::learn_foreign`]).
    pub fn foreign_readings(&self) -> u64 {
        self.sound.as_ref().map_or(0, Sound::foreign_readings)
    }

    /// Bytes reserved by the frame buffer, and by the sound with a second reader.
    pub fn buffer_bytes(&self) -> usize {
        let held = self.held.iter().map(|h| h.rows.capacity()).sum::<usize>();
        (self.rows.capacity() + self.earlier.capacity() + held) * std::mem::size_of::<f32>()
            + self.sound.as_ref().map_or(0, Sound::bytes)
    }
}

/// The shared scorer and the memory of one channel, for the search of one transmission.
struct WithMemory {
    shared: Arc<dyn Scorer>,
    memory: MemoryScorer,
}

impl Scorer for WithMemory {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        self.shared.extend(prefix, next) + self.memory.extend(prefix, next)
    }

    fn finish(&self, prefix: &[u8]) -> f32 {
        self.shared.finish(prefix) + self.memory.finish(prefix)
    }
}

/// The beam search (`width` = beam and hypotheses kept) of one finished transmission, and its second reading (`again`) when it
/// needs one: its final text and the revision, if any. `rows` may hold more than the stretch from the row `start` to `last`, which has those of `own`.
fn search(
    rows: &[f32],
    own: Range<usize>,
    before: &[u8],
    scorer: &dyn Scorer,
    [start, last]: [u64; 2],
    width: (usize, usize),
    again: Option<Job>,
) -> Step<Outcome> {
    let (rev, all) = revise(rows, &own, before, scorer, [start, last], width);
    let raw = greedy_tokens(&rows[own.start * VOCAB..own.end * VOCAB]);
    let rev = match again {
        Some(mut job) => {
            job.set_heard(all, [own.start > 0, own.end < rows.len() / VOCAB]);
            second_text(raw.clone(), start, last, rev, job)
        }
        None => Step::Done((rev, Border::default(), None)),
    };
    rev.map(move |(rev, border, left)| {
        let text = match &rev {
            Some(r) => r.ctx.clone(),
            // nothing is left of a stretch that has given its word to the next one
            None => left.unwrap_or_else(|| decode(&raw)),
        };
        let t = Transmission {
            t_start: out_time(start),
            t_end: out_time(last),
            text,
        };
        (t, rev, border)
    })
}

/// The revision with the text of the second reading in place of the one of the context (`rev`), which becomes the first
/// alternative; also when it is the greedy text, which is then confirmed. When there is no second text, `rev` stays, or gets only spaces. With what the text tells
/// about the words at its borders. Where a word waits or has waited (T67.79), the revision has the raw characters and the times of the text, not of the stretch; with
/// nothing on either side there is none, and the last value is the text of the stretch in its place.
fn second_text(
    raw_tokens: Vec<u8>,
    start: u64,
    last: u64,
    rev: Option<Revision>,
    job: Job,
) -> Step<(Option<Revision>, Border, Option<String>)> {
    let now = (rev.as_ref()).map_or_else(|| raw_tokens.clone(), |r| r.ctx_tokens.clone());
    let first = decode(&now);
    job.start(now).map(move |told| {
        let Some(read) = told.text else {
            return (rev, told.border, None);
        };
        let has_span = told.span.is_some();
        let ([t_start, t_end], raw_tokens, others, first) = match told.span {
            // the other hypotheses are of the rows of the stretch, and so are no texts of this revision; that of the network is made for it
            Some(s) => (
                [s.start_s, s.end_s],
                s.raw_tokens,
                None,
                Some(decode(&s.network)),
            ),
            None => (
                [out_time(start), out_time(last)],
                raw_tokens,
                rev.as_ref(),
                Some(first),
            ),
        };
        let has_letter = read.tokens.iter().any(|t| *t != SPACE);
        if has_span && raw_tokens.is_empty() && !has_letter {
            return (None, told.border, Some(String::new()));
        }
        let (raw, ctx) = (decode(&raw_tokens), decode(&read.tokens));
        let mut alternatives: Vec<String> = Vec::new();
        let others = others.iter().flat_map(|r| r.alternatives.iter().cloned());
        for t in first.into_iter().chain(others) {
            // a space at an end makes no other text
            let is_new = |of: &String| of.trim() != t.trim();
            if !t.trim().is_empty() && [&ctx, &raw].into_iter().chain(&alternatives).all(is_new) {
                alternatives.push(t);
            }
        }
        let rev = Revision {
            t_start,
            t_end,
            raw,
            ctx,
            alternatives,
            raw_tokens,
            ctx_tokens: read.tokens,
            ctx_times: read.times,
            second: read.second,
            apart: read.apart,
        };
        (Some(rev), told.border, None)
    })
}

/// The revision of one transmission, or `None` when context agrees with the greedy text, or the
/// acoustic evidence does not allow the change; and the text of all `rows`, of which the transmission has those of `own`.
fn revise(
    rows: &[f32],
    own: &Range<usize>,
    before: &[u8],
    scorer: &dyn Scorer,
    [start, last]: [u64; 2],
    (beam, n_best): (usize, usize),
) -> (Option<Revision>, Vec<u8>) {
    let all_raw = greedy_tokens(rows);
    let hyps = beam_search(rows, beam, n_best, scorer);
    let Some(best) = hyps.first().filter(|b| b.tokens != all_raw) else {
        return (None, all_raw);
    };
    // Both readings are scored by the same exact forward algorithm: the beam's own `log_am`
    // is a pruned lower bound and would favour the greedy text on long transmissions. The
    // context must not push through a hypothesis the acoustic model finds much worse.
    let raw_am = ctc_log_prob(rows, &all_raw);
    let ctx_am = ctc_log_prob(rows, &best.tokens);
    if !(raw_am.is_finite() && ctx_am.is_finite()) || ctx_am < raw_am - MAX_AM_LOSS {
        return (None, all_raw);
    }
    let raw_tokens = greedy_tokens(&rows[own.start * VOCAB..own.end * VOCAB]);
    let mut ctx_tokens = within(rows, &best.tokens, own);
    // what the next segment goes on with agrees with what is on the screen
    let mut all = best.tokens.clone();
    keep_thanks(&raw_tokens, &mut ctx_tokens);
    keep_thanks(&all_raw, &mut all);
    keep_leading_thanks(before, &raw_tokens, &mut ctx_tokens);
    if own.start == 0 {
        keep_leading_thanks(before, &all_raw, &mut all);
    }
    if ctx_tokens == raw_tokens {
        return (None, all);
    }
    let ctx = decode(&ctx_tokens);
    let mut alternatives: Vec<String> = Vec::new();
    for h in &hyps[1..] {
        let t = decode(&within(rows, &h.tokens, own));
        if t != ctx && !alternatives.contains(&t) {
            alternatives.push(t);
        }
    }
    let rev = Revision {
        t_start: out_time(start),
        t_end: out_time(last),
        raw: decode(&raw_tokens),
        ctx,
        alternatives,
        raw_tokens,
        ctx_tokens,
        ctx_times: Vec::new(),
        second: false,
        apart: false,
    };
    (Some(rev), all)
}

/// Gives a word of `text` that is a number and `TU` its space back (T67.80; `5NN 14TU` = `5NN 14 TU`) when the network has written these letters with a space there: in `raw`,
/// its own text of the same rows, the number and `TU` are two words side by side. The place in `raw` is found by the letters without spaces that the two texts have in
/// common ([`match_map`]), so a letter that the context has changed elsewhere does not matter, and a word that the network has written in one piece is never divided.
fn keep_thanks(raw: &[u8], text: &mut Vec<u8>) {
    if !text
        .split(|t| *t == SPACE)
        .any(|w| before_thanks(w).is_some())
    {
        return;
    }
    // the letters of the network, and whether a word begins at each of them; and behind the last one
    let (mut letters, mut begins, mut is_apart) = (Vec::new(), Vec::new(), true);
    for t in raw {
        if *t == SPACE {
            is_apart = true;
        } else {
            letters.push(*t);
            begins.push(std::mem::take(&mut is_apart));
        }
    }
    begins.push(true);
    let own: Vec<u8> = text.iter().copied().filter(|t| *t != SPACE).collect();
    let map = match_map(&letters, &own);
    // the places in `text` that get a space, and how many letters stand before the word
    let (mut at, mut before, mut spaces) = (0, 0, Vec::new());
    for word in text.split(|t| *t == SPACE) {
        if let Some(k) = before_thanks(word) {
            let n = word.len();
            let is_there = map[before].is_some_and(|q| {
                (0..n).all(|i| map[before + i] == Some(q + i))
                    && (0..=n).all(|i| begins[q + i] == (i == 0 || i == k || i == n))
            });
            if is_there {
                spaces.push(at + k);
            }
        }
        at += word.len() + 1;
        before += word.len();
    }
    for place in spaces.into_iter().rev() {
        text.insert(place, SPACE);
    }
}

/// The same for a number that ends the transmission before (`before`, the last word that the network wrote there) and a `TU` that begins this one (T67.80). The
/// language model of the context may take away the space with which the text of a transmission begins, and then the two stand glued on the screen.
fn keep_leading_thanks(before: &[u8], raw: &[u8], text: &mut Vec<u8>) {
    let Some(rest) = raw.strip_prefix(&[SPACE]) else {
        return;
    };
    let first = text.split(|t| *t == SPACE).next().unwrap_or_default();
    if rest.split(|t| *t == SPACE).next() == Some(first)
        && before_thanks(&[before, first].concat()) == Some(before.len())
    {
        text.insert(0, SPACE);
    }
}

/// The tokens of `tokens`, a text of `rows`, that begin in the rows `own`.
fn within(rows: &[f32], tokens: &[u8], own: &Range<usize>) -> Vec<u8> {
    if *own == (0..rows.len() / VOCAB) {
        return tokens.to_vec();
    }
    let at = ctc_places(rows, tokens);
    let inside = at.iter().zip(tokens).filter(|(row, _)| own.contains(row));
    inside.map(|(_, t)| *t).collect()
}

/// Index of the largest value of a row (the lowest index on ties).
fn argmax(row: &[f32]) -> usize {
    let mut best = 0usize;
    for (i, &v) in row.iter().enumerate() {
        if v > row[best] {
            best = i;
        }
    }
    best
}

/// Greedy tokens of `T x VOCAB` rows: argmax per frame (lowest index on ties), repeats collapsed,
/// blanks dropped.
fn greedy_tokens(rows: &[f32]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prev = usize::MAX;
    for r in rows.as_chunks::<VOCAB>().0 {
        let mut best = 0usize;
        for (i, &v) in r.iter().enumerate() {
            if v > r[best] {
                best = i;
            }
        }
        if best != prev && best != usize::from(BLANK) {
            out.push(best as u8);
        }
        prev = best;
    }
    out
}

/// The frame period of the output in seconds (for tests and documentation).
pub fn frame_period_s() -> f64 {
    1.0 / OUT_FPS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exchange_card_ends_an_over_at_the_pause_the_transmissions_end_at() {
        // L8-a7: one boundary for the card's sender rule and the zone check
        let engine = END_BLANK_FRAMES as f64 / OUT_FPS;
        assert!(
            (cw_lang::exchtracker::OVER_GAP_S - engine).abs() < 0.01,
            "{engine}"
        );
    }
    use cw_core::token::encode;
    use cw_lang::{CallBook, CallScorer};

    pub(super) fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    /// The same with the token of a space, whatever `encode` does with more of them.
    fn tok_spaced(s: &str) -> Vec<u8> {
        let words: Vec<Vec<u8>> = s.split(' ').map(tok).collect();
        words.join(&SPACE)
    }

    /// Log-probability rows: a certain token (0.98) with a little blank, or a given split.
    fn row(p: &[(u8, f64)]) -> Vec<f32> {
        let mut r = vec![-30.0f32; VOCAB];
        let rest: f64 = 1.0 - p.iter().map(|x| x.1).sum::<f64>();
        r[0] = (rest.max(1e-6)).ln() as f32;
        for &(t, v) in p {
            r[usize::from(t)] = v.ln() as f32;
        }
        r
    }

    /// Feeds `SP9A?C` as characters separated by blanks; the fifth character is B or 8.
    fn feed_call(buf: &mut ContextBuf, p_b: f64) {
        feed_call_from(buf, p_b, 0);
    }

    /// `feed_call` from output frame `start`; returns the frame after the silence that ends it.
    fn feed_call_from(buf: &mut ContextBuf, p_b: f64, start: u64) -> u64 {
        let (b, eight) = (tok("B")[0], tok("8")[0]);
        let mut index = start;
        let mut blanks = 0u64;
        let mut push = |buf: &mut ContextBuf, r: Vec<f32>| {
            let best = r
                .iter()
                .enumerate()
                .fold(0, |m, (i, &v)| if v > r[m] { i } else { m });
            blanks = if best == 0 { blanks + 1 } else { 0 };
            buf.frame(index, &r, blanks);
            index += 1;
        };
        for ch in ["S", "P", "9", "A", "?", "C"] {
            let r = if ch == "?" {
                row(&[(b, p_b * 0.98), (eight, (1.0 - p_b) * 0.98)])
            } else {
                row(&[(tok(ch)[0], 0.98)])
            };
            push(buf, r.clone());
            push(buf, r);
            push(buf, row(&[]));
        }
        // the end of the transmission: more than 1.5 s of silence
        for _ in 0..END_BLANK_FRAMES + 2 {
            push(buf, row(&[]));
        }
        index
    }

    /// Feeds `text` (characters of the token vocabulary, each certain, no spaces) from output
    /// frame `start`, as `feed_call` feeds its characters; returns the frame after the silence.
    pub(super) fn feed_text_from(buf: &mut ContextBuf, text: &str, start: u64) -> u64 {
        let mut index = start;
        let mut blanks = 0u64;
        for ch in text.chars() {
            let r = row(&[(tok(&ch.to_string())[0], 0.98)]);
            for (rr, blank) in [(r.clone(), false), (r, false), (row(&[]), true)] {
                blanks = if blank { blanks + 1 } else { 0 };
                buf.frame(index, &rr, blanks);
                index += 1;
            }
        }
        for _ in 0..END_BLANK_FRAMES + 2 {
            blanks += 1;
            buf.frame(index, &row(&[]), blanks);
            index += 1;
        }
        index
    }
    fn scorer(bonus: f32) -> Arc<dyn Scorer> {
        Arc::new(CallScorer {
            book: CallBook::from_calls(["SP9A8C".to_string()]),
            bonus,
        })
    }

    /// Counts the scorer calls: the beam search asks once per prefix and token, so the count
    /// grows with the beam width.
    struct Counting(std::sync::atomic::AtomicUsize);

    impl Scorer for Counting {
        fn extend(&self, _prefix: &[u8], _next: u8) -> f32 {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            0.0
        }

        fn finish(&self, _prefix: &[u8]) -> f32 {
            0.0
        }
    }

    /// The revisions of the `feed_call` transmission (`p_b` 0.55) with `buf`.
    fn revisions_with(mut buf: ContextBuf) -> Vec<Revision> {
        feed_call(&mut buf, 0.55);
        buf.wait();
        let mut out = Vec::new();
        buf.take(&mut out);
        out
    }

    #[test]
    fn the_default_width_gives_the_revisions_of_the_fixed_constants() {
        let a = revisions_with(ContextBuf::new(scorer(2.0)));
        let b =
            revisions_with(ContextBuf::new(scorer(2.0)).search_width(DEFAULT_BEAM, DEFAULT_N_BEST));
        assert_eq!(a.len(), 1);
        assert_eq!(a, b);
        assert_eq!((DEFAULT_BEAM, DEFAULT_N_BEST), (16, 3));
    }

    #[test]
    fn n_best_limits_the_alternatives_and_the_beam_limits_the_search() {
        // one hypothesis kept: no alternatives, the best text is the same
        let one = revisions_with(ContextBuf::new(scorer(2.0)).search_width(16, 1));
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].ctx, "SP9A8C");
        assert!(one[0].alternatives.is_empty());
        // a narrower beam searches fewer prefixes: fewer scorer calls on the same rows
        let wide = Arc::new(Counting(Default::default()));
        let narrow = Arc::new(Counting(Default::default()));
        let mut a = ContextBuf::new(wide.clone()).inline(true);
        feed_call(&mut a, 0.55);
        a.finish();
        let mut b = ContextBuf::new(narrow.clone())
            .inline(true)
            .search_width(2, 1);
        feed_call(&mut b, 0.55);
        b.finish();
        let (wide_n, narrow_n) = (
            wide.0.load(std::sync::atomic::Ordering::Relaxed),
            narrow.0.load(std::sync::atomic::Ordering::Relaxed),
        );
        assert!(narrow_n > 0 && narrow_n < wide_n, "{narrow_n} {wide_n}");
    }

    #[test]
    fn context_chooses_the_known_call_and_keeps_the_raw_text() {
        let mut buf = ContextBuf::new(scorer(2.0));
        feed_call(&mut buf, 0.55);
        buf.wait();
        let mut out = Vec::new();
        buf.wait();
        buf.take(&mut out);
        assert_eq!(out.len(), 1, "{out:?}");
        let r = &out[0];
        assert_eq!(r.raw, "SP9ABC");
        assert_eq!(r.ctx, "SP9A8C");
        assert!(r.alternatives.iter().all(|a| a != "SP9A8C"));
        assert_eq!(r.ctx_tokens, tok("SP9A8C"));
        assert_eq!(r.raw_tokens, tok("SP9ABC"));
        assert!(r.t_end > r.t_start);
        // handed out once
        let mut again = Vec::new();
        buf.wait();
        buf.take(&mut again);
        assert!(again.is_empty());
    }

    /// The rows of a network that writes `text`: sure of each letter, and hardly sure of a space.
    fn typed(text: &str) -> Vec<f32> {
        let mut rows = Vec::new();
        for c in text.chars() {
            let r = match c {
                ' ' => row(&[(SPACE, 0.55)]),
                c => row(&[(tok(&c.to_string())[0], 0.98)]),
            };
            rows.extend(r.clone());
            rows.extend(r);
            rows.extend(row(&[]));
        }
        rows
    }

    /// A scorer for which `14TU` and `SP9A8C` are callsigns, so that the context takes a space away.
    fn gluing() -> Arc<dyn Scorer> {
        Arc::new(CallScorer {
            book: CallBook::from_calls(["14TU", "SP9A8C"].map(String::from)),
            bonus: 3.0,
        })
    }

    /// The text, the revisions and the text that the next segment goes on with.
    fn glued_by_context(rows: &[f32]) -> (Option<Revision>, String) {
        let own = 0..rows.len() / VOCAB;
        let (rev, all) = revise(rows, &own, &[], &*gluing(), [0, own.end as u64], (16, 3));
        (rev, decode(&all))
    }

    #[test]
    fn a_number_and_tu_that_the_context_glues_keep_their_space() {
        // the scorer does glue them when nothing gives the space back
        let hyps = beam_search(&typed("5NN 14 TU K1ABC"), 16, 3, &*gluing());
        assert_eq!(decode(&hyps[0].tokens), "5NN 14TU K1ABC");
        // that was the only change: no revision
        let (rev, all) = glued_by_context(&typed("5NN 14 TU K1ABC"));
        assert_eq!((rev, all.as_str()), (None, "5NN 14 TU K1ABC"));
        // with another change before them the revision keeps the space
        let mut rows = typed("SP9A");
        let [b, eight] = [tok("B")[0], tok("8")[0]];
        let doubt = row(&[(b, 0.54), (eight, 0.44)]);
        rows.extend(doubt.clone().into_iter().chain(doubt).chain(row(&[])));
        rows.extend(typed("C 14 TU"));
        let (rev, all) = glued_by_context(&rows);
        let rev = rev.unwrap();
        assert_eq!(
            (rev.raw.as_str(), rev.ctx.as_str()),
            ("SP9ABC 14 TU", "SP9A8C 14 TU")
        );
        assert_eq!(rev.ctx_tokens, tok_spaced("SP9A8C 14 TU"));
        assert_eq!(all, "SP9A8C 14 TU");
        // a word that the network itself has written in one piece stays one
        let (rev, all) = glued_by_context(&typed("5NN 14TU K"));
        assert_eq!((rev, all.as_str()), (None, "5NN 14TU K"));
        let (rev, all) = glued_by_context(&typed("14 TU 14TU"));
        assert_eq!((rev, all.as_str()), (None, "14 TU 14TU"));
    }

    #[test]
    fn the_buffer_keeps_the_space_in_whole_transmissions_and_in_segments() {
        for rolling in [false, true] {
            let mut buf = ContextBuf::new(gluing()).inline(true).rolling(rolling);
            let rows = typed("5NN 14 TU K1ABC");
            let mut blanks = 0;
            let end = (0..END_BLANK_FRAMES + 2).flat_map(|_| row(&[]));
            let rows: Vec<f32> = rows.into_iter().chain(end).collect();
            for (j, r) in rows.as_chunks::<VOCAB>().0.iter().enumerate() {
                blanks = if argmax(r) == usize::from(BLANK) {
                    blanks + 1
                } else {
                    0
                };
                buf.frame(j as u64, r, blanks);
            }
            buf.finish();
            let (mut revs, mut texts) = (Vec::new(), Vec::new());
            buf.take(&mut revs);
            buf.take_transmissions(&mut texts);
            let texts: Vec<&str> = texts.iter().map(|t| t.text.as_str()).collect();
            assert_eq!(texts, ["5NN 14 TU K1ABC"], "{rolling}");
            assert!(revs.is_empty(), "{revs:?}");
        }
    }

    /// As the language model may, this scorer does not let a text begin with a space.
    struct Unspaced(Arc<dyn Scorer>);

    impl Scorer for Unspaced {
        fn extend(&self, prefix: &[u8], next: u8) -> f32 {
            let first = prefix.is_empty() && next == SPACE;
            self.0.extend(prefix, next) - if first { 20.0 } else { 0.0 }
        }

        fn finish(&self, prefix: &[u8]) -> f32 {
            self.0.finish(prefix)
        }
    }

    #[test]
    fn a_tu_that_begins_a_transmission_stays_apart_from_the_number_before() {
        let first = typed(" TU K1ABC");
        let scorer = || Arc::new(Unspaced(gluing()));
        let hyps = beam_search(&first, 16, 3, &*scorer());
        assert_eq!(decode(&hyps[0].tokens), "TU K1ABC");
        let own = 0..first.len() / VOCAB;
        let read = |before: &str| {
            let before = tok_spaced(before);
            let span = [0, own.end as u64];
            let (rev, all) = revise(&first, &own, &before, &*scorer(), span, (16, 3));
            (rev.map(|r| r.ctx), decode(&all))
        };
        for before in ["14", "599", "5NN14"] {
            assert_eq!(read(before), (None, " TU K1ABC".to_string()), "{before}");
        }
        // behind anything else the text of the context stays as it was
        for before in ["", "TEST", "K1", "12345"] {
            assert_eq!(read(before).0.as_deref(), Some("TU K1ABC"), "{before}");
        }
        // and the buffer remembers the number over the silence
        let end = || (0..END_BLANK_FRAMES + 2).flat_map(|_| row(&[]));
        let rows: Vec<f32> = typed("5NN 14")
            .into_iter()
            .chain(end())
            .chain(typed(" TU K1ABC"))
            .chain(end())
            .collect();
        let mut buf = ContextBuf::new(scorer()).inline(true);
        let mut blanks = 0;
        for (j, r) in rows.as_chunks::<VOCAB>().0.iter().enumerate() {
            blanks = if argmax(r) == usize::from(BLANK) {
                blanks + 1
            } else {
                0
            };
            buf.frame(j as u64, r, blanks);
        }
        buf.finish();
        let (mut revs, mut texts) = (Vec::new(), Vec::new());
        buf.take(&mut revs);
        buf.take_transmissions(&mut texts);
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(revs.is_empty(), "{revs:?}");
    }

    #[test]
    fn the_place_of_the_space_is_that_of_the_same_letters() {
        let kept = |raw: &str, text: &str| {
            let mut out = tok_spaced(text);
            keep_thanks(&tok_spaced(raw), &mut out);
            decode(&out)
        };
        for (raw, text, want) in [
            ("14 TU", "14TU", "14 TU"),
            ("5NN14 TU K", "5NN14TU K", "5NN14 TU K"),
            ("R 599 TU", "R 599TU", "R 599 TU"),
            // other letters before and behind do not matter
            ("K1ABC 5 TU E", "K1ABD 5TU T", "K1ABD 5 TU T"),
            // written in one piece by the network, also beside the same words written apart
            ("14TU 14 TU", "14TU 14TU", "14TU 14 TU"),
            ("14 TU 14TU", "14TU 14TU", "14 TU 14TU"),
            ("I4TU 14 TU", "14TU 14TU", "14TU 14 TU"),
            // not these letters, not two words, or not a number
            ("1A TU", "14TU", "14TU"),
            ("1 4 TU", "14TU", "14TU"),
            ("14 T U", "14TU", "14TU"),
            ("14 TUX", "14TU", "14TU"),
            ("K14 TU", "14TU", "14TU"),
            ("9A4 TU", "9A4TU", "9A4TU"),
        ] {
            assert_eq!(kept(raw, text), want, "{raw} | {text}");
        }
    }

    #[test]
    fn a_confident_acoustic_reading_is_not_changed_by_the_book() {
        // B at 99 %: the bonus of 2.0 does not outweigh ln(0.99 / 0.01) = 4.6
        let mut buf = ContextBuf::new(scorer(2.0));
        feed_call(&mut buf, 0.99);
        buf.wait();
        let mut out = Vec::new();
        buf.wait();
        buf.take(&mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn the_safeguard_drops_a_revision_the_acoustic_model_finds_much_worse() {
        // a huge bonus would win the ranking, but 8 is 4.6 nats worse than B: dropped
        let mut buf = ContextBuf::new(scorer(50.0));
        feed_call(&mut buf, 0.99);
        buf.wait();
        let mut out = Vec::new();
        buf.wait();
        buf.take(&mut out);
        assert!(out.is_empty(), "{out:?}");
        // the same bonus with B at 55 % is only 0.2 nats worse: the revision is made
        let mut buf = ContextBuf::new(scorer(50.0));
        feed_call(&mut buf, 0.55);
        buf.wait();
        buf.wait();
        buf.take(&mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn every_transmission_comes_out_revised_or_not() {
        // no revision (the scorer agrees with raw): the transmission still comes out, raw text
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        feed_call(&mut buf, 0.55);
        buf.wait();
        let mut tx = Vec::new();
        buf.take_transmissions(&mut tx);
        assert_eq!(tx.len(), 1);
        assert_eq!(tx[0].text, "SP9ABC");
        assert!(tx[0].t_end > tx[0].t_start);
        // a revision: its text, and the revision is still handed out by `take`
        let mut buf = ContextBuf::new(scorer(2.0));
        feed_call(&mut buf, 0.55);
        buf.wait();
        let mut tx = Vec::new();
        buf.take_transmissions(&mut tx);
        assert_eq!(tx[0].text, "SP9A8C");
        let mut revs = Vec::new();
        buf.take(&mut revs);
        assert_eq!(revs.len(), 1);
        // handed out once
        let mut again = Vec::new();
        buf.take_transmissions(&mut again);
        assert!(again.is_empty());
    }

    #[test]
    fn inline_search_gives_the_same_revisions_as_threads_and_spawns_nothing() {
        let run = |inline: bool| {
            let mut buf = ContextBuf::new(scorer(2.0)).inline(inline);
            feed_call(&mut buf, 0.55);
            feed_call(&mut buf, 0.99);
            let pending_after_feed = buf.jobs.len();
            buf.wait();
            let (mut revs, mut tx) = (Vec::new(), Vec::new());
            buf.take_transmissions(&mut tx);
            buf.take(&mut revs);
            (pending_after_feed, revs, tx)
        };
        let (threaded_pending, threaded_revs, threaded_tx) = run(false);
        let (inline_pending, inline_revs, inline_tx) = run(true);
        assert_eq!(inline_pending, 0, "no thread may be spawned inline");
        assert!(threaded_pending <= MAX_PENDING);
        assert_eq!(threaded_revs.len(), 1);
        assert_eq!(inline_revs.len(), threaded_revs.len());
        for (a, b) in inline_revs.iter().zip(&threaded_revs) {
            assert_eq!(
                (&a.raw, &a.ctx, &a.alternatives),
                (&b.raw, &b.ctx, &b.alternatives)
            );
            assert_eq!(
                (&a.raw_tokens, &a.ctx_tokens),
                (&b.raw_tokens, &b.ctx_tokens)
            );
            assert!((a.t_start - b.t_start).abs() < 1e-12 && (a.t_end - b.t_end).abs() < 1e-12);
        }
        let texts = |v: &[Transmission]| v.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&inline_tx), texts(&threaded_tx));
        assert_eq!(inline_tx.len(), 2);
    }

    #[test]
    fn rows_are_kept_only_on_request_and_do_not_change_the_revisions() {
        let run = |keep: bool| {
            let mut buf = ContextBuf::new(scorer(2.0)).inline(true).keep_rows(keep);
            feed_call(&mut buf, 0.55);
            feed_call(&mut buf, 0.99);
            buf.wait();
            let (mut revs, mut rows) = (Vec::new(), Vec::new());
            buf.take(&mut revs);
            buf.take_rows(&mut rows);
            let mut again = Vec::new();
            buf.take_rows(&mut again);
            assert!(again.is_empty(), "handed out once");
            (revs, rows)
        };
        let (plain, none) = run(false);
        let (kept, rows) = run(true);
        assert!(none.is_empty());
        assert_eq!(rows.len(), 2);
        assert_eq!(plain.len(), kept.len());
        assert_eq!(plain[0].ctx_tokens, kept[0].ctx_tokens);
        assert!(rows
            .iter()
            .all(|r| !r.rows.is_empty() && r.rows.len() % VOCAB == 0));
        // the rows are the ones the greedy text comes from
        assert_eq!(decode(&greedy_tokens(&rows[0].rows)), "SP9ABC");
    }

    #[test]
    fn set_keep_rows_turns_the_keeping_on_after_the_build() {
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).inline(true);
        feed_call(&mut buf, 0.55);
        buf.set_keep_rows(true);
        feed_call(&mut buf, 0.55);
        let mut rows = Vec::new();
        buf.take_rows(&mut rows);
        assert_eq!(rows.len(), 1, "only the transmission after the switch");
        assert_eq!(decode(&greedy_tokens(&rows[0].rows)), "SP9ABC");
    }

    #[test]
    fn the_kept_rows_are_bounded() {
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .keep_rows(true);
        for _ in 0..MAX_KEPT_ROWS + 3 {
            feed_call(&mut buf, 0.55);
        }
        let mut rows = Vec::new();
        buf.take_rows(&mut rows);
        assert_eq!(rows.len(), MAX_KEPT_ROWS);
    }

    #[test]
    fn the_default_mode_follows_the_target() {
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        assert_eq!(buf.jobs.is_inline(), cfg!(target_family = "wasm"));
    }

    #[test]
    fn no_revision_when_context_agrees_with_raw() {
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        feed_call(&mut buf, 0.55);
        buf.wait();
        let mut out = Vec::new();
        buf.wait();
        buf.take(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_long_transmission_does_not_grow_the_buffer_beyond_the_limit() {
        let mut buf = ContextBuf::new(scorer(2.0));
        let r = row(&[(tok("E")[0], 0.9)]);
        let mut peak = 0usize;
        for i in 0..2 * HARD_MAX_FRAMES as u64 + 123 {
            buf.frame(i, &r, 0); // never a blank: only the hard limit can cut
            peak = peak.max(buf.buffer_bytes());
        }
        // a few doublings of Vec growth at most: bounded by the limit, not by the length
        let limit = 2 * HARD_MAX_FRAMES * VOCAB * 4;
        assert!(peak <= limit, "{peak} > {limit}");
        buf.finish();
    }

    #[test]
    fn a_long_transmission_is_cut_at_a_blank_not_in_the_middle_of_a_character() {
        let mut buf = ContextBuf::new(scorer(2.0));
        let e = row(&[(tok("E")[0], 0.9)]);
        let blank = row(&[]);
        let mut blanks = 0u64;
        let mut cut_at = None;
        // characters of 2 frames with 1 blank between them
        for i in 0..(MAX_FRAMES as u64 + 40) {
            let is_blank = i % 3 == 2;
            blanks = if is_blank { blanks + 1 } else { 0 };
            buf.frame(i, if is_blank { &blank } else { &e }, blanks);
            if cut_at.is_none() && buf.rows.is_empty() {
                cut_at = Some((i, is_blank));
            }
        }
        let (i, on_blank) = cut_at.expect("the transmission is cut at the soft limit");
        assert!(i + 1 >= MAX_FRAMES as u64, "cut too early at frame {i}");
        assert!(on_blank, "cut at frame {i}, which is not a blank");
    }

    #[test]
    fn non_finite_input_never_produces_a_revision() {
        let mut buf = ContextBuf::new(scorer(50.0));
        let mut index = 0u64;
        for ch in ["S", "P", "9"] {
            let r = row(&[(tok(ch)[0], 0.98)]);
            buf.frame(index, &r, 0);
            buf.frame(index + 1, &r, 0);
            buf.frame(index + 2, &row(&[]), 1);
            index += 3;
        }
        // a row of NaN logits in the middle of the transmission
        buf.frame(index, &[f32::NAN; VOCAB], 0);
        for k in 1..=END_BLANK_FRAMES + 2 {
            buf.frame(index + k, &row(&[]), k);
        }
        buf.wait();
        let mut out = Vec::new();
        buf.take(&mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn revisions_computed_on_other_threads_come_out_in_time_order() {
        let mut buf = ContextBuf::new(scorer(2.0));
        for _ in 0..3 {
            let base = buf.last + 1;
            let mut blanks = 0u64;
            let mut index = base;
            let (b, eight) = (tok("B")[0], tok("8")[0]);
            for ch in ["S", "P", "9", "A", "?", "C"] {
                let r = if ch == "?" {
                    row(&[(b, 0.55 * 0.98), (eight, 0.45 * 0.98)])
                } else {
                    row(&[(tok(ch)[0], 0.98)])
                };
                for rr in [r.clone(), r, row(&[])] {
                    let best = rr
                        .iter()
                        .enumerate()
                        .fold(0, |m, (i, &v)| if v > rr[m] { i } else { m });
                    blanks = if best == 0 { blanks + 1 } else { 0 };
                    buf.frame(index, &rr, blanks);
                    index += 1;
                }
            }
            for _ in 0..END_BLANK_FRAMES + 2 {
                blanks += 1;
                buf.frame(index, &row(&[]), blanks);
                index += 1;
            }
        }
        buf.wait();
        let mut out = Vec::new();
        buf.take(&mut out);
        assert_eq!(out.len(), 3);
        assert!(out.windows(2).all(|w| w[0].t_start < w[1].t_start));
    }

    #[test]
    fn silence_before_the_first_character_is_not_buffered() {
        let mut buf = ContextBuf::new(scorer(2.0));
        for i in 0..1000 {
            buf.frame(i, &row(&[]), i + 1);
        }
        assert_eq!(buf.buffer_bytes(), 0);
        buf.finish(); // nothing to do, and no revision
        let mut out = Vec::new();
        buf.wait();
        buf.take(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn log_softmax_normalises_and_survives_bad_input() {
        let mut v = Vec::new();
        push_log_softmax(&[1.0, 2.0, 3.0], &mut v);
        let s: f32 = v.iter().map(|x| x.exp()).sum();
        assert!((s - 1.0).abs() < 1e-5);
        let mut bad = Vec::new();
        push_log_softmax(&[f32::NAN, f32::NAN], &mut bad);
        assert!(bad.iter().all(|x| *x == f32::NEG_INFINITY));
        assert!((frame_period_s() - 0.016).abs() < 1e-9);
    }

    /// The words of the channel's memory, oldest first.
    fn memory_words(buf: &ContextBuf) -> Vec<String> {
        buf.memory.iter().map(|(_, w)| w.clone()).collect()
    }

    /// Revisions and transmissions of a finished buffer, in time order.
    fn collect(buf: &mut ContextBuf) -> (Vec<Revision>, Vec<Transmission>) {
        buf.wait();
        let (mut revs, mut tx) = (Vec::new(), Vec::new());
        buf.take_transmissions(&mut tx);
        buf.take(&mut revs);
        (revs, tx)
    }

    #[test]
    fn the_memory_gives_a_later_transmission_the_word_of_an_earlier_one() {
        // the first transmission is certain (SP9ABC); the second is uncertain (B or 8, 8 is the
        // raw reading) and the channel's memory decides: revised with it, not without it
        let feed = |mut buf: ContextBuf| {
            let end = feed_call_from(&mut buf, 0.99, 0);
            feed_call_from(&mut buf, 0.45, end + 2000);
            collect(&mut buf).0
        };
        let on = feed(
            ContextBuf::new(Arc::new(cw_lang::NullScorer))
                .inline(true)
                .memory(None, 0.0),
        );
        assert_eq!(on.len(), 1, "{on:?}");
        assert_eq!(
            (on[0].raw.as_str(), on[0].ctx.as_str()),
            ("SP9A8C", "SP9ABC")
        );
        let off = feed(ContextBuf::new(Arc::new(cw_lang::NullScorer)).inline(true));
        assert!(off.is_empty(), "{off:?}");
    }

    #[test]
    fn the_memory_is_off_by_default_and_holds_nothing() {
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).inline(true);
        let end = feed_call_from(&mut buf, 0.99, 0);
        feed_call_from(&mut buf, 0.45, end + 2000);
        collect(&mut buf);
        assert!(!buf.memory_on);
        assert!(buf.memory.is_empty());
    }

    #[test]
    fn the_own_transmission_is_not_in_its_memory() {
        // alone on the channel, the uncertain transmission finds nothing to remember: no revision
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        feed_call_from(&mut buf, 0.45, 0);
        let (revs, tx) = collect(&mut buf);
        assert!(revs.is_empty(), "{revs:?}");
        assert_eq!(tx[0].text, "SP9A8C");
        // after it, the raw text (no revision was made) is what the memory holds
        assert_eq!(memory_words(&buf), vec!["SP9A8C".to_string()]);
    }

    #[test]
    fn the_memory_keeps_the_revised_text_and_not_the_raw_one() {
        // the callsign book revises the first transmission to SP9ABC: that is what is remembered
        let book = Arc::new(CallBook::from_calls(["SP9ABC".to_string()]));
        let scorer = Arc::new(CallScorer {
            book: (*book).clone(),
            bonus: 2.0,
        });
        let mut buf = ContextBuf::new(scorer).inline(true).memory(Some(book), 2.0);
        feed_call_from(&mut buf, 0.45, 0);
        let (revs, tx) = collect(&mut buf);
        assert_eq!(revs.len(), 1);
        assert_eq!(tx[0].text, "SP9ABC");
        assert_eq!(memory_words(&buf), vec!["SP9ABC".to_string()]);
    }

    #[test]
    fn the_memory_forgets_what_ended_more_than_ten_minutes_before() {
        let revisions_after = |gap_frames: u64| {
            let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
                .inline(true)
                .memory(None, 0.0);
            let end = feed_call_from(&mut buf, 0.99, 0);
            feed_call_from(&mut buf, 0.45, end + gap_frames);
            collect(&mut buf).0.len()
        };
        // 62.5 output frames a second: 30 000 frames are 480 s, 40 000 are 640 s
        assert_eq!(revisions_after(30_000), 1, "480 s is inside the window");
        assert_eq!(revisions_after(40_000), 0, "640 s is outside the window");
    }

    #[test]
    fn the_memory_holds_at_most_64_words_and_drops_the_oldest() {
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        let mut start = 0;
        for i in 0..MEMORY_MAX + 6 {
            start = feed_text_from(&mut buf, &format!("K{i:02}AB1"), start);
        }
        let words = memory_words(&buf);
        assert_eq!(words.len(), MEMORY_MAX);
        assert_eq!(words.first().map(String::as_str), Some("K06AB1"));
        assert_eq!(words.last().map(String::as_str), Some("K69AB1"));
    }

    #[test]
    fn a_word_again_is_remembered_once_in_the_newest_place() {
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        let mut start = 0;
        for w in ["K1AB2", "K2AB2", "K1AB2"] {
            start = feed_text_from(&mut buf, w, start);
        }
        assert_eq!(
            memory_words(&buf),
            vec!["K2AB2".to_string(), "K1AB2".to_string()]
        );
    }

    #[test]
    fn a_memory_moved_to_another_buffer_revises_its_first_transmission() {
        // channel A hears SP9ABC; its memory goes to channel B, which hears the uncertain call
        let mut a = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        feed_call_from(&mut a, 0.99, 0);
        collect(&mut a);
        let moved = a.take_memory();
        assert_eq!(moved.words.len(), 1, "{moved:?}");
        assert!(!moved.is_empty() && cw_core::decoder::ChannelMemory::default().is_empty());
        assert_eq!(moved.words[0].1, "SP9ABC");
        assert!(moved.words[0].0 > 0.0, "end time of the transmission");

        let mut b = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        b.set_memory(moved.clone());
        assert_eq!(b.take_memory(), moved, "the memory is kept as it was given");
        feed_call_from(&mut b, 0.45, 0);
        let revs = collect(&mut b).0;
        assert_eq!(revs.len(), 1, "{revs:?}");
        assert_eq!(revs[0].ctx, "SP9ABC");
    }

    #[test]
    fn a_moved_memory_counts_only_within_the_window_of_the_receiving_channel() {
        // the same memory, moved 700 s back in time: it is older than the window of the next
        // transmission of channel B, so it gives nothing
        let mut a = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        feed_call_from(&mut a, 0.99, 0);
        collect(&mut a);
        let mut b = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .memory(None, 0.0);
        b.set_memory(a.take_memory().shifted(-700.0));
        feed_call_from(&mut b, 0.45, 0);
        assert!(collect(&mut b).0.is_empty());
    }

    #[test]
    fn the_memory_skips_the_word_it_is_told_to_skip() {
        let run = |skip: Option<String>| {
            let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
                .inline(true)
                .memory(None, 0.0)
                .memory_skip(skip);
            feed_call_from(&mut buf, 0.99, 0);
            collect(&mut buf);
            memory_words(&buf)
        };
        assert_eq!(run(None), vec!["SP9ABC".to_string()]);
        assert!(run(Some("SP9ABC".to_string())).is_empty());
        assert_eq!(run(Some("DL1XYZ".to_string())), vec!["SP9ABC".to_string()]);
    }

    #[test]
    fn a_memory_is_not_set_on_a_buffer_without_memory() {
        let mut a = ContextBuf::new(Arc::new(cw_lang::NullScorer)).inline(true);
        a.set_memory(ChannelMemory {
            words: vec![(1.0, "SP9ABC".to_string())],
        });
        assert!(a.take_memory().words.is_empty());
        assert!(!a.memory_on());
    }

    #[test]
    fn a_word_of_the_callsign_book_with_the_memory_gives_the_same_revision() {
        // the book already pays SP9ABC; the memory adds nothing on top (the bigger bonus counts)
        let book = Arc::new(CallBook::from_calls(["SP9ABC".to_string()]));
        let run = |memory: bool| {
            let scorer = Arc::new(CallScorer {
                book: (*book).clone(),
                bonus: 2.0,
            });
            let mut buf = ContextBuf::new(scorer).inline(true);
            if memory {
                buf = buf.memory(Some(book.clone()), 2.0);
            }
            let end = feed_call_from(&mut buf, 0.99, 0);
            feed_call_from(&mut buf, 0.45, end + 2000);
            collect(&mut buf).0
        };
        let (with, without) = (run(true), run(false));
        assert_eq!(with.len(), 1);
        assert_eq!(with.len(), without.len());
        assert_eq!(with[0].ctx_tokens, without[0].ctx_tokens);
        assert_eq!(with[0].raw_tokens, without[0].raw_tokens);
    }

    #[test]
    fn the_memory_gives_the_same_revisions_on_threads_and_inline() {
        let run = |inline: bool| {
            let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
                .inline(inline)
                .memory(None, 0.0);
            let mut start = 0;
            for (p_b, word) in [
                (Some(0.99), ""),
                (Some(0.45), ""),
                (Some(0.45), ""),
                (None, "K1AB2"),
            ] {
                start = match (p_b, word) {
                    (Some(p), _) => feed_call_from(&mut buf, p, start) + 2000,
                    (None, w) => feed_text_from(&mut buf, w, start) + 2000,
                };
                // with the memory on, at most one search is running at any time
                assert!(buf.jobs.len() <= 1, "{}", buf.jobs.len());
            }
            let (revs, tx) = collect(&mut buf);
            let key: Vec<(String, String, Vec<u8>, Vec<u8>)> = revs
                .iter()
                .map(|r| {
                    (
                        r.raw.clone(),
                        r.ctx.clone(),
                        r.raw_tokens.clone(),
                        r.ctx_tokens.clone(),
                    )
                })
                .collect();
            let texts: Vec<String> = tx.iter().map(|t| t.text.clone()).collect();
            (key, texts)
        };
        let threaded = run(false);
        let inline = run(true);
        assert_eq!(threaded, inline);
        // the memory did something: both uncertain transmissions were revised with SP9ABC
        assert_eq!(inline.0.len(), 2, "{:?}", inline.0);
        assert!(inline.0.iter().all(|r| r.1 == "SP9ABC"));
        assert_eq!(inline.1.len(), 4);
    }

    #[test]
    fn greedy_tokens_collapse_repeats_and_drop_blanks() {
        let a = row(&[(5, 0.9)]);
        let b = row(&[]);
        let rows: Vec<f32> = [a.clone(), a.clone(), b.clone(), a.clone()].concat();
        assert_eq!(greedy_tokens(&rows), vec![5, 5]);
        assert!(greedy_tokens(&[]).is_empty());
    }
}

#[cfg(test)]
mod rolling_tests {
    use super::*;
    use cw_core::token::encode;
    use cw_lang::{CallBook, CallScorer};

    fn tok(s: &str) -> u8 {
        encode(s).unwrap()[0]
    }

    /// Log-probability row: the given tokens with the given probabilities, the rest blank.
    pub(super) fn row(p: &[(u8, f64)]) -> Vec<f32> {
        let mut r = vec![-30.0f32; VOCAB];
        let rest: f64 = 1.0 - p.iter().map(|x| x.1).sum::<f64>();
        r[0] = (rest.max(1e-6)).ln() as f32;
        for &(t, v) in p {
            r[usize::from(t)] = v.ln() as f32;
        }
        r
    }

    pub(super) fn blank() -> Vec<f32> {
        row(&[])
    }

    /// Frames of one character: two of the letter and a blank.
    fn letter(ch: &str) -> Vec<Vec<f32>> {
        let r = row(&[(tok(ch), 0.98)]);
        vec![r.clone(), r, blank()]
    }

    /// How a gap of `gap` blank frames between words says "space".
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        /// Nothing: blank frames only.
        None,
        /// One frame in the middle whose argmax is the space token.
        Argmax,
        /// One frame in the middle with this space probability (the argmax stays blank).
        Prob(f64),
    }

    /// `n` words of five `E` with gaps of `gap` frames.
    fn words(n: usize, gap: usize, mark: Mark) -> Vec<Vec<f32>> {
        let mut v = Vec::new();
        for _ in 0..n {
            for _ in 0..5 {
                v.extend(letter("E"));
            }
            v.extend(gap_frames(gap, mark));
        }
        v
    }

    fn gap_frames(gap: usize, mark: Mark) -> Vec<Vec<f32>> {
        let mut v = vec![blank(); gap];
        match mark {
            Mark::None => {}
            Mark::Argmax => v[gap / 2] = row(&[(SPACE, 0.9)]),
            Mark::Prob(p) => v[gap / 2] = row(&[(SPACE, p)]),
        }
        v
    }

    /// The call `SP9A?C` (B with probability `p_b`, else 8) as in `feed_call`, then the silence that
    /// ends the transmission.
    fn call_then_silence(p_b: f64) -> Vec<Vec<f32>> {
        let (b, eight) = (tok("B"), tok("8"));
        let mut v = Vec::new();
        for ch in ["S", "P", "9", "A", "?", "C"] {
            if ch == "?" {
                let r = row(&[(b, p_b * 0.98), (eight, (1.0 - p_b) * 0.98)]);
                v.extend([r.clone(), r, blank()]);
            } else {
                v.extend(letter(ch));
            }
        }
        v.extend(vec![blank(); END_BLANK_FRAMES as usize + 2]);
        v
    }

    fn is_blank_row(r: &[f32]) -> bool {
        argmax(r) == 0
    }

    /// Feeds `frames` from output frame `start` with the blank run the greedy decoder would count;
    /// returns the frame after the last.
    fn feed(buf: &mut ContextBuf, frames: &[Vec<f32>], start: u64) -> u64 {
        let mut blanks = 0u64;
        for (k, r) in frames.iter().enumerate() {
            blanks = if is_blank_row(r) { blanks + 1 } else { 0 };
            buf.frame(start + k as u64, r, blanks);
        }
        start + frames.len() as u64
    }

    fn rolling_buf() -> ContextBuf {
        ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .keep_rows(true)
            .rolling(true)
    }

    /// The segments (kept rows) after feeding `frames` and finishing.
    fn segments(mut buf: ContextBuf, frames: &[Vec<f32>]) -> Vec<TransmissionRows> {
        feed(&mut buf, frames, 0);
        buf.finish();
        let mut out = Vec::new();
        buf.take_rows(&mut out);
        out
    }

    fn rows_of(seg: &TransmissionRows) -> Vec<&[f32]> {
        seg.rows
            .as_chunks::<VOCAB>()
            .0
            .iter()
            .map(|r| &r[..])
            .collect()
    }

    fn lens(segs: &[TransmissionRows]) -> Vec<usize> {
        segs.iter().map(|s| s.rows.len() / VOCAB).collect()
    }

    pub(super) fn collect(buf: &mut ContextBuf) -> (Vec<Revision>, Vec<Transmission>) {
        buf.wait();
        let (mut revs, mut tx) = (Vec::new(), Vec::new());
        buf.take_transmissions(&mut tx);
        buf.take(&mut revs);
        (revs, tx)
    }

    fn call_scorer() -> Arc<dyn Scorer> {
        Arc::new(CallScorer {
            book: CallBook::from_calls(["SP9A8C".to_string()]),
            bonus: 2.0,
        })
    }

    /// Filler words with spaces (argmax) and then an uncertain call: ~11 s, so one cut.
    fn long_with_call(p_b: f64) -> Vec<Vec<f32>> {
        let mut v = words(8, 60, Mark::Argmax);
        v.extend(call_then_silence(p_b));
        v
    }

    #[test]
    fn rolling_off_is_the_same_as_the_default_on_a_transmission_of_70_s() {
        let run = |explicit: bool| {
            let mut buf = ContextBuf::new(call_scorer());
            if explicit {
                buf = buf.rolling(false);
            }
            // 70 s without a pause of 1.5 s: cut by the old limits, with calls to revise
            let mut v = Vec::new();
            while v.len() < 4400 {
                v.extend(words(3, 20, Mark::Argmax));
                v.extend(call_then_silence(0.55)[..18].to_vec());
                v.extend(vec![blank(); 20]);
            }
            feed(&mut buf, &v, 0);
            buf.finish();
            collect(&mut buf)
        };
        let (a, b) = (run(false), run(true));
        assert_eq!(a, b);
        assert!(
            a.1.len() >= 2,
            "70 s is cut by the old limits: {}",
            a.1.len()
        );
        assert!(!a.0.is_empty());
    }

    #[test]
    fn a_transmission_shorter_than_the_target_is_not_cut() {
        let run = |rolling: bool| {
            let mut buf = ContextBuf::new(call_scorer()).rolling(rolling);
            let mut v = words(3, 20, Mark::Argmax);
            v.extend(call_then_silence(0.55));
            feed(&mut buf, &v, 0);
            collect(&mut buf)
        };
        let (off, on) = (run(false), run(true));
        assert_eq!(off.0.len(), 1);
        assert_eq!(off, on);
    }

    #[test]
    fn a_long_transmission_is_cut_into_segments_that_cover_it_without_overlap() {
        // 40 s of words with a pause of about 1 s in the middle of which there is a space
        let frames = words(33, 60, Mark::Argmax);
        let mut buf = rolling_buf();
        let end = feed(&mut buf, &frames, 0);
        buf.finish();
        let mut segs = Vec::new();
        buf.take_rows(&mut segs);
        assert!(segs.len() >= 4, "{:?}", lens(&segs));
        assert_eq!(segs[0].start, 0);
        assert_eq!(segs.last().unwrap().last, end - 1);
        for w in segs.windows(2) {
            assert_eq!(w[1].start, w[0].last + 1, "no gap, no overlap");
            assert!(out_time(w[0].last) < out_time(w[1].start));
        }
        let n = segs.len();
        for (k, s) in segs.iter().enumerate() {
            let len = s.rows.len() / VOCAB;
            assert_eq!(len as u64, s.last - s.start + 1);
            assert!(len <= ROLL_FORCE_FRAMES, "{len}");
            if k + 1 < n {
                assert!(len >= ROLL_TARGET_FRAMES, "{len}");
                // the cut is in the middle of a run of blanks: blank on both sides, and the run
                // of 60 frames is shared in halves
                let tail = rows_of(s)
                    .iter()
                    .rev()
                    .take_while(|r| is_blank_row(r))
                    .count();
                let head = rows_of(&segs[k + 1])
                    .iter()
                    .take_while(|r| is_blank_row(r))
                    .count();
                assert!(tail >= 1 && head >= 1, "{tail} {head}");
                assert!(tail.abs_diff(head) <= 1, "{tail} {head}");
            }
        }
        // the sum of the segments is the transmission
        let sum: usize = lens(&segs).iter().sum();
        assert_eq!(sum as u64, end);
        assert!(buf.groups.is_empty());
    }

    /// The first segment of `frames` with `buf`, in frames.
    fn first_len(buf: ContextBuf, frames: &[Vec<f32>]) -> usize {
        lens(&segments(buf, frames))[0]
    }

    #[test]
    fn it_cuts_at_a_space_the_greedy_decoder_writes() {
        // words of 75 frames: the first boundary after 500 frames is at most one word later
        let n = first_len(rolling_buf(), &words(30, 60, Mark::Argmax));
        assert!(
            (ROLL_TARGET_FRAMES..ROLL_TARGET_FRAMES + 75).contains(&n),
            "{n}"
        );
        // without the space nothing in the gaps asks for a cut: only the hard limit does
        let n = first_len(rolling_buf(), &words(30, 60, Mark::None));
        assert!(n >= ROLL_HARD_FRAMES, "{n}");
    }

    #[test]
    fn a_word_boundary_cuts_a_segment_of_500_frames_but_not_one_of_499() {
        // letters only, but one run of two blanks followed by a space frame: the cut after the
        // first blank of the run gives a segment of `at + 1` frames
        let with_run_at = |at: usize| -> Vec<Vec<f32>> {
            let e = row(&[(tok("E"), 0.98)]);
            let mut f = vec![e.clone(); at];
            f.extend([blank(), blank(), row(&[(SPACE, 0.9)])]);
            f.extend(vec![e; 1000 - f.len()]);
            f
        };
        let segs = segments(rolling_buf(), &with_run_at(ROLL_TARGET_FRAMES - 1));
        assert_eq!(lens(&segs)[0], ROLL_TARGET_FRAMES);
        assert_eq!(segs[1].start, ROLL_TARGET_FRAMES as u64);
        // one frame earlier the segment would be 499 frames: no cut, and no other blank until
        // the forced cut
        let segs = segments(rolling_buf(), &with_run_at(ROLL_TARGET_FRAMES - 2));
        assert_eq!(lens(&segs)[0], ROLL_FORCE_FRAMES);
    }

    #[test]
    fn the_transmission_comes_out_only_when_it_has_ended() {
        let frames = long_with_call(0.55);
        let mut buf = ContextBuf::new(call_scorer()).inline(true).rolling(true);
        // past the first cut, before the end
        let cut_at = ROLL_TARGET_FRAMES + 100;
        feed(&mut buf, &frames[..cut_at], 0);
        assert_eq!(buf.seg_no, 1, "one segment is searched already");
        let mut tx = Vec::new();
        buf.take_transmissions(&mut tx);
        assert!(tx.is_empty(), "{tx:?}");
        assert_eq!(buf.groups.len(), 1);
        // the rest, fed on (the blank run of the caller goes on across the two calls)
        let mut blanks = frames[..cut_at]
            .iter()
            .rev()
            .take_while(|r| is_blank_row(r))
            .count() as u64;
        for (k, r) in frames.iter().enumerate().skip(cut_at) {
            blanks = if is_blank_row(r) { blanks + 1 } else { 0 };
            buf.frame(k as u64, r, blanks);
        }
        let (revs, tx) = collect(&mut buf);
        assert_eq!(tx.len(), 1);
        assert_eq!(revs.len(), 1);
        assert!(buf.groups.is_empty());
        // finishing again adds nothing
        buf.finish();
        let (revs, tx) = collect(&mut buf);
        assert!(revs.is_empty() && tx.is_empty());
    }

    /// The scorer of [`call_scorer`] that panics when a hypothesis with a `T` is finished.
    struct PanicsOnT(Arc<dyn Scorer>);

    impl Scorer for PanicsOnT {
        fn extend(&self, prefix: &[u8], next: u8) -> f32 {
            self.0.extend(prefix, next)
        }

        fn finish(&self, prefix: &[u8]) -> f32 {
            assert!(!prefix.contains(&tok("T")), "test: a search that panics");
            self.0.finish(prefix)
        }
    }

    #[test]
    fn a_segment_whose_search_panics_loses_its_transmission_and_nothing_else() {
        let mut buf = ContextBuf::new(Arc::new(PanicsOnT(call_scorer())))
            .inline(false)
            .rolling(true)
            .keep_rows(true);
        // a long transmission whose last segment has a T, then one with an uncertain call
        let mut v = words(8, 60, Mark::Argmax);
        for _ in 0..5 {
            v.extend(letter("T"));
        }
        v.extend(vec![blank(); END_BLANK_FRAMES as usize + 2]);
        let end = feed(&mut buf, &v, 0);
        let end = feed(&mut buf, &long_with_call(0.55), end + 50);
        buf.finish();
        let mut segs = Vec::new();
        buf.take_rows(&mut segs);
        let (revs, tx) = collect(&mut buf);
        assert!(segs.len() >= 4, "{:?}", lens(&segs));
        assert_eq!(tx.len(), 1, "{tx:?}");
        assert!(tx[0].text.ends_with("SP9A8C"));
        // it ends at the blank of `END_BLANK_FRAMES` (the blank of the last letter is the first),
        // three frames before the end of the silence
        assert!((tx[0].t_end - out_time(end - 4)).abs() < 1e-12);
        assert_eq!(revs.len(), 1, "{revs:?}");
        assert!(buf.groups.is_empty());
    }

    #[test]
    fn it_cuts_at_a_space_probability_that_is_not_the_argmax() {
        let n = first_len(rolling_buf(), &words(30, 60, Mark::Prob(0.3)));
        assert!(
            (ROLL_TARGET_FRAMES..ROLL_TARGET_FRAMES + 75).contains(&n),
            "{n}"
        );
        let above = first_len(rolling_buf(), &words(30, 60, Mark::Prob(0.06)));
        assert!(above < ROLL_TARGET_FRAMES + 75, "{above}");
        let below = first_len(rolling_buf(), &words(30, 60, Mark::Prob(0.04)));
        assert!(below >= ROLL_HARD_FRAMES, "{below}");
    }

    #[test]
    fn it_cuts_at_a_long_silence_only_when_the_speed_is_known() {
        // 20 WPM: a dot is 3.75 frames, 4.5 dots are 16.9 frames
        let with = |wpm: Option<f64>, gap: usize| {
            let mut buf = rolling_buf();
            buf.set_wpm(wpm);
            first_len(buf, &words(60, gap, Mark::None))
        };
        let long = with(Some(20.0), 20);
        assert!(
            (ROLL_TARGET_FRAMES..ROLL_TARGET_FRAMES + 35).contains(&long),
            "{long}"
        );
        // a gap of 15 frames and the blank of the letter before it: 16 frames, 4.3 dots
        assert!(
            with(Some(20.0), 15) >= ROLL_HARD_FRAMES,
            "16 frames are 4.3 dots"
        );
        assert!(with(None, 20) >= ROLL_HARD_FRAMES, "no speed, no rule");
        assert!(with(Some(f64::NAN), 20) >= ROLL_HARD_FRAMES);
        assert!(with(Some(0.0), 20) >= ROLL_HARD_FRAMES);
        // a slower channel: at 10 WPM 4.5 dots are 33.8 frames, so 20 frames are no boundary
        assert!(with(Some(10.0), 20) >= ROLL_HARD_FRAMES);
    }

    #[test]
    fn it_cuts_at_the_nearest_blank_frame_at_the_hard_limit() {
        // letters all the way; single blank frames (runs of one, no space anywhere)
        let frame_set = |blank_at: &[usize], n: usize| -> Vec<Vec<f32>> {
            let e = row(&[(tok("E"), 0.98)]);
            (0..n)
                .map(|i| {
                    if blank_at.contains(&i) {
                        blank()
                    } else {
                        e.clone()
                    }
                })
                .collect()
        };
        // blanks before the target and between target and hard limit do not cut
        let f = frame_set(&[100, 550, 624, 700], 1000);
        assert_eq!(lens(&segments(rolling_buf(), &f))[0], ROLL_HARD_FRAMES);
        // the first blank after the limit ends the segment, that blank included
        let f = frame_set(&[100, 550, 640], 1000);
        assert_eq!(lens(&segments(rolling_buf(), &f))[0], 641);
    }

    #[test]
    fn it_cuts_at_any_frame_when_there_is_no_blank_at_all() {
        let e = row(&[(tok("E"), 0.98)]);
        let f = vec![e; 1400];
        assert_eq!(
            lens(&segments(rolling_buf(), &f)),
            vec![ROLL_FORCE_FRAMES, ROLL_FORCE_FRAMES, 40]
        );
    }

    #[test]
    fn the_transmission_is_the_composition_of_its_segments() {
        let frames = long_with_call(0.55);
        let mut buf = ContextBuf::new(call_scorer())
            .inline(true)
            .rolling(true)
            .keep_rows(true);
        feed(&mut buf, &frames, 0);
        buf.finish();
        let mut segs = Vec::new();
        buf.take_rows(&mut segs);
        let (revs, tx) = collect(&mut buf);
        assert!(segs.len() >= 2, "{:?}", lens(&segs));
        assert_eq!(tx.len(), 1, "one transmission per transmission: {tx:?}");
        let text = format!("{}SP9A8C", "EEEEE ".repeat(8));
        assert_eq!(tx[0].text, text);
        assert!((tx[0].t_start - out_time(segs[0].start)).abs() < 1e-12);
        assert!((tx[0].t_end - out_time(segs.last().unwrap().last)).abs() < 1e-12);
        // the call is in the last segment and revised there; the revisions do not overlap
        assert_eq!(revs.len(), 1, "{revs:?}");
        // (the segment of the call begins with the words before it, after the cut)
        assert!(revs[0].ctx.ends_with("SP9A8C") && text.ends_with(&revs[0].ctx));
        assert!(revs[0].t_start > out_time(segs[0].last));
        // the same text as without the cut (the cut is in a pause)
        let mut whole = ContextBuf::new(call_scorer()).inline(true);
        feed(&mut whole, &frames, 0);
        whole.finish();
        let (wrevs, wtx) = collect(&mut whole);
        assert_eq!(wtx.len(), 1);
        assert_eq!(wtx[0], tx[0]);
        assert_eq!(wrevs.len(), 1);
        assert!(wrevs[0].ctx.ends_with(&revs[0].ctx));
    }

    /// Several long transmissions with uncertain calls, separated by pauses.
    fn several() -> Vec<Vec<f32>> {
        let mut v = Vec::new();
        for p_b in [0.55, 0.45, 0.99, 0.55] {
            v.extend(long_with_call(p_b));
            v.extend(vec![blank(); 30]);
        }
        v
    }

    type RevKey = (String, String, f64, f64);

    fn key(revs: &[Revision], tx: &[Transmission]) -> (Vec<RevKey>, Vec<Transmission>) {
        (
            revs.iter()
                .map(|r| (r.raw.clone(), r.ctx.clone(), r.t_start, r.t_end))
                .collect(),
            tx.to_vec(),
        )
    }

    #[test]
    fn threads_and_inline_give_the_same_revisions_and_transmissions() {
        let run = |inline: bool, every: usize| {
            let mut buf = ContextBuf::new(call_scorer()).inline(inline).rolling(true);
            let frames = several();
            let (mut revs, mut tx) = (Vec::new(), Vec::new());
            let mut blanks = 0u64;
            for (k, r) in frames.iter().enumerate() {
                blanks = if is_blank_row(r) { blanks + 1 } else { 0 };
                buf.frame(k as u64, r, blanks);
                // the caller takes at its own pace, in portions of any size
                if every > 0 && k % every == 0 {
                    buf.take_transmissions(&mut tx);
                    buf.take(&mut revs);
                }
            }
            buf.finish();
            buf.wait();
            buf.take_transmissions(&mut tx);
            buf.take(&mut revs);
            revs.sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
            tx.sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
            key(&revs, &tx)
        };
        let base = run(true, 0);
        assert_eq!(base.1.len(), 4);
        // 0.55 and 0.55 are revised, 0.99 is certain and 0.45 is read as the call already
        assert_eq!(base.0.len(), 2, "{:?}", base.0);
        for every in [0, 1, 7, 100, 513] {
            assert_eq!(run(false, every), base, "threads, taking every {every}");
            assert_eq!(run(true, every), base, "inline, taking every {every}");
        }
    }

    #[test]
    fn the_memory_gives_the_same_result_on_threads_and_inline() {
        // the first transmission is certain (SP9ABC), the second uncertain: the memory of the
        // channel decides, whatever the threads do; the memory never takes its own segments
        let run = |inline: bool| {
            let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
                .inline(inline)
                .rolling(true)
                .memory(None, 0.0);
            let mut v = words(8, 60, Mark::Argmax);
            v.extend(call_then_silence(0.99));
            let mid = v.len();
            let mut w = words(8, 60, Mark::Argmax);
            w.extend(call_then_silence(0.45));
            let end = feed(&mut buf, &v, 0);
            feed(&mut buf, &w, end + 100);
            assert!(mid > ROLL_TARGET_FRAMES);
            let (revs, tx) = collect(&mut buf);
            (
                key(&revs, &tx),
                buf.memory.iter().map(|m| m.1.clone()).collect::<Vec<_>>(),
            )
        };
        let (threaded, inline) = (run(false), run(true));
        assert_eq!(threaded, inline);
        assert_eq!(inline.0 .0.len(), 1, "{:?}", inline.0 .0);
        assert!(inline.0 .0[0].1.ends_with("SP9ABC"));
        assert_eq!(inline.0 .1.len(), 2);
    }

    #[test]
    fn the_buffer_is_bounded_by_the_segment_and_not_by_the_transmission() {
        // 5 minutes of speech: the buffer never holds more than a segment (twice, for Vec growth)
        let limit = 2 * ROLL_FORCE_FRAMES * VOCAB * 4;
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).rolling(true);
        let frames = words(250, 60, Mark::Argmax); // 18750 frames
        let mut peak = 0usize;
        let mut blanks = 0u64;
        for (k, r) in frames.iter().enumerate() {
            blanks = if is_blank_row(r) { blanks + 1 } else { 0 };
            buf.frame(k as u64, r, blanks);
            peak = peak.max(buf.buffer_bytes());
        }
        assert!(peak > 0 && peak <= limit, "{peak} > {limit}");
        // no blank at all: the old limits end the transmissions, the forced cut the segments
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).rolling(true);
        let e = row(&[(tok("E"), 0.9)]);
        let mut peak = 0usize;
        for i in 0..18750u64 {
            buf.frame(i, &e, 0);
            peak = peak.max(buf.buffer_bytes());
        }
        assert!(peak <= limit, "{peak} > {limit}");
        buf.finish();
        let (_, tx) = collect(&mut buf);
        assert!(
            tx.len() >= 4,
            "limits of the whole transmission: {}",
            tx.len()
        );
    }

    #[test]
    fn the_old_limits_still_end_the_transmission_with_rolling_on() {
        // a transmission of 4500 frames without a pause: cut by HARD_MAX_FRAMES, text and
        // times of the whole
        let mut buf = ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .inline(true)
            .rolling(true);
        let frames = words(60, 60, Mark::Argmax); // 4500 frames
        feed(&mut buf, &frames, 0);
        let (_, tx) = collect(&mut buf);
        assert_eq!(tx.len(), 1, "one transmission at the limit of 60 s");
        let frames_in_tx = ((tx[0].t_end - tx[0].t_start) * OUT_FPS).round() as usize + 1;
        assert!(
            (MAX_FRAMES..HARD_MAX_FRAMES).contains(&frames_in_tx),
            "{frames_in_tx}"
        );
    }

    #[test]
    fn a_silence_after_a_cut_does_not_lose_the_next_segment() {
        // cut at the hard limit at the very last frame of the buffer, then blanks to the end
        let e = row(&[(tok("E"), 0.98)]);
        let mut f: Vec<Vec<f32>> = vec![e; 624];
        f.push(blank()); // the 625th frame: cut with an empty rest
        f.extend(vec![blank(); END_BLANK_FRAMES as usize + 3]);
        let segs = segments(rolling_buf(), &f);
        assert_eq!(segs[0].rows.len() / VOCAB, 625);
        assert_eq!(segs[1].start, 625);
        // the last segment holds blanks only; the transmission is the same as without the cut
        assert_eq!(segs.len(), 2);
        assert!(rows_of(&segs[1]).iter().all(|r| is_blank_row(r)));
        let mut buf = rolling_buf();
        feed(&mut buf, &f, 0);
        let (_, tx) = collect(&mut buf);
        assert_eq!(tx.len(), 1);
        let mut whole = ContextBuf::new(Arc::new(cw_lang::NullScorer)).inline(true);
        feed(&mut whole, &f, 0);
        let (_, wtx) = collect(&mut whole);
        assert_eq!(tx, wtx);
    }

    #[test]
    fn rolling_and_wpm_are_off_by_default() {
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        assert!(!buf.rolling && buf.wpm.is_none());
        let mut buf = buf.rolling(true);
        buf.set_wpm(Some(18.0));
        assert!(buf.rolling && buf.wpm == Some(18.0));
        buf.set_wpm(Some(-1.0));
        assert_eq!(buf.wpm, None);
        const { assert!(ROLL_TARGET_FRAMES < ROLL_HARD_FRAMES && ROLL_HARD_FRAMES < ROLL_FORCE_FRAMES) };
        const { assert!(ROLL_FORCE_FRAMES < MAX_FRAMES) };
    }

    fn fake_rev(t_start: f64, t_end: f64) -> Revision {
        Revision {
            t_start,
            t_end,
            raw: "A".into(),
            ctx: "B".into(),
            alternatives: Vec::new(),
            raw_tokens: Vec::new(),
            ctx_tokens: Vec::new(),
            ctx_times: Vec::new(),
            second: false,
            apart: false,
        }
    }

    fn fake_tag(seq: u64, t_end: f64) -> Tag {
        Tag {
            part: Some((0, seq as usize)),
            seq,
            t_end,
        }
    }

    fn fake_tx(t_start: f64, t_end: f64) -> Transmission {
        Transmission {
            t_start,
            t_end,
            text: "A".into(),
        }
    }

    /// Whether a word is over at the end of a transmission is told when the next text has come, or could not come in time any more.
    #[test]
    fn the_end_of_a_word_that_may_go_on_waits_for_the_next_text() {
        let open = |until_s: f64| Border {
            open_s: Some(until_s),
            joined: false,
            left_s: None,
        };
        let joined = Border {
            open_s: None,
            joined: true,
            left_s: None,
        };
        let begin = |buf: &mut ContextBuf, s: f64| buf.ends.begins.push_back(s);
        // the first text ends at 10 s, and its last word may go on until 10.4 s
        let first = |border: Border| {
            let mut buf = rolling_buf();
            begin(&mut buf, 5.0);
            buf.release(fake_tag(0, 10.0), None, border);
            buf.ends.now_s = 10.1;
            buf
        };
        assert_eq!(first(Border::default()).word_end(10.0), WordEnd::Over);
        let mut buf = first(open(10.4));
        assert_eq!(buf.word_end(10.0), WordEnd::Waits);
        assert_eq!(buf.word_end(8.0), WordEnd::Over, "another end");
        // nothing has come
        buf.ends.now_s = 10.5;
        assert_eq!(buf.word_end(10.0), WordEnd::Over);
        assert_eq!(buf.word_end(10.0), WordEnd::Over);
        // the next text began in time and is not judged yet
        for (border, want) in [(joined, WordEnd::GoesOn), (open(16.0), WordEnd::Over)] {
            let mut buf = first(open(10.4));
            begin(&mut buf, 10.3);
            buf.ends.now_s = 15.0;
            assert_eq!(buf.word_end(10.0), WordEnd::Waits);
            buf.release(fake_tag(1, 15.0), None, border);
            assert_eq!(buf.word_end(10.0), want);
            let later = border.open_s.map_or(WordEnd::Over, |_| WordEnd::Waits);
            assert_eq!(buf.word_end(15.0), later);
        }
        // it began too late
        let mut buf = first(open(10.4));
        begin(&mut buf, 10.5);
        buf.ends.now_s = 12.0;
        assert_eq!(buf.word_end(10.0), WordEnd::Over);
        // the channel ends
        let mut buf = first(open(10.4));
        buf.finish();
        assert_eq!(buf.word_end(10.0), WordEnd::Over);
        // what nobody asks for does not grow
        let mut ends = Ends::default();
        for k in 0..100 {
            ends.release(f64::from(k), joined);
            ends.waits = Some((f64::from(k), 1e9));
        }
        assert_eq!(ends.joined.len(), MAX_JOINED);
    }

    #[test]
    fn the_results_of_segments_are_released_in_segment_order_across_calls_of_take() {
        let mut buf = rolling_buf();
        buf.group_mut(0).total = Some(3);
        // segment 1 comes back first: it waits for segment 0
        buf.keep(
            fake_tag(1, 20.0),
            (
                fake_tx(10.0, 20.0),
                Some(fake_rev(10.0, 20.0)),
                Border::default(),
            ),
        );
        let mut out = Vec::new();
        buf.take(&mut out);
        assert!(out.is_empty());
        assert_eq!(buf.take_settled(), None);
        // segment 2 has no revision, still waits
        buf.keep(
            fake_tag(2, 30.0),
            (fake_tx(20.0, 30.0), None, Border::default()),
        );
        buf.take(&mut out);
        assert!(out.is_empty() && buf.take_settled().is_none());
        // segment 0 releases all three, in order
        buf.keep(
            fake_tag(0, 10.0),
            (
                fake_tx(0.0, 10.0),
                Some(fake_rev(0.0, 10.0)),
                Border::default(),
            ),
        );
        buf.take(&mut out);
        let starts: Vec<f64> = out.iter().map(|r| r.t_start).collect();
        assert_eq!(starts, vec![0.0, 10.0]);
        assert_eq!(buf.take_settled(), Some(30.0));
        assert_eq!(buf.take_settled(), None, "reported once");
        // the segments are finished with as far, each of the two calls reports for itself
        assert!(is_at(buf.take_judged(), 30.0));
        assert_eq!(buf.take_judged(), None);
    }

    /// Whether the time is there and is `t`.
    fn is_at(time: Option<f64>, t: f64) -> bool {
        time.is_some_and(|x| (x - t).abs() < 1e-9)
    }

    #[test]
    fn whole_transmissions_are_judged_in_their_order_whatever_search_ends_first() {
        let whole = |seq: u64, t_end: f64| Tag {
            part: None,
            ..fake_tag(seq, t_end)
        };
        let mut buf = ContextBuf::new(call_scorer());
        let mut out = Vec::new();
        // the revision of the second one is out at once, but the text before it is not judged yet
        buf.keep(
            whole(1, 20.0),
            (
                fake_tx(10.0, 20.0),
                Some(fake_rev(10.0, 20.0)),
                Border::default(),
            ),
        );
        buf.take(&mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(buf.take_judged(), None);
        buf.keep(whole(0, 5.0), (fake_tx(0.0, 5.0), None, Border::default()));
        assert_eq!(
            buf.take_judged(),
            None,
            "not before `take` has handed it out"
        );
        // `take_transmissions` hands out no revision, so it moves nothing either
        buf.take_transmissions(&mut Vec::new());
        assert_eq!(buf.take_judged(), None);
        buf.take(&mut out);
        assert!(is_at(buf.take_judged(), 20.0));
        assert_eq!(buf.take_judged(), None, "reported once");
        // a search that failed holds the later ones back no longer
        buf.keep(
            whole(3, 40.0),
            (fake_tx(30.0, 40.0), None, Border::default()),
        );
        buf.lose(whole(2, 30.0));
        buf.take(&mut out);
        assert!(is_at(buf.take_judged(), 40.0));
        assert_eq!(buf.take_settled(), None, "that is for segments only");
    }

    #[test]
    fn every_transmission_is_judged_with_or_without_threads() {
        let run = |inline: bool| {
            let mut buf = ContextBuf::new(call_scorer()).inline(inline);
            let mut v = call_then_silence(0.55);
            v.extend(call_then_silence(0.55));
            let (mut revs, mut seen, mut blanks) = (Vec::new(), Vec::new(), 0u64);
            for (k, r) in v.iter().enumerate() {
                blanks = if is_blank_row(r) { blanks + 1 } else { 0 };
                buf.frame(k as u64, r, blanks);
                if k % 50 < 49 && k + 1 < v.len() {
                    continue;
                }
                buf.wait();
                buf.take(&mut revs);
                if let Some(t) = buf.take_judged() {
                    // everything that ends before the time is out
                    seen.push((t, revs.len()));
                }
            }
            buf.finish();
            buf.take(&mut revs);
            let last = revs.iter().map(|r| r.t_end).fold(0.0, f64::max);
            (seen, last, buf.take_judged())
        };
        let (seen, last, _) = run(true);
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[0].0 < seen[1].0 && seen[1].0 >= last);
        assert_eq!((seen[0].1, seen[1].1), (1, 2));
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn a_lost_search_does_not_hold_the_later_segments_back() {
        let mut buf = rolling_buf();
        buf.keep(
            fake_tag(1, 20.0),
            (
                fake_tx(10.0, 20.0),
                Some(fake_rev(10.0, 20.0)),
                Border::default(),
            ),
        );
        buf.lose(fake_tag(0, 10.0));
        let mut out = Vec::new();
        buf.take(&mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(buf.take_settled(), Some(20.0));
    }

    #[test]
    fn settled_moves_forward_with_the_segments_and_ends_at_the_last_one() {
        for inline in [true, false] {
            let mut buf = ContextBuf::new(call_scorer()).inline(inline).rolling(true);
            let mut v = words(8, 60, Mark::Argmax);
            v.extend(call_then_silence(0.55));
            let mut seen = Vec::new();
            let mut revs = Vec::new();
            let mut at = 0u64;
            for chunk in v.chunks(100) {
                at = feed(&mut buf, chunk, at);
                buf.wait();
                buf.take(&mut revs);
                seen.extend(buf.take_settled());
            }
            buf.finish();
            buf.take(&mut revs);
            seen.extend(buf.take_settled());
            assert!(seen.len() >= 2, "{seen:?}");
            assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
            let last = revs.iter().map(|r| r.t_end).fold(0.0, f64::max);
            assert!(*seen.last().unwrap() >= last);
            assert_eq!(buf.take_settled(), None);
        }
    }

    #[test]
    fn nothing_is_settled_without_rolling() {
        let mut buf = ContextBuf::new(call_scorer()).inline(true);
        let mut v = words(8, 60, Mark::Argmax);
        v.extend(call_then_silence(0.55));
        feed(&mut buf, &v, 0);
        buf.finish();
        let mut revs = Vec::new();
        buf.take(&mut revs);
        assert!(!revs.is_empty());
        assert_eq!(buf.take_settled(), None);
    }
}

/// The second reading of a transmission from its sound (T67.7).
#[cfg(test)]
mod second_tests {
    use super::rolling_tests::{blank, collect, row};
    use super::tests::{feed_text_from, tok};
    use super::*;
    use crate::second::tests::{audio, keyed, reader};
    use crate::second::{Desk, SecondConfig};

    /// What a network writes that reads `text`, a sign for each one of `sent`, in the sound `audio(sent, ..)` that begins at
    /// `from_s`: the time, the token and its probability of every sign, three dots after its end, and a space between two words.
    fn written(sent: &str, text: &str, from_s: f64, p: f64) -> Vec<(f64, u8, f64)> {
        let (_, marks) = keyed(sent, 25);
        let mut end = marks.iter().map(|m| from_s + m.1 as f64 / 500.0);
        let mut out: Vec<(f64, u8, f64)> = Vec::new();
        for (sent, read) in tok(sent).into_iter().zip(tok(text)) {
            if sent == SPACE {
                let at = out[out.len() - 1].0;
                out.push((at + 0.1, SPACE, 0.9));
                continue;
            }
            let n = cw_core::morse::pattern(sent).unwrap().len();
            let last = end.by_ref().take(n).last().unwrap();
            out.push((last + 0.15, read, p));
        }
        out
    }

    /// Runs a channel with this sound and a network that writes `chars`, and gives its revisions and transmissions.
    fn channel(
        buf: ContextBuf,
        sound: &[f32],
        chars: &[(f64, u8, f64)],
        cut_s: Option<f64>,
    ) -> (Vec<Revision>, Vec<Transmission>) {
        channel_with(buf, sound, chars, cut_s, |_| ())
    }

    /// The same; `after` is called after every block of the sound.
    fn channel_with(
        mut buf: ContextBuf,
        sound: &[f32],
        chars: &[(f64, u8, f64)],
        cut_s: Option<f64>,
        mut after: impl FnMut(usize),
    ) -> (Vec<Revision>, Vec<Transmission>) {
        let (mut blanks, mut j) = (0, 0u64);
        let mut early = Vec::new();
        for (k, chunk) in sound.chunks(256).enumerate() {
            let heard = k * 256 + chunk.len();
            if cut_s.is_some_and(|t| (k * 256..heard).contains(&((8000.0 * t) as usize))) {
                buf.sound_cut();
            }
            buf.push_sound(chunk, 600.0);
            // a row needs the sound up to 0.49 s after its number
            while 128 * j as usize + 3920 <= heard {
                let t = out_time(j);
                let now = chars.iter().find(|c| t >= c.0 && t < c.0 + 0.04);
                blanks = if now.is_some() { 0 } else { blanks + 1 };
                let r = now.map_or_else(blank, |c| row(&[(c.1, c.2)]));
                buf.frame(j, &r, blanks);
                j += 1;
            }
            let n = early.len();
            buf.take(&mut early);
            // (a revision that comes later is not shown)
            let in_time = |r: &Revision| heard as f64 / 8000.0 - r.t_start < ROLLING_HORIZON_S;
            let threads = !buf.jobs.is_inline(); // they have less time here than on the air
            assert!(threads || !buf.rolling || early[n..].iter().all(in_time));
            after(k);
        }
        buf.finish();
        let (revisions, transmissions) = collect(&mut buf);
        early.extend(revisions);
        (early, transmissions)
    }

    fn with_reader() -> ContextBuf {
        let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        buf.second(Arc::new(r), HeardCalls::default(), 1.0)
    }

    /// T67.80 with the second opinion of a contest: the context glues a number and `TU`, and the final text has them apart.
    #[test]
    fn a_number_and_tu_stay_apart_in_the_final_text_with_the_second_opinion() {
        let text = "5NN 14 TU K1ABC";
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let scorer: Arc<dyn Scorer> = Arc::new(cw_lang::CallScorer {
            book: cw_lang::CallBook::from_calls(["14TU", "K1ABC"].map(String::from)),
            bonus: 3.0,
        });
        // a space of which the network is hardly sure
        let weak = |p: f64| {
            let mut chars = written(text, text, 0.0, p);
            chars
                .iter_mut()
                .filter(|c| c.1 == SPACE)
                .for_each(|c| c.2 = 0.55);
            chars
        };
        for p in [0.9, 0.99] {
            let r = reader(SecondConfig::default(), &["K1ABC"]);
            let buf = ContextBuf::new(Arc::clone(&scorer)).second(
                Arc::new(r),
                HeardCalls::default(),
                1.0,
            );
            let (revs, txs) = channel(buf, &sound, &weak(p), None);
            let last = txs.iter().map(|t| t.text.as_str()).collect::<Vec<_>>();
            assert_eq!(last, [text], "{p}");
            assert!(revs.iter().all(|r| r.ctx == text), "{revs:?}");
        }
    }

    #[test]
    fn an_uncertain_transmission_is_read_again_from_its_sound() {
        let sound = [audio("CQ TEST K1ABC", 0.05), audio("", 0.05)].concat();
        let wrong = |p| written("CQ TEST K1ABC", "CQ TEST K1AEC", 0.0, p);
        let (revs, txs) = channel(with_reader(), &sound, &wrong(0.9), None);
        assert_eq!(revs.len(), 1);
        assert_eq!(
            (revs[0].raw.as_str(), revs[0].ctx.as_str()),
            ("CQ TEST K1AEC", "CQ TEST K1ABC")
        );
        assert_eq!(revs[0].ctx_tokens, tok("CQ TEST K1ABC"));
        // the text of the network is in `raw`, so it is no alternative
        assert!(revs[0].alternatives.is_empty());
        assert_eq!(txs[0].text, "CQ TEST K1ABC");
        assert!(revs[0].second);
        // a network that is sure keeps its text
        let (revs, txs) = channel(with_reader(), &sound, &wrong(0.98), None);
        assert!(revs.is_empty() && txs[0].text == "CQ TEST K1AEC");
        // a text that the second reading confirms is reported too
        let right = written("CQ TEST K1ABC", "CQ TEST K1ABC", 0.0, 0.9);
        let (revs, txs) = channel(with_reader(), &sound, &right, None);
        assert!(revs.len() == 1 && revs[0].second && revs[0].alternatives.is_empty());
        assert_eq!((&revs[0].raw, &revs[0].ctx), (&txs[0].text, &txs[0].text));
        assert_eq!(txs[0].text, "CQ TEST K1ABC");
        // without a second reader, without its sound and with a sound that was cut in the middle nothing is read
        let plain = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        assert!(channel(plain, &sound, &wrong(0.9), None).0.is_empty());
        assert!(channel(with_reader(), &sound, &wrong(0.9), Some(3.0))
            .0
            .is_empty());
        let mut deaf = with_reader();
        feed_text_from(&mut deaf, "SP9ABC", 0);
        deaf.finish();
        assert_eq!(collect(&mut deaf).1[0].text, "SP9ABC");
    }

    #[test]
    fn a_callsign_and_a_report_in_one_word_get_a_space_also_when_nobody_reads_them_again() {
        let sent = "TU K1ABC5NN";
        let sound = [audio(sent, 0.05), audio("", 0.05)].concat();
        // the network is sure; the sound is read; the sound was cut, so that nobody confirms the text
        for (p, cut_s, second) in [
            (0.98, None, true),
            (0.9, None, true),
            (0.9, Some(3.0), false),
        ] {
            let chars = written(sent, sent, 0.0, p);
            let (revs, txs) = channel(with_reader(), &sound, &chars, cut_s);
            assert_eq!((revs.len(), revs[0].second), (1, second), "{p}");
            assert_eq!(
                (revs[0].raw.as_str(), revs[0].ctx.as_str()),
                (sent, "TU K1ABC 5NN")
            );
            assert_eq!(revs[0].ctx_tokens, tok("TU K1ABC 5NN"));
            assert_eq!(revs[0].ctx_times.is_empty(), !second);
            assert_eq!(txs[0].text, "TU K1ABC 5NN");
        }
    }

    #[test]
    fn a_word_of_two_transmissions_is_divided_between_them() {
        let sure = |text: &str, from_s: f64| written(text, text, from_s, 0.99);
        // the second transmission begins two seconds after the first one, and later than the text goes on in one line
        for (after_s, want) in [(2.0, " 5NN 14"), (3.1, "5NN 14")] {
            let mut chars = sure("CQ K1ABC", 0.0);
            let from_s = chars[chars.len() - 1].0 + after_s - sure("5NN 14", 0.0)[0].0;
            chars.extend(sure("5NN 14", from_s));
            let sound = vec![0.0; 8000 * (from_s + 6.0) as usize];
            let (revs, txs) = channel(with_reader(), &sound, &chars, None);
            let texts: Vec<&str> = txs.iter().map(|t| t.text.as_str()).collect();
            assert_eq!(texts, ["CQ K1ABC", want]);
            // only the second one is changed, and only by the space
            assert_eq!(revs.len(), usize::from(want != "5NN 14"));
            for r in &revs {
                assert_eq!((r.raw.as_str(), r.second), ("5NN 14", true));
                assert_eq!(r.ctx_times.len(), r.ctx_tokens.len());
                assert!(r.alternatives.is_empty());
            }
        }
    }

    /// The final text leaves out only the space of a silence, so the revision has to say which one that is.
    #[test]
    fn only_the_space_of_a_silence_is_marked() {
        for (p, one, two, want, apart) in [
            (0.99, "CQ UR5NN", "TU", " TU", true),
            (0.99, "CQ UR5NN", "TU = R", " TU = R", true),
            // the letters are read again, too
            (0.9, "CQ UR5NN", "DL2XYZ", " DL2XYZ", true),
            // two texts written as one word (T67.6), and words that are divided inside a text
            (0.99, "CQ K1ABC", "5NN 14", " 5NN 14", false),
            (0.99, "CQ UR5NN ", "TU = K1ABC5NN", "TU = K1ABC 5NN", false),
        ] {
            // two seconds of silence, or a new line
            let after_s = if one.ends_with(' ') { 3.1 } else { 2.0 };
            let one = one.trim();
            let mut chars = written(one, one, 0.0, 0.99);
            let ends_s = chars[chars.len() - 1].0;
            let from_s = ends_s + after_s - written(two, two, 0.0, p)[0].0;
            chars.extend(written(two, two, from_s, p));
            let mut sound = vec![0.0; (8000.0 * from_s) as usize];
            sound.extend(audio(two, 0.05));
            sound.extend(audio("", 0.05));
            let with = |silence_space: bool| {
                let cfg = SecondConfig {
                    silence_space,
                    ..SecondConfig::default()
                };
                let r = Arc::new(reader(cfg, &["K1ABC", "DL2XYZ"]));
                let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
                let buf = buf.second(r, HeardCalls::default(), 1.0);
                channel(buf, &sound, &chars, None).0
            };
            let revs = with(true);
            let of_two: Vec<_> = revs.iter().filter(|r| r.raw == two).collect();
            assert_eq!(of_two.len(), 1, "{two}: {revs:?}");
            assert_eq!((of_two[0].ctx.as_str(), of_two[0].apart), (want, apart));
            // on by default; switched off, the rule writes no space and changes nothing else
            assert!(SecondConfig::default().silence_space);
            let off = with(false);
            let of_two: Vec<_> = off.iter().filter(|r| r.raw == two).collect();
            let text = of_two.first().map_or(two, |r| r.ctx.as_str());
            assert_eq!(text, if apart { want.trim_start() } else { want });
            assert!(off.iter().all(|r| !r.apart));
        }
    }

    #[test]
    fn letters_that_nobody_sent_go_and_the_text_before_is_not_read_twice() {
        let first = audio("CQ K1ABC", 0.05);
        let from = first.len() as f64 / 8000.0;
        // the network writes two letters of noise in the second transmission, and hears the third one badly
        let sound = [
            first,
            audio("", 0.05),
            audio("DL2XYZ", 0.05),
            audio("", 0.05),
        ]
        .concat();
        let mut chars = written("CQ K1ABC", "CQ K1ABC", 0.0, 0.9);
        chars.push((from + 0.7, tok("E")[0], 0.6));
        chars.push((from + 0.9, tok("I")[0], 0.6));
        chars.extend(written("DL2XYZ", "DL2XY", from + 2.0, 0.9));
        let (revs, txs) = channel(with_reader(), &sound, &chars, None);
        let texts: Vec<&str> = txs.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["CQ K1ABC", "", "DL2XYZ"]);
        let revs: Vec<(&str, &str)> = revs
            .iter()
            .map(|r| (r.raw.as_str(), r.ctx.as_str()))
            .collect();
        let same = ("CQ K1ABC", "CQ K1ABC");
        assert_eq!(revs, [same, ("EI", ""), ("DL2XY", "DL2XYZ")]);
    }

    #[test]
    fn the_segments_of_a_long_transmission_are_read_one_by_one() {
        let text = "CQ TEST K1ABC K1ABC TEST = DL2XYZ 599 14 = DL2XYZ 599 14 K = R R TU CQ TEST K1ABC K1ABC TEST";
        let wrong = text.replace("K1ABC", "K1AEC").replace("DL2XYZ", "DL2XYE");
        let sound = [audio(text, 0.05), audio("", 0.05)].concat();
        let chars = written(text, &wrong, 0.0, 0.9);
        for inline in [false, true] {
            let buf = with_reader().rolling(true).inline(inline);
            let (revs, txs) = channel(buf, &sound, &chars, None);
            assert!(revs.len() > 2, "{}", revs.len());
            assert_eq!(txs.len(), 1);
            assert_eq!(txs[0].text, text);
        }
        // the same text as one transmission
        let (revs, txs) = channel(with_reader(), &sound, &chars, None);
        assert_eq!((revs.len(), txs[0].text.as_str()), (1, text));
    }

    const LONG: &str = "CQ TEST K1ABC K1ABC TEST = DL2XYZ 599 14 = DL2XYZ 599 14 K = R R TU CQ TEST K1ABC K1ABC TEST";

    /// The sound of [`LONG`] and a network that hears a sign of every callsign wrong.
    fn long() -> (Vec<f32>, Vec<(f64, u8, f64)>) {
        let wrong = LONG.replace("K1ABC", "K1AEC").replace("DL2XYZ", "DL2XYE");
        let sound = [audio(LONG, 0.05), audio("", 0.05), audio("", 0.05)].concat();
        (sound, written(LONG, &wrong, 0.0, 0.9))
    }

    #[test]
    fn a_transmission_in_parts_has_the_same_text_and_has_it_sooner() {
        let (sound, chars) = long();
        for inline in [false, true] {
            let buf = with_reader().in_parts(true).inline(inline);
            let (revs, txs) = channel(buf, &sound, &chars, None);
            assert_eq!(txs.len(), 1);
            assert_eq!(txs[0].text, LONG);
            assert!(revs.len() > 6 && revs.iter().all(|r| r.second));
            // the parts follow each other without a gap, none longer than its limits
            for w in revs.windows(2) {
                assert!((w[1].t_start - w[0].t_end - 0.016).abs() < 1e-9);
                let s = w[0].t_end - w[0].t_start;
                assert!((1.9..5.1).contains(&s), "{s}");
            }
        }
        // each is out soon after its end
        let (mut last, mut buf) = (Vec::new(), with_reader().in_parts(true).inline(true));
        let blocks: Vec<&[f32]> = sound.chunks(256).collect();
        let (mut blanks, mut j) = (0, 0u64);
        for (k, chunk) in blocks.iter().enumerate() {
            buf.push_sound(chunk, 600.0);
            while 128 * j as usize + 3920 <= (k + 1) * 256 {
                let t = out_time(j);
                let now = chars.iter().find(|c| t >= c.0 && t < c.0 + 0.04);
                blanks = if now.is_some() { 0 } else { blanks + 1 };
                let r = now.map_or_else(blank, |c| row(&[(c.1, c.2)]));
                buf.frame(j, &r, blanks);
                j += 1;
            }
            let mut revs = Vec::new();
            buf.take(&mut revs);
            // `settled` belongs to the segments of a conversation
            assert_eq!(buf.take_settled(), None);
            last.extend(revs.iter().map(|r| k as f64 * 0.032 - r.t_start));
        }
        assert!(last.len() > 6 && last.iter().all(|s| *s < 6.5), "{last:?}");
    }

    /// T67.32: a channel that ends while the others go on waits for no reading made elsewhere; one alone, and all of them at the end of the stream, make
    /// what is still missing. A reading that comes too late is left out in both (T67.33e).
    #[test]
    fn one_of_many_channels_is_never_held_up_by_a_reading() {
        let (sound, chars) = long();
        let run = |many: bool, hurried: bool| {
            let desk = Arc::new(Desk::default());
            desk.set_open(true);
            let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
            let r = Arc::new(r.with_desk(Arc::clone(&desk)));
            let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
            let buf = buf.second(r, HeardCalls::default(), 1.0);
            let mut buf = buf.in_parts(true).one_of_many(many);
            if hurried {
                buf.hurry();
            }
            // nobody answers
            let (revs, txs) = channel(buf, &sound, &chars, None);
            assert_eq!((txs.len(), desk.waiting()), (1, 0));
            assert!(revs.is_sorted_by(|a, b| a.t_end <= b.t_start));
            let read = revs.iter().filter(|r| r.second).count();
            (read, desk.left_out())
        };
        // the last 11.75 s before the end are read when the stream ends
        let (read, late) = run(true, false);
        assert!(read > 0 && late > 0, "{read} {late}");
        // one that is alone waits for its readings whatever the others do
        assert_eq!(run(false, true), (read, late));
        let (none, more) = run(true, true);
        assert!(none == 0 && more > late, "{none} {more} {late}");
    }

    /// A search that runs on a thread is waited for, also by a channel in a hurry whose next searches would run here.
    #[test]
    fn a_channel_in_a_hurry_waits_for_a_search_that_runs_on_a_thread() {
        let mut buf = with_reader().one_of_many(true).inline(false);
        buf.push_sound(
            &[audio("CQ TEST K1ABC", 0.05), audio("", 0.05)].concat(),
            600.0,
        );
        let chars = written("CQ TEST K1ABC", "CQ TEST K1AEC", 0.0, 0.9);
        let mut blanks = 0;
        for j in 0..(chars[chars.len() - 1].0 * 62.5) as u64 + 200 {
            let t = out_time(j);
            let now = chars.iter().find(|c| t >= c.0 && t < c.0 + 0.04);
            blanks = if now.is_some() { 0 } else { blanks + 1 };
            let r = now.map_or_else(blank, |c| row(&[(c.1, c.2)]));
            buf.frame(j, &r, blanks);
        }
        assert!(buf.jobs.len() == 1 && buf.jobs.next_here().is_none());
        buf = buf.inline(true);
        buf.hurry();
        let (revs, _) = collect(&mut buf);
        assert!(revs.len() == 1 && revs[0].second, "{revs:?}");
        assert!(buf.jobs.is_empty());
    }

    #[test]
    fn a_space_that_the_network_has_written_never_goes_away_until_the_next_part() {
        let (sound, chars) = long();
        // a contest, and a text by hand of which the network is clearly unsure
        for (by_hand, p) in [(false, 0.9), (true, 0.6)] {
            let cfg = SecondConfig {
                by_hand,
                ..SecondConfig::default()
            };
            let chars: Vec<_> = chars.iter().map(|c| (c.0, c.1, c.2.min(p))).collect();
            let r = Arc::new(reader(cfg, &["K1ABC", "DL2XYZ"]));
            let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).inline(true);
            let buf = buf.second(r, HeardCalls::default(), 1.0).in_parts(true);
            let (revs, _) = channel(buf, &sound, &chars, None);
            let text: String = revs.iter().map(|r| r.ctx.as_str()).collect();
            assert_eq!(text, LONG, "{by_hand}");
            let spaced: Vec<_> = revs.iter().filter(|r| r.raw.ends_with(' ')).collect();
            assert!(spaced.len() >= 2, "{by_hand} {revs:?}");
            assert!(spaced.iter().all(|r| r.ctx.ends_with(' ')), "{spaced:?}");
        }
    }

    #[test]
    fn there_are_no_parts_without_a_second_reader() {
        let (sound, chars) = long();
        let plain = || ContextBuf::new(Arc::new(cw_lang::NullScorer));
        let want = channel(plain(), &sound, &chars, None);
        let got = channel(plain().in_parts(true), &sound, &chars, None);
        assert_eq!(format!("{got:?}"), format!("{want:?}"));
        assert!(!plain().in_parts(true).parts && !with_reader().in_parts(false).parts);
    }

    /// A buffer in parts with these runs of rows: a token, or blank, and how often, the space with this probability in the blank ones.
    fn with_rows(runs: &[(u8, usize, f64)]) -> ContextBuf {
        let mut buf = with_reader().in_parts(true);
        buf.start = 1000;
        for &(t, n, space) in runs {
            let r = match t {
                BLANK => row(&[(SPACE, space)]),
                t => row(&[(t, 0.9)]),
            };
            for _ in 0..n {
                buf.rows.extend(&r);
            }
        }
        buf
    }

    #[test]
    fn a_part_ends_in_the_best_gap() {
        let [e, o] = ["E", "0"].map(|x| tok(x)[0]);
        let cut = |runs: &[(u8, usize, f64)]| with_rows(runs).best_cut(272);
        let gaps = |a: f64, b: f64, c: f64| {
            [
                (e, 120, 0.0),
                (BLANK, 30, a),
                (e, 2, 0.0),
                (BLANK, 20, b),
                (e, 2, 0.0),
                (BLANK, 40, c),
                (e, 100, 0.0),
            ]
        };
        // the last one with a space of the network before it or after it
        for (space, want) in [(2, (162, (1172, e))), (4, (194, (1214, e)))] {
            let mut written = gaps(0.3, 0.0, 0.0);
            written[space].0 = SPACE;
            assert_eq!(cut(&written), Some(want));
        }
        // or the likeliest one, or the longest one
        assert_eq!(cut(&gaps(0.1, 0.2, 0.06)), Some((162, (1172, e))));
        assert_eq!(cut(&gaps(0.01, 0.04, 0.02)), Some((194, (1214, e))));
        // the network waits for the end of a long character: that is no gap
        let long = [
            (e, 120, 0.0),
            (BLANK, 40, 0.0),
            (e, 2, 0.0),
            (BLANK, 70, 0.0),
            (o, 80, 0.0),
        ];
        assert_eq!(cut(&long), Some((140, (1160, e))));
        // at a higher speed its length is shorter
        let mut buf = with_rows(&long);
        buf.set_wpm(Some(60.0));
        assert_eq!(buf.best_cut(272), Some((197, (1232, o))));
        // too near to the start or to the end, or not over yet
        let near = [(e, 100, 0.0), (BLANK, 40, 0.9), (e, 200, 0.0)];
        assert_eq!(cut(&near), None);
        let near = [(e, 260, 0.0), (BLANK, 30, 0.9), (e, 30, 0.0)];
        assert_eq!(cut(&near), None);
        assert_eq!(cut(&[(e, 200, 0.0), (BLANK, 100, 0.9)]), None);
    }

    #[test]
    fn a_part_waits_when_the_transmission_may_be_over_and_ends_in_any_case() {
        let e = tok("E")[0];
        // the numbers of the rows with which the parts begin
        let starts = |runs: &[(u8, usize)]| {
            let mut buf = with_reader().in_parts(true);
            let (mut j, mut blanks) = (0u64, 0);
            let mut starts = vec![0];
            for &(t, n) in runs {
                for _ in 0..n {
                    blanks = if t == BLANK { blanks + 1 } else { 0 };
                    let r = if t == BLANK {
                        blank()
                    } else {
                        row(&[(t, 0.9)])
                    };
                    buf.frame(j, &r, blanks);
                    j += 1;
                    if starts[starts.len() - 1] != buf.start {
                        starts.push(buf.start);
                    }
                }
            }
            (starts, buf.seg_no)
        };
        // a gap in the middle: cut when 312 rows are there
        let gap = [(e, 150), (BLANK, 20), (e, 141)];
        assert_eq!(starts(&gap).0, [0]);
        assert_eq!(starts(&[&gap[..], &[(e, 1)]].concat()).0, [0, 160]);
        // the last 45 rows are blank: it waits, and the transmission ends as a whole ...
        let quiet = [(e, 150), (BLANK, 20), (e, 90), (BLANK, 93)];
        assert_eq!(starts(&quiet).0, [0]);
        // ... or goes on: that was the longest gap
        assert_eq!(starts(&[&quiet[..], &[(e, 1)]].concat()).0, [0, 307]);
        // no gap at all: the first blank row after 6.5 s, or any
        let none = [(e, 420), (BLANK, 5), (e, 5)];
        assert_eq!(starts(&none).0, [0, 421]);
        assert_eq!(starts(&[(e, 470)]).0, [0, 461]);
    }

    /// Where the stretches of a buffer begin whose network hears a letter in every 25 rows, with this confidence at a row, and a space after every fourth.
    fn stretches(by_hand: bool, parts: bool, p: impl Fn(usize) -> f64) -> Vec<u64> {
        let cfg = SecondConfig {
            by_hand,
            ..SecondConfig::default()
        };
        let r = Arc::new(reader(cfg, &[]));
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).rolling(true);
        let mut buf = buf.second(r, HeardCalls::default(), 1.0).in_parts(parts);
        let (mut starts, mut blanks) = (vec![0], 0);
        for j in 0..1900usize {
            let r = match (j % 25, j % 100) {
                (0, _) => row(&[(tok("E")[0], p(j))]),
                (_, 88) => row(&[(SPACE, 0.9)]),
                _ => blank(),
            };
            blanks = if j % 25 == 0 || j % 100 == 88 {
                0
            } else {
                blanks + 1
            };
            buf.frame(j as u64, &r, blanks);
            if starts[starts.len() - 1] != buf.start {
                starts.push(buf.start);
            }
        }
        starts
    }

    #[test]
    fn a_text_by_hand_has_the_segments_of_today_and_early_parts_only_where_the_network_is_clearly_unsure(
    ) {
        let today = stretches(true, false, |_| 0.99);
        assert!(today.len() >= 4, "{today:?}");
        // the network is sure: nothing is cut early
        assert_eq!(stretches(true, true, |_| 0.99), today);
        // nor when it is only a little unsure
        assert_eq!(stretches(true, true, |_| 0.85), today);
        // it is clearly unsure inside the second segment: that one is divided, and all borders of today stay
        let (from, to) = (today[1] as usize, today[2] as usize);
        let some = stretches(true, true, |j| {
            if (from..from + 150).contains(&j) {
                0.6
            } else {
                0.99
            }
        });
        assert!(today.iter().all(|s| some.contains(s)), "{some:?} {today:?}");
        let early: Vec<_> = some.iter().filter(|s| !today.contains(s)).collect();
        assert!(
            !early.is_empty() && early.iter().all(|s| (from..to).contains(&(**s as usize))),
            "{some:?}"
        );
        // the best gap waits, although the network is clearly unsure of all rows together: no cut at the row that comes just then
        let later = stretches(true, true, |j| if j < 366 { 0.82 } else { 0.55 });
        assert!(!later.contains(&406), "{later:?}");
        // it is clearly unsure everywhere: every segment is divided
        let all = stretches(true, true, |_| 0.6);
        assert!(
            today.iter().all(|s| all.contains(s)) && all.len() >= 2 * today.len() - 1,
            "{all:?}"
        );
        // outside conversations it does not matter how sure it is
        let parts = stretches(false, true, |_| 0.99);
        assert_eq!(parts, stretches(false, true, |_| 0.6));
        assert!(parts.windows(2).all(|w| w[1] - w[0] < 400), "{parts:?}");
    }

    /// A buffer for a conversation, in segments and parts, that hears more of the sound after a border or not (T74.1b).
    fn talk(later_sound: bool) -> ContextBuf {
        let cfg = SecondConfig {
            by_hand: true,
            later_sound,
            ..SecondConfig::default()
        };
        let r = Arc::new(reader(cfg, &["K1ABC", "DL2XYZ"]));
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).rolling(true);
        let buf = buf.second(r, HeardCalls::default(), 1.0).in_parts(true);
        buf.inline(true)
    }

    #[test]
    fn a_segment_of_a_conversation_is_read_when_two_seconds_after_it_have_come() {
        let (sound, chars) = long();
        // clearly unsure at some places only: there are segments and early parts
        for p in [0.9, 0.6] {
            let chars: Vec<_> = chars.iter().map(|c| (c.0, c.1, c.2.min(p))).collect();
            let run = |later| {
                let mut out: Vec<(f64, Revision)> = Vec::new();
                let (mut buf, mut blanks, mut j) = (talk(later), 0, 0u64);
                for (k, chunk) in sound.chunks(256).enumerate() {
                    buf.push_sound(chunk, 600.0);
                    while 128 * j as usize + 3920 <= (k + 1) * 256 {
                        let t = out_time(j);
                        let now = chars.iter().find(|c| t >= c.0 && t < c.0 + 0.04);
                        blanks = if now.is_some() { 0 } else { blanks + 1 };
                        let r = now.map_or_else(blank, |c| row(&[(c.1, c.2)]));
                        buf.frame(j, &r, blanks);
                        let mut revs = Vec::new();
                        buf.take(&mut revs);
                        out.extend(revs.into_iter().map(|r| (t, r)));
                        j += 1;
                    }
                }
                buf.finish();
                let (revs, txs) = collect(&mut buf);
                assert!(revs.is_empty() && buf.held.is_empty() && buf.earlier.is_empty());
                assert_eq!((txs.len(), txs[0].text.as_str()), (1, LONG), "{p} {later}");
                out
            };
            let (today, rule) = (run(false), run(true));
            for out in [&today, &rule] {
                let text: String = out.iter().map(|r| r.1.ctx.as_str()).collect();
                assert_eq!(text, LONG);
                for w in out.windows(2) {
                    assert!((w[1].1.t_start - w[0].1.t_end - 0.016).abs() < 1e-9);
                }
            }
            // the last one ends with the transmission and waits for nothing
            let waits = |out: &[(f64, Revision)]| {
                let inside = &out[..out.len() - 1];
                inside.iter().map(|r| r.0 - r.1.t_end).collect::<Vec<_>>()
            };
            assert!(waits(&today).iter().any(|s| *s < 0.5), "{today:?}");
            assert!(waits(&rule).iter().all(|s| *s > 1.49), "{rule:?}");
            // less than two seconds only where it is as long as the longest segment without the rule
            let whole = |r: &(f64, Revision)| r.0 - r.1.t_end > 1.99 || r.0 - r.1.t_start > 9.98;
            assert!(rule[..rule.len() - 1].iter().all(whole), "{rule:?}");
            // in time for the screen, with room for the reading
            assert!(rule.iter().all(|r| r.0 - r.1.t_start < 10.1), "{rule:?}");
        }
    }

    #[test]
    fn a_stretch_that_waits_is_read_when_the_sound_is_cut() {
        let (sound, chars) = long();
        // the first segment is over and has not yet the sound after it
        let (revs, txs) = channel(talk(true), &sound, &chars, Some(11.5));
        assert!(
            revs[0].second && revs[0].t_end < 11.0 && LONG.starts_with(&revs[0].ctx),
            "{revs:?}"
        );
        assert_eq!(txs.len(), 1);
    }

    #[test]
    fn a_word_that_a_border_divides_is_put_right_once_with_the_sound_on_both_sides() {
        let (_, chars) = long();
        // no sound: the context alone, which knows a callsign that the network is not sure of
        let run = |later| {
            let mut buf = talk(later);
            buf.scorer = Arc::new(cw_lang::CallScorer {
                book: cw_lang::CallBook::from_calls(["K1ABC".to_string()]),
                bonus: 2.0,
            });
            let (mut blanks, mut peak) = (0, 0);
            for j in 0..(52.0 * 62.5) as u64 {
                let t = out_time(j);
                let now = chars.iter().position(|c| t >= c.0 && t < c.0 + 0.04);
                blanks = if now.is_some() { 0 } else { blanks + 1 };
                let in_call = |k: usize| k > 0 && [chars[k - 1].1, chars[k].1] == *tok("AE");
                let r = match now.map(|k| (in_call(k), chars[k])) {
                    Some((true, c)) => row(&[(c.1, 0.5), (tok("B")[0], 0.4)]),
                    Some((false, c)) => row(&[(c.1, 0.95)]),
                    None => blank(),
                };
                buf.frame(j, &r, blanks);
                peak = peak.max(buf.buffer_bytes());
            }
            buf.finish();
            assert!(
                peak < 2 * ROLL_FORCE_FRAMES * VOCAB * 4 + (1 << 20),
                "{peak}"
            );
            let (revs, txs) = collect(&mut buf);
            for r in &revs {
                assert_eq!(r.raw_tokens.len(), r.ctx_tokens.len(), "{r:?}");
            }
            assert_eq!(txs.len(), 1);
            let divided = revs.iter().any(|r| r.raw.ends_with("K1A"));
            (divided, txs[0].text.matches("K1ABC").count())
        };
        let all = LONG.matches("K1ABC").count();
        assert_eq!((run(true), run(false)), ((true, all), (false, all)));
    }

    #[test]
    fn only_a_conversation_in_parts_hears_what_comes_later() {
        assert!(talk(true).later && !talk(false).later);
        // one of many channels has no time for it
        let many = talk(true).one_of_many(true);
        assert!(!many.later && !many.in_parts(true).later);
        assert!(talk(true).one_of_many(false).later);
        let r = || {
            Arc::new(reader(
                SecondConfig {
                    later_sound: true,
                    ..SecondConfig::default()
                },
                &[],
            ))
        };
        let buf = || ContextBuf::new(Arc::new(cw_lang::NullScorer)).rolling(true);
        // nobody keys by hand, or no parts
        let contest = buf().second(r(), HeardCalls::default(), 1.0).in_parts(true);
        assert!(!contest.later);
        assert!(!talk(true).in_parts(false).later);
        assert!(!SecondConfig::default().later_sound && !SecondConfig::talk().later_sound);
    }

    #[test]
    fn a_text_is_the_part_of_what_was_heard() {
        let at = |t: &str, p: f64| row(&[(tok(t)[0], p)]);
        let rows = [
            blank(),
            at("A", 0.9),
            blank(),
            at("B", 0.9),
            at("B", 0.9),
            blank(),
            at("C", 0.9),
        ]
        .concat();
        let text = tok("ABC");
        assert_eq!(within(&rows, &text, &(0..7)), text);
        assert_eq!(within(&rows, &text, &(2..6)), tok("B"));
        assert_eq!(within(&rows, &text, &(4..7)), tok("C"));
        assert!(within(&rows, &text, &(5..6)).is_empty());
    }

    /// The sound of six transmissions, and a network that hears a sign of each one wrong.
    fn six() -> (Vec<f32>, Vec<(f64, u8, f64)>) {
        let (mut sound, mut chars) = (Vec::new(), Vec::new());
        for i in 0..6 {
            let from = sound.len() as f64 / 8000.0;
            let (sent, read) = [("CQ K1ABC", "CQ K1AEC"), ("DL2XYZ K", "DL2XYE K")][i % 2];
            chars.extend(written(sent, read, from, 0.9));
            sound.extend([audio(sent, 0.05), audio("", 0.05)].concat());
        }
        (sound, chars)
    }

    /// [`with_reader`], with its readings ordered at a desk that is open.
    fn with_desk() -> (ContextBuf, Arc<Desk>) {
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]).with_desk(Arc::clone(&desk));
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        let buf = buf.second(Arc::new(r), HeardCalls::default(), 1.0);
        assert!(buf.jobs.is_inline());
        (buf, desk)
    }

    #[test]
    fn the_revisions_are_the_same_wherever_and_whenever_the_readings_are_made() {
        let (sound, chars) = six();
        let there = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        for (rolling, parts) in [(false, false), (true, false), (false, true), (true, true)] {
            let how = |buf: ContextBuf| buf.rolling(rolling).in_parts(parts);
            let is_cut = rolling || parts;
            // whole transmissions come out as their searches end, so their revisions are compared in the order of their beginnings; segments
            // and parts keep the order of the sound, and that order is part of the test
            let in_order = |mut got: (Vec<Revision>, Vec<Transmission>)| {
                if !is_cut {
                    got.0.sort_by(|a, b| a.t_start.total_cmp(&b.t_start));
                }
                got
            };
            let want = in_order(channel(how(with_reader()), &sound, &chars, None));
            assert!(want.0.len() >= 6 && want.0.iter().all(|r| r.second));
            assert_eq!(want.1.len(), 6);
            // an answer comes when so many blocks of 32 ms have passed; at 250 one is still open at the end, and it is made there. That long only
            // whole transmissions wait: the text of a segment or a part would come too late (`a_reading_that_comes_too_late_is_left_out_...`)
            for late in [1, 40, 250]
                .into_iter()
                .filter(|late| !is_cut || *late < 250)
            {
                let (buf, desk) = with_desk();
                let mut made = 0;
                let got = channel_with(how(buf), &sound, &chars, None, |k| {
                    if k % late == 0 {
                        if let Some(order) = desk.take() {
                            desk.answer(there.answer(&order));
                            made += 1;
                        }
                    }
                });
                assert!(made >= 3, "{made}");
                let got = in_order(got);
                assert_eq!(format!("{got:?}"), format!("{want:?}"), "{rolling} {late}");
            }
            // nobody answers, and the desk is closed in the middle: no text is lost, and all that is not late then is read
            let (buf, desk) = with_desk();
            let mut taken = Vec::new();
            let got = channel_with(how(buf), &sound, &chars, None, |k| {
                taken.extend(desk.take());
                if k == sound.len() / 256 / 2 {
                    desk.set_open(false);
                }
            });
            assert!(!taken.is_empty());
            let got = in_order(got);
            if !is_cut {
                assert_eq!(format!("{got:?}"), format!("{want:?}"), "{rolling}");
                continue;
            }
            let closed_s = sound.len() as f64 / 8000.0 / 2.0;
            let late = |r: &&Revision| r.t_end < closed_s;
            let left = left_out(&got, &want);
            let most = want.0.iter().filter(late).count();
            assert!(left > 0 && left <= most, "{left} of {most}");
        }
    }

    /// How many revisions of `want` are missing in `got` because their readings were left out. All others are the same ones, and the text of every
    /// transmission has either the second reading of a stretch or the first one, once.
    fn left_out(
        got: &(Vec<Revision>, Vec<Transmission>),
        want: &(Vec<Revision>, Vec<Transmission>),
    ) -> usize {
        let at = |r: &Revision| (r.t_start * 1000.0).round() as i64;
        let seconds: Vec<&Revision> = got.0.iter().filter(|r| r.second).collect();
        for r in &seconds {
            assert!(want.0.iter().any(|w| at(w) == at(r)), "{r:?}");
        }
        assert_eq!(got.1.len(), want.1.len());
        for (g, w) in got.1.iter().zip(&want.1) {
            let of = |r: &&Revision| r.t_start >= w.t_start - 1e-9 && r.t_end <= w.t_end + 1e-9;
            let texts = want.0.iter().filter(of).map(|r| {
                let own = seconds.iter().find(|s| at(s) == at(r));
                own.map_or(r.raw.as_str(), |s| s.ctx.as_str())
            });
            assert_eq!(g.text, texts.collect::<String>());
        }
        want.0.len() - seconds.len()
    }

    #[test]
    fn a_reading_that_comes_too_late_is_left_out_and_nothing_waits_for_it() {
        let (sound, chars) = long();
        let there = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        for (rolling, parts) in [(true, false), (false, true), (true, true)] {
            let how = |buf: ContextBuf| buf.rolling(rolling).in_parts(parts);
            let want = channel(how(with_reader()), &sound, &chars, None);
            // the desk stays open and nobody answers: only the newest stretches are read, at the end of the stream and there
            let (buf, desk) = with_desk();
            let got = channel_with(how(buf), &sound, &chars, None, |_| {
                desk.take();
            });
            let end_s = sound.len() as f64 / 8000.0;
            let late = |r: &&Revision| r.t_start + ROLLING_HORIZON_S < end_s;
            let left = left_out(&got, &want);
            let late = want.0.iter().filter(late).count();
            assert!(late >= 2 && (late..want.0.len()).contains(&left), "{left}");
            assert_eq!(desk.waiting(), 0);
            // the other worker needs so many blocks of 32 ms for a reading, one after another, also for one that nobody waits for any more
            // (a segment lasts longer than a part: six seconds more are too many)
            let some = if parts { 2 } else { 0 };
            for (blocks, least) in [(30, want.0.len()), (190, some)] {
                let (buf, desk) = with_desk();
                let mut out: Option<(usize, Vec<u8>)> = None;
                let got = channel_with(how(buf), &sound, &chars, None, |k| {
                    if out.as_ref().is_some_and(|x| k >= x.0) {
                        if let Some((_, order)) = out.take() {
                            desk.answer(there.answer(&order));
                        }
                    }
                    if out.is_none() {
                        out = desk.take().map(|order| (k + blocks, order));
                    }
                });
                let left = left_out(&got, &want);
                assert!(want.0.len() - left >= least, "{blocks} {left}");
                assert!(blocks < 100 || !parts || left > 0, "{blocks}");
            }
        }
    }

    #[test]
    fn an_answer_counts_once_and_only_for_the_channel_that_ordered_it() {
        let (sound, chars) = long();
        let there = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]);
        let want = channel(with_reader().in_parts(true), &sound, &chars, None);
        let (buf, desk) = with_desk();
        let mut old = Vec::new();
        // the first channel is closed while its reading is made ("Clear", another station, area or mode)
        let mut first = buf.in_parts(true);
        first.push_sound(&sound[..3840], 600.0);
        let mut blanks = 0;
        for j in 0..600 {
            let at = 3840 + 128 * j as usize;
            first.push_sound(&sound[at..at + 128], 600.0);
            let t = out_time(j);
            let now = chars.iter().find(|c| t >= c.0 && t < c.0 + 0.04);
            blanks = if now.is_some() { 0 } else { blanks + 1 };
            first.frame(j, &now.map_or_else(blank, |c| row(&[(c.1, c.2)])), blanks);
            old.extend(desk.take());
        }
        assert!(!old.is_empty() && desk.waiting() == 1);
        drop(first);
        assert!(desk.waiting() == 0 && desk.take().is_none());
        // the next one gets the answers of the first one, and each of its own twice
        let r = reader(SecondConfig::default(), &["K1ABC", "DL2XYZ"]).with_desk(Arc::clone(&desk));
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer));
        let buf = buf.second(Arc::new(r), HeardCalls::default(), 1.0);
        let got = channel_with(buf.in_parts(true), &sound, &chars, None, |_| {
            for order in &old {
                assert!(!desk.answer(there.answer(order)));
            }
            if let Some(order) = desk.take() {
                old.clear();
                let answer = there.answer(&order);
                assert!(desk.answer(answer.clone()) && !desk.answer(answer));
                old.push(order);
            }
        });
        assert_eq!(format!("{got:?}"), format!("{want:?}"));
    }

    #[test]
    fn orders_that_nobody_answers_do_not_pile_up() {
        let (sound, chars) = six();
        let (buf, desk) = with_desk();
        let mut most = 0;
        let got = channel_with(buf, &sound, &chars, None, |_| {
            most = most.max(desk.waiting())
        });
        // a transmission is searched when the one before it is done, so a channel never has more than one order
        assert_eq!(most, 1);
        assert_eq!(desk.waiting(), 0);
        // the oldest two end with the text of the network, the others are read at the end
        let second: Vec<bool> = got.0.iter().map(|r| r.second).collect();
        assert_eq!(second, [true; 4]);
        let texts: Vec<&str> = got.1.iter().map(|t| t.text.trim()).collect();
        let [a, b] = ["CQ K1ABC", "DL2XYZ K"];
        assert_eq!(texts, ["CQ K1AEC", "DL2XYE K", a, b, a, b]);
    }
}

/// T67.79: a word that the border of two stretches cuts.
#[cfg(test)]
mod carry_tests {
    use super::rolling_tests::{blank, collect, row};
    use super::tests::tok;
    use super::*;
    use crate::second::tests::{audio, keyed, reader};
    use crate::second::{Desk, SecondConfig, WordTree};
    use cw_core::decoder::DecodedChar;

    const TEXT: &str = "TU 73 DE SP9XYZ PSE K";

    /// A reader of conversations with this limit for a word that waits (0 = never).
    fn talking(carry_s: f64) -> SecondReader {
        with(SecondConfig {
            carry_s,
            ..SecondConfig::talk()
        })
    }

    fn with(cfg: SecondConfig) -> SecondReader {
        let table = Arc::new(cw_lang::CharTable::every_letter());
        let words = Arc::new(WordTree::new(["DEAR", "THE"], &table, 0.5));
        reader(cfg, &["SP9XYZ"]).with_talk(table, words)
    }

    /// The sound of `text` and the network's letters, each with its row.
    fn sent(text: &str, p: f64) -> (Vec<f32>, Vec<(u64, u8, f64)>) {
        let (_, marks) = keyed(text, 25);
        let mut ends = marks.iter().map(|m| m.1 as f64 / 500.0);
        let mut out: Vec<(u64, u8, f64)> = Vec::new();
        for t in tok(text) {
            let at = match t {
                SPACE => out[out.len() - 1].0 + 6,
                _ => {
                    let n = cw_core::morse::pattern(t).unwrap().len();
                    let end_s = ends.by_ref().take(n).last().unwrap();
                    ((end_s + 0.15) * OUT_FPS) as u64
                }
            };
            out.push((at, t, p));
        }
        ([audio(text, 0.05), audio("", 0.05)].concat(), out)
    }

    /// What a channel has given: its revisions, its transmissions, the settled time after each block with the number of revisions before it,
    /// and the first row of every stretch.
    #[derive(Debug, Default)]
    struct Run {
        revs: Vec<Revision>,
        txs: Vec<Transmission>,
        settled: Vec<(f64, usize)>,
        starts: Vec<u64>,
    }

    /// What is done to the buffer before the row of a letter is given to it.
    #[derive(Clone, Copy, Default)]
    struct Cuts<'a> {
        /// The letters (their numbers) before which the stretch is cut in the middle of the run of blanks.
        before: &'a [usize],
        /// The cut tells no token after it.
        unknown: bool,
        /// The sound is cut right after the first one: the next stretch is not read.
        sound: bool,
        /// The key head hears the key at every row.
        heard: bool,
    }

    /// Runs a buffer with this sound and network; `after` is called after every block of the sound.
    fn run(
        mut buf: ContextBuf,
        (sound, chars): &(Vec<f32>, Vec<(u64, u8, f64)>),
        cuts: Cuts,
        mut after: impl FnMut(usize),
    ) -> Run {
        let (mut out, mut blanks, mut j) = (Run::default(), 0, 0u64);
        for (k, chunk) in sound.chunks(256).enumerate() {
            buf.push_sound(chunk, 600.0);
            while 128 * j as usize + 3920 <= k * 256 + chunk.len() {
                let now = chars.iter().position(|c| c.0 == j);
                if now.is_some_and(|i| cuts.before.contains(&i)) {
                    let n = buf.rows.len() / VOCAB;
                    let cut = n - buf.tail_blank + buf.tail_blank.div_ceil(2);
                    let next = (!cuts.unknown).then(|| (j, chars[now.unwrap()].1));
                    buf.cut_segment(cut, next, true);
                    if cuts.sound && now == cuts.before.first().copied() {
                        buf.sound_cut();
                    }
                }
                blanks = if now.is_some() { 0 } else { blanks + 1 };
                let r = now.map_or_else(blank, |i| row(&[(chars[i].1, chars[i].2)]));
                if cuts.heard {
                    buf.heard_key(0);
                }
                buf.frame(j, &r, blanks);
                if !out.starts.contains(&buf.start) && !buf.rows.is_empty() {
                    out.starts.push(buf.start);
                }
                j += 1;
            }
            buf.take(&mut out.revs);
            if let Some(t) = buf.take_judged() {
                out.settled.push((t, out.revs.len()));
            }
            after(k);
        }
        buf.finish();
        let (revs, txs) = collect(&mut buf);
        out.revs.extend(revs);
        out.txs = txs;
        out
    }

    fn buffer(r: SecondReader) -> ContextBuf {
        let buf = ContextBuf::new(Arc::new(cw_lang::NullScorer)).rolling(true);
        buf.second(Arc::new(r), HeardCalls::default(), 1.0)
            .in_parts(true)
            .inline(true)
    }

    /// The number of the letter `c` of [`TEXT`], the `n`th from 0.
    fn at(c: &str, n: usize) -> usize {
        let t = tok(c)[0];
        let all = tok(TEXT);
        (0..all.len()).filter(|i| all[*i] == t).nth(n).unwrap()
    }

    /// Every raw letter is in one revision and in their order (a stretch of a space alone has none), the revisions do not overlap, each finds its raw text
    /// among the characters of the channel, and the text of the transmission is that of the revisions.
    fn check(out: &Run, chars: &[(u64, u8, f64)]) {
        let letters = |t: &[u8]| {
            t.iter()
                .copied()
                .filter(|t| *t != SPACE)
                .collect::<Vec<_>>()
        };
        let raw: Vec<u8> = out.revs.iter().flat_map(|r| r.raw_tokens.clone()).collect();
        assert_eq!(letters(&raw), letters(&tok(TEXT)), "{:?}", out.revs);
        for w in out.revs.windows(2) {
            assert!(w[1].t_start > w[0].t_end, "{:?}", out.revs);
        }
        let channel: Vec<DecodedChar> = chars
            .iter()
            .map(|c| DecodedChar::new(c.1, out_time(c.0), 1.0))
            .collect();
        for r in &out.revs {
            assert!(r.t_start <= r.t_end, "{r:?}");
            let place = cw_lang::revised::place;
            let got = place(&channel, r.t_start, r.t_end, &r.raw_tokens, &r.ctx_tokens);
            assert!(got.is_some(), "{r:?}");
        }
        let text: String = out.revs.iter().map(|r| r.ctx.as_str()).collect();
        assert_eq!(out.txs.len(), 1);
        assert_eq!(out.txs[0].text.replace(' ', ""), text.replace(' ', ""));
        assert_eq!(out.txs[0].text.replace(' ', ""), TEXT.replace(' ', ""));
    }

    #[test]
    fn a_callsign_that_a_border_cuts_comes_whole_with_the_next_stretch() {
        let s = sent(TEXT, 0.9);
        {
            let cut = [at("X", 0)];
            let cuts = Cuts {
                before: &cut,
                ..Cuts::default()
            };
            let out = run(buffer(talking(5.0)), &s, cuts, |_| ());
            check(&out, &s.1);
            assert!(out.revs.len() >= 2, "{:?}", out.revs);
            assert_eq!(out.revs[0].ctx, "TU 73 DE ");
            assert!(out.revs[1].ctx.starts_with("SP9XYZ"), "{:?}", out.revs);
            let words = out.revs.iter().filter(|r| r.ctx.contains("SP")).count();
            assert_eq!(words, 1, "{:?}", out.revs);
            // the settled time does not pass the first letter of the word while it waits
            let first_s = out_time(s.1[at("S", 0)].0);
            assert!((out.revs[1].t_start - first_s).abs() < 1e-9);
            let waiting = out.settled.iter().filter(|x| x.1 < 2);
            assert!(waiting.clone().count() > 0, "{:?}", out.settled);
            assert!(waiting.clone().all(|x| x.0 < first_s), "{:?}", out.settled);
        }
    }

    #[test]
    fn a_word_that_is_a_whole_stretch_or_lies_over_three_comes_once_at_its_end() {
        let s = sent(TEXT, 0.9);
        let cut = [at("9", 0), at("Y", 0)];
        let cuts = Cuts {
            before: &cut,
            ..Cuts::default()
        };
        let out = run(buffer(talking(5.0)), &s, cuts, |_| ());
        check(&out, &s.1);
        // the second stretch has nothing left of its own: no revision, and the third brings the word
        let pieces = out
            .revs
            .iter()
            .filter(|r| r.ctx.contains('9') || r.ctx.contains('Y'));
        assert_eq!(pieces.count(), 1, "{:?}", out.revs);
        assert_eq!(out.revs[0].ctx, "TU 73 DE ");
        assert!(out.revs[1].ctx.starts_with("SP9XYZ"), "{:?}", out.revs);
    }

    #[test]
    fn a_word_whose_next_stretch_is_not_read_comes_once_as_it_was_read() {
        let s = sent(TEXT, 0.9);
        let cut = [at("X", 0)];
        let cuts = Cuts {
            before: &cut,
            sound: true,
            ..Cuts::default()
        };
        let out = run(buffer(talking(5.0)), &s, cuts, |_| ());
        check(&out, &s.1);
        let pieces = out
            .revs
            .iter()
            .filter(|r| r.ctx.contains('9') || r.ctx.contains('Y'));
        assert_eq!(pieces.count(), 1, "{:?}", out.revs);
        // "SP9" as the first reading had it, and the rest as the network has it
        assert_eq!(out.revs[0].ctx, "TU 73 DE ");
        assert!(out.revs[1].ctx.starts_with("SP9XYZ"), "{:?}", out.revs);
        assert!((out.revs[1].t_start - out_time(s.1[at("S", 0)].0)).abs() < 1e-9);
    }

    #[test]
    fn a_word_that_is_too_old_or_whose_end_or_beginning_nobody_knows_is_left_as_today() {
        let s = sent(TEXT, 0.9);
        let (one, two) = ([at("X", 0)], [at("9", 0), at("Y", 0)]);
        let of = |carry_s, cuts: Cuts| run(buffer(talking(carry_s)), &s, cuts, |_| ());
        // it began more than the limit before the end
        let cuts = Cuts {
            before: &one,
            ..Cuts::default()
        };
        // nothing tells what follows the cut: also the next stretch does not know where its first word began
        let unknown = Cuts {
            before: &two,
            unknown: true,
            ..Cuts::default()
        };
        for (limit_s, cuts) in [(0.5, cuts), (5.0, unknown)] {
            let (got, want) = (of(limit_s, cuts), of(0.0, cuts));
            assert_eq!(format!("{:?}", got.revs), format!("{:?}", want.revs));
            assert_eq!(format!("{:?}", got.txs), format!("{:?}", want.txs));
        }
        assert_ne!(
            format!("{:?}", of(5.0, cuts).revs),
            format!("{:?}", of(0.0, cuts).revs)
        );
    }

    #[test]
    fn outside_a_conversation_and_with_later_sound_no_word_waits() {
        let s = sent(TEXT, 0.9);
        let cut = [at("X", 0)];
        let cuts = Cuts {
            before: &cut,
            ..Cuts::default()
        };
        assert_eq!(SecondConfig::default().carry_s.to_bits(), 0.0f64.to_bits());
        // many channels, no knowledge of conversations, and "wait longer"
        let many = |on| buffer(talking(on)).one_of_many(true);
        let contest = |on| {
            let cfg = SecondConfig {
                carry_s: on,
                ..SecondConfig::default()
            };
            buffer(reader(cfg, &["SP9XYZ"]))
        };
        let later = |on| {
            let cfg = SecondConfig {
                carry_s: on,
                later_sound: true,
                ..SecondConfig::talk()
            };
            let table = Arc::new(cw_lang::CharTable::every_letter());
            let words = Arc::new(WordTree::new(["THE"], &table, 0.5));
            buffer(reader(cfg, &["SP9XYZ"]).with_talk(table, words))
        };
        for build in [&many as &dyn Fn(f64) -> ContextBuf, &contest, &later] {
            let [got, want] = [5.0, 0.0].map(|on| run(build(on), &s, cuts, |_| ()));
            assert_eq!(format!("{got:?}"), format!("{want:?}"));
        }
    }

    #[test]
    fn the_word_that_waits_is_the_same_wherever_and_whenever_the_readings_are_made() {
        let s = sent(TEXT, 0.9);
        let cut = [at("X", 0)];
        let cuts = Cuts {
            before: &cut,
            ..Cuts::default()
        };
        {
            let want = run(buffer(talking(5.0)), &s, cuts, |_| ());
            assert_eq!(want.revs[0].ctx, "TU 73 DE ", "the word waits");
            let there = talking(5.0);
            let same = |got: Run| {
                assert_eq!(format!("{:?}", got.revs), format!("{:?}", want.revs));
                assert_eq!(format!("{:?}", got.txs), format!("{:?}", want.txs));
            };
            same(run(buffer(talking(5.0)).inline(false), &s, cuts, |_| ()));
            // (20 blocks are 0.64 s: still no slow machine)
            for late in [1, 20] {
                let desk = Arc::new(Desk::default());
                desk.set_open(true);
                let buf = buffer(talking(5.0).with_desk(Arc::clone(&desk)));
                let mut made = 0;
                same(run(buf, &s, cuts, |k| {
                    if k % late == 0 {
                        if let Some(order) = desk.take() {
                            desk.answer(there.answer(&order));
                            made += 1;
                        }
                    }
                }));
                assert!(made >= 1, "{made}");
            }
        }
        // after an answer that took longer than a second no word waits: the next stretch would come too late
        let desk = Arc::new(Desk::default());
        desk.set_open(true);
        let there = talking(5.0);
        let buf = buffer(talking(5.0).with_desk(Arc::clone(&desk)));
        let slow = run(buf, &s, cuts, |k| {
            if k % 40 == 0 {
                if let Some(order) = desk.take() {
                    desk.answer(there.answer(&order));
                }
            }
        });
        assert!(slow.revs[0].ctx.contains("SP9"), "{:?}", slow.revs);
    }

    /// A network that is sure of a letter in every 25 rows and writes a space after every `spaced`th one, cut where `cuts` says (row, early): the first row
    /// of every stretch and what the segment counts of a word it has taken over, after each cut.
    fn counted(carry_s: f64, spaced: u64, cuts: &[(u64, bool)]) -> (Vec<u64>, Vec<usize>) {
        let mut buf = buffer(talking(carry_s));
        let (mut starts, mut taken, mut blanks) = (vec![0], Vec::new(), 0);
        for j in 0..1900u64 {
            let space = spaced > 0 && j % (25 * spaced) == 25 * spaced - 12;
            if let Some(&(_, early)) = cuts.iter().find(|c| c.0 == j) {
                let n = buf.rows.len() / VOCAB;
                let at = n - buf.tail_blank + buf.tail_blank.div_ceil(2);
                buf.cut_segment(at, Some((j, tok("E")[0])), early);
            }
            let r = match j % 25 {
                0 => row(&[(tok("E")[0], 0.99)]),
                _ if space => row(&[(SPACE, 0.99)]),
                _ => blank(),
            };
            blanks = if j % 25 == 0 || space { 0 } else { blanks + 1 };
            buf.frame(j, &r, blanks);
            if starts[starts.len() - 1] != buf.start {
                starts.push(buf.start);
                taken.push(buf.taken_frames);
            }
        }
        buf.finish();
        taken.push(buf.taken_frames);
        (starts, taken)
    }

    #[test]
    fn a_segment_that_takes_over_a_word_counts_from_the_start_of_that_word() {
        // no space at all, a segment that is cut inside the word which runs from the first row
        let (starts, taken) = counted(5.0, 0, &[(550, false)]);
        assert_eq!(taken[0], 312, "{taken:?}");
        // the next segment ends so much sooner: its oldest letter is not older than that of a stretch of today at its longest
        let rows = starts[2] - starts[1];
        assert!(rows + 312 <= ROLL_FORCE_FRAMES as u64, "{starts:?}");
        assert_eq!(
            taken.last(),
            Some(&0),
            "the transmission is over: {taken:?}"
        );
        // without the rule the next segment is long
        let (today, _) = counted(0.0, 0, &[(550, false)]);
        assert!(today[2] - today[1] > 500, "{today:?}");
        // a cut beside a space leaves nothing to count
        let (_, taken) = counted(5.0, 1, &[(150, false)]);
        assert_eq!(taken[0], 0, "{taken:?}");
        // a short word counts from its first letter, and a part leaves the count as it is
        let (_, taken) = counted(5.0, 0, &[(150, false), (300, true)]);
        assert_eq!(taken[..2], [138, 138], "{taken:?}");
    }

    #[test]
    fn after_a_part_a_word_waits_also_past_a_space_that_nobody_hears() {
        let mut s = sent(TEXT, 0.9);
        let x = at("X", 0);
        s.1.insert(x, ((s.1[x - 1].0 + s.1[x].0) / 2, SPACE, 0.9));
        let cut = [x + 1];
        let cuts = Cuts {
            before: &cut,
            ..Cuts::default()
        };
        let out = run(buffer(talking(5.0)), &s, cuts, |_| ());
        assert_eq!(out.revs[0].ctx, "TU 73 DE ", "{:?}", out.revs);
        assert!(out.revs[1].ctx.starts_with("SP9XYZ"), "{:?}", out.revs);
    }

    #[test]
    fn a_revision_with_its_own_span_keeps_the_text_of_the_network_as_an_alternative() {
        /// A context that takes the "S" after "XY" away.
        struct NoS;
        impl Scorer for NoS {
            fn extend(&self, prefix: &[u8], next: u8) -> f32 {
                match next == tok("S")[0] && prefix.ends_with(&tok("XY")) {
                    true => -20.0,
                    false => 0.0,
                }
            }
            fn finish(&self, _: &[u8]) -> f32 {
                0.0
            }
        }
        let mut s = sent(TEXT, 0.9);
        let z = at("Z", 0);
        s.1[z] = (s.1[z].0, tok("S")[0], 0.55);
        let cut = [at("X", 0)];
        let cuts = Cuts {
            before: &cut,
            ..Cuts::default()
        };
        let buf = ContextBuf::new(Arc::new(NoS)).rolling(true);
        let buf = buf.second(Arc::new(talking(5.0)), HeardCalls::default(), 1.0);
        let out = run(buf.in_parts(true).inline(true), &s, cuts, |_| ());
        let word = out.revs.iter().find(|r| r.ctx.contains("SP9XYZ"));
        let word = word.unwrap_or_else(|| panic!("{:?}", out.revs));
        let first = word.alternatives.first().map(String::as_str);
        // the raw characters, and the text of the network with its context, which has lost the letter
        assert!(word.raw.starts_with("SP9XYS"), "{word:?}");
        assert!(first.is_some_and(|a| a.starts_with("SP9XY ")), "{word:?}");
    }
    /// A buffer is given a letter at the row 0, and at the row `again`; the key is heard up to the row `heard` (`None`: the buffer is never told).
    /// The row at which the transmission ends.
    fn end_row(mut buf: ContextBuf, heard: Option<u64>, again: Option<u64>) -> u64 {
        let (mut blanks, mut quiet) = (0, 0);
        for j in 0..600 {
            let is_letter = j == 0 || Some(j) == again;
            blanks = if is_letter { 0 } else { blanks + 1 };
            if let Some(upto) = heard {
                quiet = if j <= upto { 0 } else { quiet + 1 };
                buf.heard_key(quiet);
            }
            let r = match is_letter {
                true => row(&[(tok("E")[0], 0.99)]),
                false => blank(),
            };
            buf.frame(j, &r, blanks);
            if !buf.is_open() {
                return j;
            }
        }
        panic!("still open");
    }

    #[test]
    fn in_a_talk_read_in_parts_a_transmission_goes_on_while_the_key_is_heard() {
        let (usual, most) = (END_BLANK_FRAMES, KEYED_BLANK_FRAMES);
        let of = |heard, again| end_row(buffer(talking(5.0)), heard, again);
        // never told, or silent long enough before the usual end: as without the rule
        assert_eq!((of(None, None), of(Some(10), None)), (usual, usual));
        // it ends at the row at which the key has been silent for so long, and at the latest after the most
        let quiet = WORD_OVER_QUIET_FRAMES;
        assert_eq!(of(Some(40), None), 40 + quiet);
        assert_eq!(of(Some(100), None), 100 + quiet);
        assert_eq!(of(Some(600), None), most);
        // a letter that comes later belongs to the same transmission
        assert_eq!(of(Some(600), Some(150)), 150 + most);
        // the word that waits has its own setting
        assert_eq!(end_row(buffer(talking(0.0)), Some(600), None), most);
        // not without the setting, with many stations, without parts or with later sound
        let off = with(SecondConfig {
            keyed: false,
            ..SecondConfig::talk()
        });
        let later = with(SecondConfig {
            later_sound: true,
            ..SecondConfig::talk()
        });
        for buf in [
            buffer(off),
            buffer(talking(5.0)).one_of_many(true),
            buffer(talking(5.0)).in_parts(false),
            buffer(later),
        ] {
            assert_eq!(end_row(buf, Some(600), None), usual);
        }
    }

    #[test]
    fn a_conversation_with_a_hole_in_which_the_key_is_heard_is_one_transmission() {
        // two halves of the text; the network writes nothing for more than the usual time between them
        let (first, mut chars) = sent("TU 73 DE SP9", 0.9);
        let (second, later) = sent("XYZ PSE K", 0.9);
        // the second half comes 130 rows after the first
        let gap = 130;
        assert!((END_BLANK_FRAMES + 1..KEYED_BLANK_FRAMES).contains(&gap));
        let shift = chars[chars.len() - 1].0 + gap - later[0].0;
        chars.extend(later.iter().map(|c| (c.0 + shift, c.1, c.2)));
        let mut sound = first;
        sound.resize(shift as usize * 128, 0.0);
        sound.extend(second);
        let s = (sound, chars);
        let cuts = Cuts {
            heard: true,
            ..Cuts::default()
        };
        let [here, there] =
            [true, false].map(|on| run(buffer(talking(5.0)).inline(on), &s, cuts, |_| ()));
        check(&here, &s.1);
        assert_eq!(format!("{:?}", here.revs), format!("{:?}", there.revs));
        assert_eq!(format!("{:?}", here.txs), format!("{:?}", there.txs));
        // without the key the hole ends a transmission
        let silent = run(buffer(talking(5.0)), &s, Cuts::default(), |_| ());
        assert_eq!(silent.txs.len(), 2, "{:?}", silent.txs);
    }
}
