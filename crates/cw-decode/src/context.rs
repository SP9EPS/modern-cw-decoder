//! Revision of a finished transmission with a language scorer (T8.5).
//!
//! The decoder keeps the log-probabilities of the output frames of the current transmission.
//! When the transmission ends (1.5 s of blanks, or the 60 s limit) a CTC beam search with the
//! scorer runs over them. The result never replaces the raw text silently: it is reported as a
//! [`Revision`] that carries both, and it is dropped when it is acoustically much worse than raw.

use cw_core::consts::VOCAB;
use cw_core::decoder::{ChannelMemory, Revision, Transmission};
use cw_core::score::callsign_shaped;
use cw_core::timing::out_time;
use cw_core::token::{decode, BLANK, SPACE};
use cw_lang::{beam_search, ctc_log_prob, CallBook, MemoryScorer, Scorer};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Output frames per second (stride 4 of the 250 feature frames per second).
const OUT_FPS: f64 = 62.5;
/// A transmission ends after this many frames without a non-blank token (1.5 s).
pub const END_BLANK_FRAMES: u64 = 94;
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
/// Revisions being computed at once; more than this and the decoder waits for the oldest.
const MAX_PENDING: usize = 4;
/// A revision is dropped when its acoustic log-probability is this much below the raw one.
pub const MAX_AM_LOSS: f32 = 3.0;
/// Transmissions whose rows are kept for the caller (oldest dropped beyond this).
pub const MAX_KEPT_ROWS: usize = 8;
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
    pending: Vec<(Option<Tag>, JoinHandle<Outcome>)>,
    /// Run each search on the calling thread (targets without threads, e.g. wasm).
    inline: bool,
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
    /// Trailing rows of `rows` that are blank (argmax) according to the `blank_run` of the caller.
    tail_blank: usize,
    /// Number of the current transmission (group of segments).
    group: u64,
    /// The scorer of the current transmission, fixed when its first segment is searched, so that
    /// the memory it holds does not depend on the threads (see `submit_segment`).
    group_scorer: Option<Arc<dyn Scorer>>,
    /// Transmissions whose segments are not all collected yet.
    groups: Vec<Group>,
    /// Number given to the next segment handed to a search, counted over the whole stream (T48.3).
    next_seq: u64,
    /// Number of the segment whose result is released next: the results leave in segment order.
    out_seq: u64,
    /// Results of segments that came back before an earlier segment did, by segment number: the
    /// revision if any, and the channel time at which the segment ends.
    finished: BTreeMap<u64, (Option<Revision>, f64)>,
    /// End (channel time) of the last segment released: everything before it is searched and handed out.
    settled_s: Option<f64>,
    /// The part of `settled_s` that [`ContextBuf::take`] has handed out with its revisions.
    handed_s: Option<f64>,
    /// The value of `handed_s` that [`ContextBuf::take_settled`] has reported.
    reported_s: Option<f64>,
}

/// Number of a transmission, of one of its segments, and what the ordered release of the results
/// needs to know about the segment.
#[derive(Clone, Copy)]
struct Tag {
    group: u64,
    seg: usize,
    /// Segment number over the whole stream.
    seq: u64,
    /// Channel time at which the segment ends (`out_time` of its last frame).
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

/// What the search of one transmission gives: its final text, and the revision if any.
type Outcome = (Transmission, Option<Revision>);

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
            pending: Vec::new(),
            inline: cfg!(target_family = "wasm"),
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
            tail_blank: 0,
            group: 0,
            group_scorer: None,
            groups: Vec::new(),
            next_seq: 0,
            out_seq: 0,
            finished: BTreeMap::new(),
            settled_s: None,
            handed_s: None,
            reported_s: None,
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
    /// elsewhere. The revisions and their order are the same either way.
    pub fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }

    /// Feeds one output frame. `blank_run` is the number of blank frames up to and including this
    /// one (0 when the frame's best token is not blank).
    pub fn frame(&mut self, index: u64, logits: &[f32], blank_run: u64) {
        if self.rolling {
            self.frame_rolling(index, logits, blank_run);
            return;
        }
        if self.rows.is_empty() {
            if blank_run > 0 {
                return; // silence before the first character
            }
            self.start = index;
        }
        push_log_softmax(logits, &mut self.rows);
        self.last = index;
        let frames = self.rows.len() / VOCAB;
        // a long transmission is cut at a blank (so no character is split), or at the hard limit
        let cut = frames >= HARD_MAX_FRAMES || (frames >= MAX_FRAMES && blank_run > 0);
        if blank_run >= END_BLANK_FRAMES || cut {
            self.end_transmission();
        }
    }

    /// Ends the current transmission: its revision is computed on another thread.
    fn end_transmission(&mut self) {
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
        if self.inline {
            let outcome = search(&rows, scorer.as_ref(), start, last, beam, n_best);
            self.keep(None, outcome);
            return;
        }
        // a bounded number of searches at once: wait for the oldest before starting another
        while self.pending.len() >= MAX_PENDING {
            self.join_oldest();
        }
        self.pending.push((
            None,
            std::thread::spawn(move || search(&rows, scorer.as_ref(), start, last, beam, n_best)),
        ));
    }

    fn join_oldest(&mut self) {
        let (tag, h) = self.pending.remove(0);
        // a panicked search simply yields no revision
        match h.join() {
            Ok(o) => self.keep(tag, o),
            Err(_) => self.lose(tag),
        }
    }

    /// Ends the current transmission and waits for every running search (end of stream).
    pub fn finish(&mut self) {
        if self.rolling {
            self.end_rolling();
        } else {
            self.end_transmission();
        }
        self.wait();
    }

    /// Waits for the searches that are still running.
    pub fn wait(&mut self) {
        while !self.pending.is_empty() {
            self.join_oldest();
        }
    }

    /// Hands out the revisions that are ready (searches still running are collected later).
    pub fn take(&mut self, out: &mut Vec<Revision>) {
        // finished searches are joined without waiting; order by the transmission they belong to
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].1.is_finished() {
                let (tag, h) = self.pending.remove(i);
                match h.join() {
                    Ok(o) => self.keep(tag, o),
                    Err(_) => self.lose(tag),
                }
            } else {
                i += 1;
            }
        }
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
        if self.handed_s == self.reported_s {
            return None;
        }
        self.reported_s = self.handed_s;
        self.handed_s
    }

    /// Puts the result of a segment in its place in the order and releases the results that are
    /// next: their revisions become ready for [`ContextBuf::take`], and `settled_s` moves to the
    /// end of the last of them.
    fn release(&mut self, tag: Tag, rev: Option<Revision>) {
        self.finished.insert(tag.seq, (rev, tag.t_end));
        while let Some((rev, t_end)) = self.finished.remove(&self.out_seq) {
            self.out_seq += 1;
            self.revisions.extend(rev);
            self.settled_s = Some(self.settled_s.map_or(t_end, |s| s.max(t_end)));
        }
    }

    fn keep(&mut self, tag: Option<Tag>, (t, rev): Outcome) {
        let Some(tag) = tag else {
            if self.memory_on {
                self.remember(&t);
            }
            self.transmissions.push(t);
            if let Some(r) = rev {
                self.revisions.push(r);
            }
            return;
        };
        // a segment: its revision is out when the earlier segments are, the transmission when all
        // segments are in
        self.release(tag, rev);
        self.group_mut(tag.group).parts.push((tag.seg, t));
        self.try_compose(tag.group);
    }

    /// A search that panicked: no outcome for its segment (none for a whole transmission).
    fn lose(&mut self, tag: Option<Tag>) {
        if let Some(tag) = tag {
            // no revision for the segment, but the later ones do not wait for it for ever
            self.release(tag, None);
            self.group_mut(tag.group).lost += 1;
            self.try_compose(tag.group);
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

    /// One output frame with [`ContextBuf::rolling`] on.
    fn frame_rolling(&mut self, index: u64, logits: &[f32], blank_run: u64) {
        let in_transmission = self.seg_no > 0 || !self.rows.is_empty();
        if !in_transmission && blank_run > 0 {
            return; // silence before the first character
        }
        // a run of blanks ends with this frame: decide, before the frame is stored, whether the
        // run is the word boundary at which the segment is cut
        if blank_run == 0 && self.tail_blank > 0 {
            if let Some(cut) = self.word_cut(logits) {
                self.cut_segment(cut);
            }
        }
        if self.rows.is_empty() {
            self.start = index;
        }
        push_log_softmax(logits, &mut self.rows);
        self.last = index;
        self.tail_blank = if blank_run > 0 {
            self.tail_blank + 1
        } else {
            0
        };
        let seg = self.rows.len() / VOCAB;
        let whole = self.done_frames + seg;
        // the limits of the whole transmission are the ones of the buffer without `rolling`
        if blank_run >= END_BLANK_FRAMES
            || whole >= HARD_MAX_FRAMES
            || (whole >= MAX_FRAMES && blank_run > 0)
        {
            self.end_rolling();
            return;
        }
        if seg >= ROLL_FORCE_FRAMES || (seg >= ROLL_HARD_FRAMES && blank_run > 0) {
            self.cut_segment(seg);
        }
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
        if cut < ROLL_TARGET_FRAMES {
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
    /// the next one.
    fn cut_segment(&mut self, cut: usize) {
        let rest = self.rows.split_off(cut * VOCAB);
        let rows = std::mem::replace(&mut self.rows, rest);
        // within a transmission every output frame is stored and the caller numbers them one by
        // one (the stream keeps its numbering across a reset), so row k is frame `start + k`
        let (start, last) = (self.start, self.start + cut as u64 - 1);
        self.start = last + 1;
        self.done_frames += cut;
        self.tail_blank = self.tail_blank.min(self.rows.len() / VOCAB);
        self.submit_segment(rows, start, last);
    }

    /// The end of a transmission with [`ContextBuf::rolling`] on: the segment that is open is the
    /// last one, and the group of segments is closed.
    fn end_rolling(&mut self) {
        if self.rows.is_empty() && self.seg_no == 0 {
            return;
        }
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            let (start, last) = (self.start, self.last);
            self.submit_segment(rows, start, last);
        }
        let (id, total) = (self.group, self.seg_no);
        self.group += 1;
        self.seg_no = 0;
        self.done_frames = 0;
        self.tail_blank = 0;
        self.group_scorer = None;
        self.group_mut(id).total = Some(total);
        self.try_compose(id);
    }

    /// Searches one segment (on a thread, or inline) as `end_transmission` searches a transmission.
    fn submit_segment(&mut self, rows: Vec<f32>, start: u64, last: u64) {
        let tag = Tag {
            group: self.group,
            seg: self.seg_no,
            seq: self.next_seq,
            t_end: out_time(last),
        };
        self.seg_no += 1;
        self.next_seq += 1;
        let scorer = match (&self.group_scorer, tag.seg) {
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
        if self.inline {
            let outcome = search(&rows, scorer.as_ref(), start, last, beam, n_best);
            self.keep(Some(tag), outcome);
            return;
        }
        while self.pending.len() >= MAX_PENDING {
            self.join_oldest();
        }
        self.pending.push((
            Some(tag),
            std::thread::spawn(move || search(&rows, scorer.as_ref(), start, last, beam, n_best)),
        ));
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

    /// Bytes reserved by the frame buffer.
    pub fn buffer_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<f32>()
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

/// The beam search of one finished transmission: its final text and the revision, if any.
fn search(
    rows: &[f32],
    scorer: &dyn Scorer,
    start: u64,
    last: u64,
    beam: usize,
    n_best: usize,
) -> Outcome {
    let rev = revise(rows, scorer, start, last, beam, n_best);
    let text = match &rev {
        Some(r) => r.ctx.clone(),
        None => decode(&greedy_tokens(rows)),
    };
    let t = Transmission {
        t_start: out_time(start),
        t_end: out_time(last),
        text,
    };
    (t, rev)
}

/// The revision of one transmission, or `None` when context agrees with the greedy text, or the
/// acoustic evidence does not allow the change.
fn revise(
    rows: &[f32],
    scorer: &dyn Scorer,
    start: u64,
    last: u64,
    beam: usize,
    n_best: usize,
) -> Option<Revision> {
    let raw_tokens = greedy_tokens(rows);
    let hyps = beam_search(rows, beam, n_best, scorer);
    let best = hyps.first()?;
    if best.tokens == raw_tokens {
        return None;
    }
    // Both readings are scored by the same exact forward algorithm: the beam's own `log_am`
    // is a pruned lower bound and would favour the greedy text on long transmissions. The
    // context must not push through a hypothesis the acoustic model finds much worse.
    let raw_am = ctc_log_prob(rows, &raw_tokens);
    let ctx_am = ctc_log_prob(rows, &best.tokens);
    if !(raw_am.is_finite() && ctx_am.is_finite()) || ctx_am < raw_am - MAX_AM_LOSS {
        return None;
    }
    let ctx = decode(&best.tokens);
    let mut alternatives: Vec<String> = Vec::new();
    for h in &hyps[1..] {
        let t = decode(&h.tokens);
        if t != ctx && !alternatives.contains(&t) {
            alternatives.push(t);
        }
    }
    Some(Revision {
        t_start: out_time(start),
        t_end: out_time(last),
        raw: decode(&raw_tokens),
        ctx,
        alternatives,
        raw_tokens,
        ctx_tokens: best.tokens.clone(),
    })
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

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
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
    fn feed_text_from(buf: &mut ContextBuf, text: &str, start: u64) -> u64 {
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
            let pending_after_feed = buf.pending.len();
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
        assert_eq!(buf.inline, cfg!(target_family = "wasm"));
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
                assert!(buf.pending.len() <= 1, "{}", buf.pending.len());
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
    fn row(p: &[(u8, f64)]) -> Vec<f32> {
        let mut r = vec![-30.0f32; VOCAB];
        let rest: f64 = 1.0 - p.iter().map(|x| x.1).sum::<f64>();
        r[0] = (rest.max(1e-6)).ln() as f32;
        for &(t, v) in p {
            r[usize::from(t)] = v.ln() as f32;
        }
        r
    }

    fn blank() -> Vec<f32> {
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

    fn collect(buf: &mut ContextBuf) -> (Vec<Revision>, Vec<Transmission>) {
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
        }
    }

    fn fake_tag(seq: u64, t_end: f64) -> Tag {
        Tag {
            group: 0,
            seg: seq as usize,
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

    #[test]
    fn the_results_of_segments_are_released_in_segment_order_across_calls_of_take() {
        let mut buf = rolling_buf();
        buf.group_mut(0).total = Some(3);
        // segment 1 comes back first: it waits for segment 0
        buf.keep(
            Some(fake_tag(1, 20.0)),
            (fake_tx(10.0, 20.0), Some(fake_rev(10.0, 20.0))),
        );
        let mut out = Vec::new();
        buf.take(&mut out);
        assert!(out.is_empty());
        assert_eq!(buf.take_settled(), None);
        // segment 2 has no revision, still waits
        buf.keep(Some(fake_tag(2, 30.0)), (fake_tx(20.0, 30.0), None));
        buf.take(&mut out);
        assert!(out.is_empty() && buf.take_settled().is_none());
        // segment 0 releases all three, in order
        buf.keep(
            Some(fake_tag(0, 10.0)),
            (fake_tx(0.0, 10.0), Some(fake_rev(0.0, 10.0))),
        );
        buf.take(&mut out);
        let starts: Vec<f64> = out.iter().map(|r| r.t_start).collect();
        assert_eq!(starts, vec![0.0, 10.0]);
        assert_eq!(buf.take_settled(), Some(30.0));
        assert_eq!(buf.take_settled(), None, "reported once");
    }

    #[test]
    fn a_lost_search_does_not_hold_the_later_segments_back() {
        let mut buf = rolling_buf();
        buf.keep(
            Some(fake_tag(1, 20.0)),
            (fake_tx(10.0, 20.0), Some(fake_rev(10.0, 20.0))),
        );
        buf.lose(Some(fake_tag(0, 10.0)));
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
