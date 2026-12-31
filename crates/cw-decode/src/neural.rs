//! The neural channel decoder (T5.3).

use crate::context::{ContextBuf, WordEnd, DEFAULT_BEAM, DEFAULT_N_BEST};
use crate::error::DecodeError;
use crate::greedy::GreedyCtc;
use crate::model::Model;
use crate::pace::Pace;
use crate::second::{HeardCalls, SecondReader};
use crate::stream::ModelStream;
use cw_core::decoder::{
    ChannelDecoder, ChannelMemory, DecodedChar, FeatFrame, JudgedTo, KeyRun, ProsignRule, Revision,
    Transmission,
};
use cw_core::timing::{frame_time, out_time};
use cw_core::token::SPACE;
use cw_lang::{CallBook, Scorer};
use std::sync::Arc;

/// Output frames of silence (3 s) after which the GRU state is cleared. Silence means no CTC
/// character **and** no key-down from the key-mask head (T14.10): the CTC label of a character comes
/// near its end, so counting blank outputs alone reached 188 inside a character that started
/// 2.5-3.1 s after the last one and the reset lost it.
pub const SILENCE_RESET_FRAMES: u64 = 188;

/// Output frames without key-down (3 s) between two characters after which the decoder puts a
/// space between them itself (T14.14): after a long break the model often gives none, and the
/// next word is glued to the last character before the break.
pub const WORD_GAP_QUIET_FRAMES: u64 = 188;

/// Puts a space before a character that follows a long break (T14.14).
///
/// The break is measured in output frames that are blank for CTC **and** have no key-down from
/// the key-mask head, summed over the blank stretch before the character. Blank frames alone
/// would not do: the CTC label comes at the end of a character, so at 8 WPM two labels of one
/// word are more than 3 s apart, with the key down for most of that time.
#[derive(Clone, Debug, Default)]
pub struct WordGap {
    /// Key-quiet frames in the blank stretch that is running now.
    quiet: u64,
    /// `quiet` of the stretch before the character run that is open now.
    run_quiet: u64,
    /// Token of the last character given out.
    last_token: Option<u8>,
}

impl WordGap {
    /// A new tracker: no character seen yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Call once per output frame, after the greedy decoder appended this frame's characters to
    /// `out` (those from `first_new` on). `blank_before`/`blank_after` are the greedy blank runs
    /// before and after the frame, `key_down` says whether the key head saw the key down.
    /// Inserts a space (time of the next character, confidence 1) before a character whose run
    /// started after `WORD_GAP_QUIET_FRAMES` quiet frames, unless a space is already there.
    pub fn frame(
        &mut self,
        blank_before: u64,
        blank_after: u64,
        key_down: bool,
        out: &mut Vec<DecodedChar>,
        first_new: usize,
    ) {
        self.emitted(out, first_new);
        if blank_after == 0 {
            if blank_before > 0 {
                self.run_quiet = self.quiet; // a run starts after a blank stretch
            } else if out.len() > first_new {
                self.run_quiet = 0; // a run directly after another one
            }
            self.quiet = 0;
        } else if !key_down {
            self.quiet += 1;
        }
    }

    /// The same for characters given out at the end of the stream (`flush`).
    pub fn emitted(&mut self, out: &mut Vec<DecodedChar>, first_new: usize) {
        let mut i = first_new;
        while i < out.len() {
            let token = out[i].token;
            let glued = self.last_token.is_some_and(|t| t != SPACE);
            if token != SPACE && glued && self.run_quiet >= WORD_GAP_QUIET_FRAMES {
                let space = DecodedChar::new(SPACE, out[i].time_s, 1.0);
                out.insert(i, space);
                i += 1;
            }
            self.last_token = Some(token);
            i += 1;
        }
    }
}

/// Output frames without key-down (1 s) after which a word is over (T67.16); the words of the screen end after the same silence
/// (`cw_lang::wordfeed::KEY_SILENCE_S`).
pub const WORD_OVER_QUIET_FRAMES: u64 = 63;

/// Output frames without a character (6 s) after which a word is over although the key head still hears something, a noise or another station. The
/// longest sign and the pause after it take 5.3 s at 5 WPM.
pub const WORD_OVER_FRAMES: u64 = 375;

/// Finds the ends of transmissions that end a word too (T67.16). A transmission ends when no character came for [`END_BLANK_FRAMES`], and a long sign
/// of a slow station takes more than that: `0` with the pause before it 1.55 s at 17 WPM. Whether the word is over is said by the key, or by the
/// character that comes next.
#[derive(Clone, Debug, Default)]
struct WordOvers {
    /// There was a pause after the last character.
    paused: bool,
    /// The time of an end of which it is not known yet whether the word ended too.
    open: Option<f64>,
    /// The times of the ends that end a word, not taken yet, the oldest first.
    over: Vec<f64>,
    /// The end of this run of blanks has been opened.
    told: bool,
}

impl WordOvers {
    /// Call once per output frame, whose time is `t`. `blank_run`: the blank frames of the greedy decoder up to this one, 0 = a character; `space`: this
    /// character is a space; `quiet`: the frames since the key was down; `ends`: the transmission does not go on at this frame
    /// ([`ContextBuf::ends_at`]).
    fn frame(&mut self, t: f64, blank_run: u64, space: bool, quiet: u64, ends: bool) {
        if blank_run == 0 {
            self.told = false;
            let over = space || self.paused;
            self.over.extend(self.open.take().filter(|_| over));
            self.paused = false;
            return;
        }
        self.paused |= quiet >= WORD_OVER_QUIET_FRAMES || blank_run >= WORD_OVER_FRAMES;
        if ends && !self.told {
            self.open = Some(t);
            self.told = true;
        }
        if self.paused {
            self.over.extend(self.open.take());
        }
    }

    /// Nothing comes any more.
    fn flush(&mut self) {
        self.over.extend(self.open.take());
    }

    /// The ends of words up to `upto_s`; `None` when one of them is not known yet.
    fn take(&mut self, upto_s: f64) -> Option<Vec<f64>> {
        if self.open.is_some_and(|t| t <= upto_s) {
            return None;
        }
        let n = self.over.partition_point(|&t| t <= upto_s);
        Some(self.over.drain(..n).collect())
    }
}

/// Gives one output frame to the context and to the finder of the ends of words. `blank_run` and `space` are those of the greedy decoder, `quiet` the
/// frames since the key was down. The context says whether a transmission ends here, for both.
fn judge_row(
    context: &mut Option<ContextBuf>,
    overs: &mut Option<WordOvers>,
    (index, logits): (u64, &[f32]),
    (blank_run, space, quiet): (u64, bool, u64),
) {
    let Some(c) = context else {
        return;
    };
    c.heard_key(quiet);
    c.frame(index, logits, blank_run);
    if let Some(w) = overs {
        w.frame(
            out_time(index),
            blank_run,
            space,
            quiet,
            c.ends_at(blank_run),
        );
    }
}

/// Channel frame time of the last key-down sub-frame of output frame `index`: the key logits of
/// output frame `j` are the feature frames `52+4j ..= 55+4j` (SPEC §9.4); `None` when all are up.
pub fn last_key_down_time(index: u64, key: &[f32]) -> Option<f64> {
    let first = 52 + 4 * index;
    (0..key.len().min(4))
        .filter(|&i| key[i] > 0.0)
        .map(|i| frame_time(first + i as u64))
        .fold(None, |m, t| Some(m.map_or(t, |m: f64| m.max(t))))
}

/// Key-down stretches shorter than this many feature frames (4 ms each) are noise of the key head, not an element, and are not
/// handed out (T49.6): 12 ms, shorter than a dot at 60 WPM (20 ms).
pub const MIN_KEY_RUN_FRAMES: u64 = 3;

/// Collects the key-down stretches of the key mask (T49.6): read-only, off until [`KeyRunTracker::set_on`].
#[derive(Default)]
struct KeyRunTracker {
    on: bool,
    /// First and last key-down feature frame of the stretch that is running.
    open: Option<(u64, u64)>,
    done: Vec<KeyRun>,
}

impl KeyRunTracker {
    fn set_on(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.open = None;
            self.done.clear();
        }
    }

    fn close(&mut self) {
        if let Some((a, b)) = self.open.take() {
            if b + 1 - a >= MIN_KEY_RUN_FRAMES {
                let half = (frame_time(1) - frame_time(0)) / 2.0;
                self.done.push(KeyRun {
                    t_start: frame_time(a) - half,
                    t_end: frame_time(b) + half,
                });
            }
        }
    }

    /// The key logits of output frame `index` (its 4 feature frames `52+4j ..= 55+4j`).
    fn frame(&mut self, index: u64, key: &[f32]) {
        if !self.on {
            return;
        }
        let first = 52 + 4 * index;
        for (i, &k) in key.iter().take(4).enumerate() {
            let f = first + i as u64;
            if k > 0.0 {
                match &mut self.open {
                    Some((_, last)) => *last = f,
                    None => self.open = Some((f, f)),
                }
            } else {
                self.close();
            }
        }
    }
}

/// What the model gave for one output frame (read-only tap of [`NeuralDecoder::with_trace`], T47.2c).
#[derive(Clone, Debug, PartialEq)]
pub struct OutTrace {
    /// Output frame index `j` (its centre is feature frame `54 + 4j`, SPEC §9.1).
    pub index: u64,
    /// The `VOCAB` CTC logits.
    pub logits: Vec<f32>,
    /// The key-mask logits of the frame (4 sub-frames, SPEC §9.4); the key counts as down when
    /// any of them is above 0, as in [`WordGap`] and the silence reset.
    pub key: Vec<f32>,
}

/// Model + greedy CTC as a `ChannelDecoder`.
pub struct NeuralDecoder {
    stream: ModelStream,
    greedy: GreedyCtc,
    last_error: Option<DecodeError>,
    /// `last_error` was handed out by `take_error`.
    error_told: bool,
    state_reset: bool,
    context: Option<ContextBuf>,
    /// Output frames since the key head last said "key down" (any of the 4 logits > 0).
    key_quiet_run: u64,
    /// Channel frame time of the last key-down feature frame (T38.6), `None` before the first one.
    last_key_down_s: Option<f64>,
    /// Channel frame time of the latest feature frame given to `push_frame`.
    frame_s: f64,
    word_gap: WordGap,
    /// The ends of transmissions that end a word; only with a second reader.
    overs: Option<WordOvers>,
    /// An end of a transmission that is told later whether it ends a word ([`WordEnd::Waits`]).
    held_end_s: Option<f64>,
    /// The time up to which the text is judged, when it was not given out yet.
    judged_s: Option<f64>,
    /// Copy of every output frame of the model, only after [`NeuralDecoder::with_trace`].
    trace: Option<Vec<OutTrace>>,
    /// The key-down stretches for the learning view (T49.6), off by default.
    key_runs: KeyRunTracker,
    /// The same stretches for the shown speed (T67.33f), always on.
    pace_runs: KeyRunTracker,
    /// The speed that the screens show.
    pace: Pace,
}

impl NeuralDecoder {
    /// Create a decoder around a shared model.
    pub fn new(model: Arc<Model>) -> Self {
        let temperature = model.meta().conf_temperature;
        NeuralDecoder {
            stream: ModelStream::new(model),
            greedy: GreedyCtc::with_temperature(temperature),
            last_error: None,
            error_told: false,
            state_reset: true,
            context: None,
            key_quiet_run: 0,
            last_key_down_s: None,
            frame_s: 0.0,
            word_gap: WordGap::new(),
            overs: None,
            held_end_s: None,
            judged_s: None,
            trace: None,
            key_runs: KeyRunTracker::default(),
            pace_runs: KeyRunTracker {
                on: true,
                ..Default::default()
            },
            pace: Pace::default(),
        }
    }

    /// Starts keeping a copy of the model output (logits and key logits) of every output frame, to
    /// be read with [`NeuralDecoder::take_trace`]. Only reads: the characters, their times and the
    /// revisions are the same with and without it. Off by default (it allocates per frame).
    pub fn with_trace(mut self) -> Self {
        self.trace = Some(Vec::new());
        self
    }

    /// The output frames recorded since the last call (empty without [`NeuralDecoder::with_trace`]).
    pub fn take_trace(&mut self) -> Vec<OutTrace> {
        self.trace.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Revises every finished transmission with `scorer` (see [`ContextBuf`]); the raw text is
    /// still emitted as before and the revisions come through `take_revisions`.
    pub fn with_context(self, scorer: Arc<dyn Scorer>) -> Self {
        self.with_context_search(scorer, DEFAULT_BEAM, DEFAULT_N_BEST)
    }

    /// Like [`NeuralDecoder::with_context`], with the beam width and the number of hypotheses of
    /// the revision search given (see [`ContextBuf::search_width`]).
    pub fn with_context_search(
        mut self,
        scorer: Arc<dyn Scorer>,
        beam: usize,
        n_best: usize,
    ) -> Self {
        self.context = Some(ContextBuf::new(scorer).search_width(beam, n_best));
        self
    }

    /// Turns the memory of the channel on for the revisions (T38.4, stage 4; see
    /// [`ContextBuf::memory`]). Without a context there is nothing to remember: no effect.
    pub fn with_memory(mut self, book: Option<Arc<CallBook>>, book_bonus: f32) -> Self {
        self.context = self.context.map(|c| c.memory(book, book_bonus));
        self
    }

    /// The word the memory never takes (the expedition call of a DX profile; see
    /// [`ContextBuf::memory_skip`]). Without the memory there is nothing to skip: no effect.
    pub fn with_memory_skip(mut self, word: Option<String>) -> Self {
        self.context = self.context.map(|c| c.memory_skip(word));
        self
    }

    /// Cuts long transmissions into segments that are revised one by one (T48.2; see
    /// [`ContextBuf::rolling`]). Off by default. Without a context there is nothing to cut: no
    /// effect, so call it after [`NeuralDecoder::with_context`].
    pub fn with_rolling(mut self, on: bool) -> Self {
        self.context = self.context.map(|c| c.rolling(on));
        self
    }

    /// Reads the transmissions of which the network is not sure a second time, from the sound that
    /// [`ChannelDecoder::push_sound`] brings (T67.7; see [`ContextBuf::second`]). Without a context there is no text to put it
    /// in place of: no effect, so call it after [`NeuralDecoder::with_context`]. `heard` = the callsigns that this channel and
    /// those beside it hear.
    pub fn with_second(mut self, reader: Arc<SecondReader>, heard: HeardCalls) -> Self {
        let temperature = self.greedy.temperature();
        self.context = self.context.map(|c| c.second(reader, heard, temperature));
        self.overs = self.context.as_ref().map(|_| WordOvers::default());
        self
    }

    /// Reads the transmissions in short parts while they go on (T67.29; see [`ContextBuf::in_parts`]). For a channel of a live engine;
    /// no effect without a second reader, so call it after [`NeuralDecoder::with_second`].
    pub fn with_parts(mut self, on: bool) -> Self {
        self.context = self.context.map(|c| c.in_parts(on));
        self
    }

    /// Takes another station that sends close to ours at the same time out of the sound of the second reading, or leaves the text of the network there
    /// (T67.40, T67.56; see [`ContextBuf::one_station`]). For a channel that listens to one station; no effect without a second reader, so call it after [`NeuralDecoder::with_second`].
    pub fn with_one_station(mut self, on: bool) -> Self {
        self.context = self.context.map(|c| c.one_station(on));
        self
    }

    /// The channel is one of many (T67.32; see [`ContextBuf::one_of_many`]); no effect without a second reader, so call it after
    /// [`NeuralDecoder::with_second`].
    pub fn one_of_many(mut self, on: bool) -> Self {
        self.context = self.context.map(|c| c.one_of_many(on));
        self
    }

    /// Tells the context the speed of the channel in WPM (`None` when unknown), for the longest
    /// silence inside a word of the rolling segments (see [`ContextBuf::set_wpm`]). The owner of
    /// the decoder calls it as its estimate changes; the decoder has none of its own for this
    /// ([`ChannelDecoder::wpm`] is `None`; [`ChannelDecoder::shown_wpm`] is for the screens only). No effect without a context.
    pub fn set_speed_wpm(&mut self, wpm: Option<f64>) {
        if let Some(c) = &mut self.context {
            c.set_wpm(wpm);
        }
    }

    /// Starts with the prosign rule of T21.22 on (see [`NeuralDecoder::set_prosign_rule`]).
    pub fn with_prosign_rule(mut self, rule: ProsignRule) -> Self {
        self.greedy.set_prosign_rule(Some(rule));
        self
    }

    /// Turns the prosign rule on (`Some`) or off (`None`): a prosign or `<ERR>` whose confidence
    /// (`DecodedChar::confidence`, with `conf_temperature`) is below `min_conf` is dropped or
    /// replaced. Off by default; the revisions with context are not changed by it.
    pub fn set_prosign_rule(&mut self, rule: Option<ProsignRule>) {
        self.greedy.set_prosign_rule(rule);
    }

    /// Turns the clearing of the GRU state after 3 s of silence (no character, no key-down) off
    /// (for comparisons with a whole-sequence decoder, which has no such rule).
    pub fn without_state_reset(mut self) -> Self {
        self.state_reset = false;
        self
    }

    /// The first model error, after which no more characters are emitted.
    pub fn last_error(&self) -> Option<&DecodeError> {
        self.last_error.as_ref()
    }
}

impl ChannelDecoder for NeuralDecoder {
    fn push_frame(&mut self, index: u64, frame: &FeatFrame, out: &mut Vec<DecodedChar>) {
        self.frame_s = frame_time(index);
        if self.last_error.is_some() {
            return;
        }
        let mut reset = false;
        let last_key_down = &mut self.last_key_down_s;
        let reset_on = self.state_reset;
        let greedy = &mut self.greedy;
        let context = &mut self.context;
        let key_quiet = &mut self.key_quiet_run;
        let word_gap = &mut self.word_gap;
        let overs = &mut self.overs;
        let trace = &mut self.trace;
        let key_runs = &mut self.key_runs;
        let (pace_runs, pace) = (&mut self.pace_runs, &mut self.pace);
        let r = self.stream.push(frame, &mut |o| {
            key_runs.frame(o.index, o.key);
            if let Some(t) = trace {
                t.push(OutTrace {
                    index: o.index,
                    logits: o.logits.to_vec(),
                    key: o.key.to_vec(),
                });
            }
            let blank_before = greedy.blank_run();
            let first_new = out.len();
            greedy.push(o.index, o.logits, out);
            pace_runs.frame(o.index, o.key);
            pace_runs.done.drain(..).for_each(|r| pace.run(r));
            for c in out.get(first_new..).unwrap_or_default() {
                pace.letter(c.token, c.time_s);
            }
            // key-down: any of the 4 key-mask logits of the output frame above 0 (p > 0.5)
            let key_down = o.key.iter().any(|&k| k > 0.0);
            if key_down {
                *key_quiet = 0;
                if let Some(t) = last_key_down_time(o.index, o.key) {
                    *last_key_down = Some(t);
                }
            } else {
                *key_quiet += 1;
            }
            let (blank_run, space) = (greedy.blank_run(), greedy.in_space());
            judge_row(
                context,
                overs,
                (o.index, o.logits),
                (blank_run, space, *key_quiet),
            );
            word_gap.frame(blank_before, greedy.blank_run(), key_down, out, first_new);
            // once per silent stretch: both counters only grow by one per output frame
            if reset_on && greedy.blank_run().min(*key_quiet) == SILENCE_RESET_FRAMES {
                reset = true;
            }
        });
        if let Err(e) = r {
            self.last_error = Some(e);
            return;
        }
        if reset {
            self.stream.reset_state();
        }
    }

    fn key_silence_s(&self) -> Option<f64> {
        self.last_key_down_s.map(|t| (self.frame_s - t).max(0.0))
    }

    fn set_key_runs(&mut self, on: bool) {
        self.key_runs.set_on(on);
    }

    fn take_key_runs(&mut self, out: &mut Vec<KeyRun>) {
        out.append(&mut self.key_runs.done);
    }

    fn flush(&mut self, out: &mut Vec<DecodedChar>) {
        self.key_runs.close();
        if self.last_error.is_none() {
            let first_new = out.len();
            self.greedy.flush(out);
            self.word_gap.emitted(out, first_new);
        }
        // also after an error: what was read until then gets its revision
        if let Some(c) = &mut self.context {
            c.finish();
        }
        if let Some(w) = &mut self.overs {
            w.flush();
        }
    }

    fn foreign_readings(&self) -> u64 {
        self.context
            .as_ref()
            .map_or(0, ContextBuf::foreign_readings)
    }

    fn take_error(&mut self) -> Option<String> {
        if self.error_told {
            return None;
        }
        let e = self.last_error.as_ref()?.to_string();
        self.error_told = true;
        Some(e)
    }

    fn take_revisions(&mut self, out: &mut Vec<Revision>) {
        if let Some(c) = &mut self.context {
            c.take(out);
        }
    }

    fn hurry(&mut self) {
        if let Some(c) = &mut self.context {
            c.hurry();
        }
    }

    fn settle_context(&mut self) {
        if let Some(c) = &mut self.context {
            c.wait();
        }
    }

    fn take_settled(&mut self) -> Option<f64> {
        self.context.as_mut().and_then(ContextBuf::take_settled)
    }

    fn take_judged(&mut self) -> Option<JudgedTo> {
        if let (Some(t), Some(c)) = (self.held_end_s, &mut self.context) {
            let end = c.word_end(t);
            if end != WordEnd::Waits {
                self.held_end_s = None;
            }
            if end == WordEnd::Over {
                // told by itself: the words behind it are judged later
                return Some(JudgedTo {
                    upto_s: t,
                    over_s: vec![t],
                });
            }
        }
        if let Some(t) = self.context.as_mut().and_then(ContextBuf::take_judged) {
            self.judged_s = Some(t);
        }
        let upto_s = self.judged_s?;
        let mut over_s = match &mut self.overs {
            Some(w) => w.take(upto_s)?,
            None => Vec::new(),
        };
        if let Some(c) = &mut self.context {
            over_s.retain(|t| {
                let end = c.word_end(*t);
                if end == WordEnd::Waits {
                    self.held_end_s = Some(*t);
                }
                end == WordEnd::Over
            });
        }
        self.judged_s = None;
        Some(JudgedTo { upto_s, over_s })
    }

    fn take_transmissions(&mut self, out: &mut Vec<Transmission>) {
        if let Some(c) = &mut self.context {
            c.take_transmissions(out);
        }
    }

    fn debug_buffer_bytes(&self) -> usize {
        self.context.as_ref().map_or(0, ContextBuf::buffer_bytes)
    }

    fn take_memory(&mut self) -> Option<ChannelMemory> {
        self.context
            .as_mut()
            .filter(|c| c.memory_on())
            .map(ContextBuf::take_memory)
    }

    fn set_memory(&mut self, memory: ChannelMemory) {
        if let Some(c) = &mut self.context {
            c.set_memory(memory);
        }
    }

    fn wpm(&self) -> Option<f32> {
        None
    }

    fn shown_wpm(&self) -> Option<f32> {
        self.pace.wpm().map(|w| w as f32)
    }

    fn set_prosign_rule(&mut self, rule: Option<ProsignRule>) {
        NeuralDecoder::set_prosign_rule(self, rule);
    }

    fn push_sound(&mut self, audio: &[f32], tone_hz: f64) {
        // after an error no row of the network comes any more, and nothing would ever let go of the sound
        if let Some(c) = self.context.as_mut().filter(|_| self.last_error.is_none()) {
            c.push_sound(audio, tone_hz);
        }
    }

    fn sound_cut(&mut self) {
        if let Some(c) = &mut self.context {
            c.sound_cut();
        }
    }

    fn search_here(&mut self) {
        self.context = self.context.take().map(|c| c.inline(true));
    }

    fn set_keep_rows(&mut self, keep: bool) {
        if let Some(c) = &mut self.context {
            c.set_keep_rows(keep);
        }
    }

    fn take_rows(&mut self, out: &mut Vec<cw_core::decoder::TransmissionRows>) {
        if let Some(c) = &mut self.context {
            c.take_rows(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::END_BLANK_FRAMES;

    /// Feeds `WordGap` a script: `'.'` blank and quiet, `'k'` blank with key-down, a letter or
    /// `'_'` (space) one frame of that character. A character is given out when its run ends.
    fn word_gap_run(script: &[(char, u64)]) -> String {
        let mut wg = WordGap::new();
        let mut out: Vec<DecodedChar> = Vec::new();
        let (mut blank, mut open): (u64, Option<u8>) = (0, None);
        let tok = |c: char| {
            if c == '_' {
                SPACE
            } else {
                cw_core::token::encode(&c.to_string()).unwrap()[0]
            }
        };
        let mut t = 0u64;
        for &(c, n) in script {
            for _ in 0..n {
                let before = blank;
                let first_new = out.len();
                let is_blank = c == '.' || c == 'k';
                let cur = (!is_blank).then(|| tok(c));
                if cur != open {
                    if let Some(token) = open {
                        out.push(DecodedChar::new(token, t as f64, 0.9));
                    }
                    open = cur;
                }
                blank = if is_blank { blank + 1 } else { 0 };
                wg.frame(before, blank, c == 'k' || !is_blank, &mut out, first_new);
                t += 1;
            }
        }
        let first_new = out.len();
        if let Some(token) = open {
            out.push(DecodedChar::new(token, t as f64, 0.9));
        }
        wg.emitted(&mut out, first_new);
        cw_core::decoder::chars_to_string(&out)
    }

    /// Feeds [`WordOvers`] a script like the one of [`word_gap_run`]; the time of a frame is its number.
    fn overs_run(script: &[(char, u64)]) -> WordOvers {
        let mut w = WordOvers::default();
        let (mut t, mut blank, mut quiet) = (0.0, 0, 0);
        for &(c, n) in script {
            for _ in 0..n {
                blank = if c == '.' || c == 'k' { blank + 1 } else { 0 };
                quiet = if c == '.' || c == '_' { quiet + 1 } else { 0 };
                w.frame(t, blank, c == '_', quiet, blank >= END_BLANK_FRAMES);
                t += 1.0;
            }
        }
        w
    }

    #[test]
    fn a_long_sign_ends_a_transmission_and_not_the_word() {
        let end = END_BLANK_FRAMES;
        let taken = |script: &[(char, u64)]| {
            overs_run(script)
                .take(1e9)
                .map(|ends| ends.iter().map(|t| *t as u64).collect::<Vec<_>>())
        };
        // the letter has the frames 0 to 2, the transmission ends with the frame `end + 2`
        assert_eq!(taken(&[('A', 3), ('.', end)]), Some(vec![end + 2]));
        // a slow station: the key is down for most of the time; before the next letter nobody knows, then the word goes on
        let slow = [('L', 3), ('.', 20), ('k', end - 20), ('.', 5), ('0', 3)];
        assert_eq!(taken(&slow[..3]), None);
        assert_eq!(taken(&slow), Some(vec![]));
        // the network has written a space there, or the key was up long enough before the sign
        assert_eq!(
            taken(&[('L', 3), ('.', 20), ('k', end - 20), ('_', 2)]),
            Some(vec![end + 2])
        );
        let up = WORD_OVER_QUIET_FRAMES;
        assert_eq!(
            taken(&[('L', 3), ('.', up), ('k', end - up), ('0', 3)]),
            Some(vec![end + 2])
        );
        assert_eq!(
            taken(&[('L', 3), ('.', up - 1), ('k', end - up + 1), ('0', 3)]),
            Some(vec![])
        );
        // the pause may come after the end of the transmission: a noise at first
        let late = [('L', 3), ('.', 40), ('k', 60), ('.', up)];
        assert_eq!(taken(&late), Some(vec![end + 2]));
        // the key head never comes to rest
        let noise: Vec<(char, u64)> = (0..WORD_OVER_FRAMES)
            .map(|i| (if i % 30 == 0 { 'k' } else { '.' }, 1))
            .collect();
        let mut script = vec![('L', 3)];
        script.extend(&noise[..noise.len() - 1]);
        assert_eq!(taken(&script), None);
        script.push(('.', 1));
        assert_eq!(taken(&script), Some(vec![end + 2]));
        // the end of the stream ends every word
        let mut w = overs_run(&slow[..3]);
        w.flush();
        assert_eq!(w.take(1e9).map(|v| v.len()), Some(1));
    }

    /// A context of a conversation that is read in parts, with the rule of the key or without it.
    fn talking(keyed: bool) -> ContextBuf {
        use crate::second::tests::reader;
        use crate::second::{HeardCalls, SecondConfig, WordTree};
        let table = Arc::new(cw_lang::CharTable::every_letter());
        let words = Arc::new(WordTree::new(["THE"], &table, 0.5));
        let cfg = SecondConfig {
            keyed,
            ..SecondConfig::talk()
        };
        let second = reader(cfg, &["SP9XYZ"]).with_talk(table, words);
        ContextBuf::new(Arc::new(cw_lang::NullScorer))
            .rolling(true)
            .second(Arc::new(second), HeardCalls::default(), 1.0)
            .in_parts(true)
            .inline(true)
    }

    /// Gives the context and the finder of the ends the rows `0..upto`, as the decoder does: letters at the rows `letters`, the key heard up to the row
    /// `heard`. `look` is called after every row.
    fn rows_into(
        d: &mut NeuralDecoder,
        letters: &[u64],
        heard: u64,
        upto: u64,
        mut look: impl FnMut(&mut NeuralDecoder, u64),
    ) {
        let (mut blank_run, mut quiet) = (0, 0);
        for j in 0..upto {
            let is_letter = letters.contains(&j);
            blank_run = if is_letter { 0 } else { blank_run + 1 };
            quiet = if j <= heard { 0 } else { quiet + 1 };
            let mut logits = [0.0f32; cw_core::consts::VOCAB];
            let token = match is_letter {
                true => usize::from(cw_core::token::encode("E").unwrap()[0]),
                false => usize::from(cw_core::token::BLANK),
            };
            logits[token] = 20.0;
            let row = (j, &logits[..]);
            judge_row(&mut d.context, &mut d.overs, row, (blank_run, false, quiet));
            look(d, j);
        }
    }

    fn talking_decoder(keyed: bool) -> NeuralDecoder {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
        let model = Model::load(std::path::Path::new(dir)).unwrap();
        let mut d = NeuralDecoder::new(Arc::new(model));
        d.context = Some(talking(keyed));
        d.overs = Some(WordOvers::default());
        d
    }

    #[test]
    fn the_end_of_a_word_is_opened_at_the_row_at_which_the_transmission_ends() {
        // (letters, the last row with the key, the row of the end)
        let (usual, most, up) = (END_BLANK_FRAMES, 188, WORD_OVER_QUIET_FRAMES);
        for (keyed, letters, heard, end) in [
            (false, &[0][..], 600, usual),
            (true, &[0], 10, usual),
            (true, &[0], 100, 100 + up),
            (true, &[0], 600, most),
            (true, &[0, 150], 600, 150 + most),
        ] {
            let mut d = talking_decoder(keyed);
            let mut opened = Vec::new();
            rows_into(&mut d, letters, heard, end + up + 1, |d, j| {
                let w = d.overs.as_ref().unwrap();
                if opened.is_empty() && (w.open.is_some() || !w.over.is_empty()) {
                    opened.push((j, w.open.or_else(|| w.over.first().copied()).unwrap()));
                }
            });
            assert_eq!(
                opened,
                [(end, out_time(end))],
                "{keyed} {letters:?} {heard}"
            );
        }
    }

    #[test]
    fn the_end_that_the_context_tells_is_the_one_that_is_judged_as_the_end_of_a_word() {
        // (rows of the letters, the last row with the key, the ends of the transmissions, the end of the word)
        for (keyed, letters, heard, ends, over) in [
            // a slow station: 1.7 s without a letter and the key heard, then its last letter, and the key is heard a little longer
            (true, &[0, 110][..], 130, &[204][..], 204),
            (false, &[0, 110], 130, &[94, 204], 204),
            // the key is heard for a while after the last letter: the end comes later, for both
            (true, &[0], 100, &[163], 163),
            (false, &[0], 100, &[94], 94),
        ] {
            let mut d = talking_decoder(keyed);
            let (mut told, mut transmissions) = (Vec::new(), Vec::new());
            rows_into(&mut d, letters, heard, 400, |d, _| {
                told.extend(d.take_judged().map(|t| t.over_s).unwrap_or_default());
                d.take_revisions(&mut Vec::new());
                d.take_transmissions(&mut transmissions);
            });
            assert_eq!(told, [out_time(over)], "{keyed} {letters:?}");
            let got: Vec<f64> = transmissions.iter().map(|t| t.t_end).collect();
            let want: Vec<f64> = ends.iter().map(|&j| out_time(j)).collect();
            assert_eq!(got, want, "{keyed} {letters:?}");
        }
    }

    #[test]
    fn the_ends_of_words_are_told_once_and_as_far_as_the_text_is_judged() {
        let over = [('A', 3), ('.', 150)];
        let mut script = over.to_vec();
        script.extend(over);
        script.extend([('L', 3), ('k', END_BLANK_FRAMES)]);
        let mut w = overs_run(&script);
        let ends = |w: &mut WordOvers, upto: f64| w.take(upto).map(|v| v.len());
        assert_eq!(ends(&mut w, 90.0), Some(0));
        assert_eq!(ends(&mut w, 200.0), Some(1));
        // the end that nobody knows of holds back only what lies behind it
        assert_eq!(ends(&mut w, 306.0 + 2.0 + END_BLANK_FRAMES as f64), None);
        assert_eq!(ends(&mut w, 300.0), Some(1));
        assert_eq!(ends(&mut w, 300.0), Some(0));
    }

    #[test]
    fn word_gap_puts_a_space_after_a_long_quiet_break_only() {
        let n = WORD_GAP_QUIET_FRAMES;
        // a long quiet break between two characters: a space; one frame less: none
        assert_eq!(
            word_gap_run(&[('A', 3), ('.', n), ('B', 3), ('.', 5)]),
            "A B"
        );
        assert_eq!(
            word_gap_run(&[('A', 3), ('.', n - 1), ('B', 3), ('.', 5)]),
            "AB"
        );
        // the same number of blank frames with the key down for most of them (a long character
        // at slow speed): no space
        assert_eq!(
            word_gap_run(&[('A', 3), ('.', 20), ('k', n), ('.', 20), ('B', 3)]),
            "AB"
        );
        // quiet frames add up over a break with a few key-down frames in it (a phantom)
        assert_eq!(
            word_gap_run(&[('A', 3), ('.', n / 2), ('k', 4), ('.', n / 2), ('B', 3)]),
            "A B"
        );
        // the model's own space is kept and not doubled, before or after the break
        assert_eq!(
            word_gap_run(&[('A', 3), ('_', 2), ('.', n), ('B', 3)]),
            "A B"
        );
        assert_eq!(
            word_gap_run(&[('A', 3), ('.', n), ('_', 2), ('B', 3)]),
            "A B"
        );
        // nothing before the first character, also after long noise
        assert_eq!(word_gap_run(&[('.', 3 * n), ('A', 3), ('B', 3)]), "AB");
        // the last character of the stream (given out by flush) gets its space too
        assert_eq!(word_gap_run(&[('A', 3), ('.', n), ('B', 3)]), "A B");
        // every break counts from zero
        assert_eq!(
            word_gap_run(&[('A', 3), ('.', n - 1), ('B', 3), ('.', n - 1), ('C', 3)]),
            "ABC"
        );
    }
    use cw_core::rng::Rng;
    use std::path::PathBuf;

    #[test]
    fn random_frames_do_not_panic_and_times_are_monotone() {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/model-tiny"
        ));
        let model = Arc::new(Model::load(&dir).unwrap());
        let mut d = NeuralDecoder::new(model);
        let mut rng = Rng::from_seed(3);
        let mut out = Vec::new();
        for i in 0..2000u64 {
            let mut f = [0.0f32; 23];
            for v in &mut f {
                *v = rng.range(-0.75, 3.0) as f32;
            }
            d.push_frame(i, &f, &mut out);
        }
        d.flush(&mut out);
        assert!(d.last_error().is_none());
        assert!(d.wpm().is_none());
        for w in out.windows(2) {
            assert!(w[1].time_s >= w[0].time_s);
        }
        assert!(out.iter().all(|c| c.token != 0 && c.confidence.is_finite()));
    }

    #[test]
    fn the_prosign_rule_of_the_neural_decoder_only_removes_prosigns() {
        use cw_core::decoder::ProsignFallback;
        use cw_core::token::is_prosign;
        let model = Arc::new(
            Model::load(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../testdata/model-tiny"
            )))
            .unwrap(),
        );
        let rule = ProsignRule {
            min_conf: 2.0, // no confidence reaches it
            fallback: ProsignFallback::Drop,
        };
        let frames: Vec<[f32; 23]> = {
            let mut rng = Rng::from_seed(11);
            (0..3000)
                .map(|_| {
                    let mut f = [0.0f32; 23];
                    for v in &mut f {
                        *v = rng.range(-0.75, 3.0) as f32;
                    }
                    f
                })
                .collect()
        };
        let run = |mut d: NeuralDecoder| {
            let mut out = Vec::new();
            for (i, f) in frames.iter().enumerate() {
                d.push_frame(i as u64, f, &mut out);
            }
            d.flush(&mut out);
            out
        };
        let off = run(NeuralDecoder::new(Arc::clone(&model)));
        let on = run(NeuralDecoder::new(Arc::clone(&model)).with_prosign_rule(rule));
        let mut cleared = NeuralDecoder::new(Arc::clone(&model)).with_prosign_rule(rule);
        cleared.set_prosign_rule(None);
        assert_eq!(run(cleared), off, "set_prosign_rule(None) turns it off");
        assert!(on.iter().all(|c| !is_prosign(c.token)));
        let kept: Vec<u8> = off
            .iter()
            .map(|c| c.token)
            .filter(|&t| !is_prosign(t))
            .collect();
        // WordGap may add a space next to a dropped character, so compare the letters only
        let letters = |v: &[DecodedChar]| -> Vec<u8> {
            v.iter().map(|c| c.token).filter(|&t| t != SPACE).collect()
        };
        assert_eq!(
            letters(&on),
            kept.into_iter().filter(|&t| t != SPACE).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_decoder_with_context_emits_the_same_characters_as_without() {
        let model = Arc::new(
            Model::load(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../testdata/model-tiny"
            )))
            .unwrap(),
        );
        let run = |with: bool| {
            let mut d = NeuralDecoder::new(Arc::clone(&model));
            if with {
                d = d.with_context(Arc::new(cw_lang::NullScorer));
            }
            let mut rng = Rng::from_seed(9);
            let mut out = Vec::new();
            for i in 0..3000u64 {
                let mut f = [0.0f32; 23];
                for v in &mut f {
                    *v = rng.range(-0.75, 3.0) as f32;
                }
                d.push_frame(i, &f, &mut out);
            }
            d.flush(&mut out);
            let mut revs = Vec::new();
            d.take_revisions(&mut revs);
            (out, revs, d.debug_buffer_bytes())
        };
        let (plain, revs0, bytes0) = run(false);
        let (with, revs1, bytes1) = run(true);
        assert_eq!(plain, with, "context must not change the raw characters");
        // without context there are no revisions; with a neutral scorer the beam search can still
        // find a more probable reading than greedy on noisy output, and then it says so
        assert!(revs0.is_empty());
        assert!(revs1.iter().all(|r| r.ctx != r.raw && r.t_end >= r.t_start));
        assert_eq!(bytes0, 0);
        assert!(bytes1 <= 4 * crate::context::MAX_FRAMES * 49 * 4);
    }

    #[test]
    fn the_trace_copies_every_output_frame_and_changes_nothing() {
        let model = Arc::new(
            Model::load(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../testdata/model-tiny"
            )))
            .unwrap(),
        );
        let run = |traced: bool| {
            let mut d = NeuralDecoder::new(Arc::clone(&model));
            if traced {
                d = d.with_trace();
            }
            let mut rng = Rng::from_seed(9);
            let mut out = Vec::new();
            for i in 0..3000u64 {
                let mut f = [0.0f32; 23];
                for v in &mut f {
                    *v = rng.range(-0.75, 3.0) as f32;
                }
                d.push_frame(i, &f, &mut out);
            }
            d.flush(&mut out);
            (out, d.take_trace())
        };
        let (plain, none) = run(false);
        let (traced, trace) = run(true);
        assert_eq!(plain, traced, "the trace must not change the characters");
        assert!(none.is_empty());
        assert!(!trace.is_empty());
        for (k, t) in trace.iter().enumerate() {
            assert_eq!(t.index, k as u64);
            assert_eq!(t.logits.len(), cw_core::consts::VOCAB);
            assert_eq!(t.key.len(), 4);
        }
        // the letters of the greedy decoder follow from the traced logits alone (the spaces of
        // `WordGap` do not, so they are left out)
        let mut g = GreedyCtc::with_temperature(model.meta().conf_temperature);
        let mut again = Vec::new();
        for t in &trace {
            g.push(t.index, &t.logits, &mut again);
        }
        g.flush(&mut again);
        let letters = |v: &[DecodedChar]| -> Vec<(u8, u64)> {
            v.iter()
                .filter(|c| c.token != SPACE)
                .map(|c| (c.token, (c.time_s * 1e6).round() as u64))
                .collect()
        };
        assert_eq!(letters(&plain), letters(&again));
    }

    #[test]
    fn rolling_does_not_change_the_raw_characters_nor_depend_on_when_the_revisions_are_taken() {
        let model = Arc::new(
            Model::load(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../testdata/model-tiny"
            )))
            .unwrap(),
        );
        let frames: Vec<[f32; 23]> = {
            let mut rng = Rng::from_seed(9);
            (0..6000)
                .map(|_| {
                    let mut f = [0.0f32; 23];
                    for v in &mut f {
                        *v = rng.range(-0.75, 3.0) as f32;
                    }
                    f
                })
                .collect()
        };
        let run = |rolling: bool, every: usize| {
            let mut d = NeuralDecoder::new(Arc::clone(&model))
                .with_context(Arc::new(cw_lang::NullScorer))
                .with_rolling(rolling);
            d.set_speed_wpm(Some(20.0));
            let (mut out, mut revs, mut tx) = (Vec::new(), Vec::new(), Vec::new());
            for (i, f) in frames.iter().enumerate() {
                d.push_frame(i as u64, f, &mut out);
                // the features come in portions of any size and the caller takes in between
                if every > 0 && i % every == 0 {
                    d.take_revisions(&mut revs);
                }
            }
            d.flush(&mut out);
            d.settle_context();
            d.take_revisions(&mut revs);
            d.take_transmissions(&mut tx);
            (out, revs, tx)
        };
        let plain = run(false, 0);
        let rolled = run(true, 0);
        assert_eq!(plain.0, rolled.0, "the raw characters do not depend on it");
        for every in [1, 37, 1000] {
            assert_eq!(run(true, every), rolled, "taking every {every} frames");
        }
        // without a context there is nothing to cut: no effect
        let mut bare = NeuralDecoder::new(Arc::clone(&model)).with_rolling(true);
        bare.set_speed_wpm(Some(20.0));
        assert_eq!(bare.debug_buffer_bytes(), 0);
    }

    #[test]
    fn a_decoder_that_has_stopped_keeps_no_more_sound() {
        let reader = crate::second::tests::reader(Default::default(), &["K1ABC"]);
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
        let model = Arc::new(Model::load(&PathBuf::from(dir)).unwrap());
        let mut d = NeuralDecoder::new(model)
            .with_context(Arc::new(cw_lang::NullScorer))
            .with_second(Arc::new(reader), Default::default());
        d.push_sound(&[0.0; 8000], 600.0);
        let kept = d.debug_buffer_bytes();
        assert!(kept >= 8000 * 4, "{kept}");
        // no row of the network will ever say which of it is over
        d.last_error = Some(DecodeError::Json("stopped".into()));
        for _ in 0..60 {
            d.push_sound(&[0.0; 8000], 600.0);
        }
        assert_eq!(d.debug_buffer_bytes(), kept);
    }

    #[test]
    fn the_error_that_stopped_the_decoder_is_handed_out_once() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/model-tiny");
        let model = Arc::new(Model::load(&PathBuf::from(dir)).unwrap());
        let mut d = NeuralDecoder::new(model).with_context(Arc::new(cw_lang::NullScorer));
        assert!(d.take_error().is_none());
        // something is read before the failure: at the end it is still a whole transmission, with its revision
        let mut rng = Rng::from_seed(9);
        let (mut out, mut tx) = (Vec::new(), Vec::new());
        for i in 0..300u64 {
            let mut f = [0.0f32; 23];
            for v in &mut f {
                *v = rng.range(-0.75, 3.0) as f32;
            }
            d.push_frame(i, &f, &mut out);
        }
        d.take_transmissions(&mut tx);
        assert!(!out.is_empty() && tx.is_empty());
        d.last_error = Some(DecodeError::Json("stopped".into()));
        assert!(d.take_error().unwrap().contains("stopped"));
        assert!(d.take_error().is_none());
        d.flush(&mut out);
        d.settle_context();
        d.take_transmissions(&mut tx);
        assert_eq!(tx.len(), 1);
    }

    #[test]
    fn silence_reset_constant() {
        assert_eq!(SILENCE_RESET_FRAMES, 188);
    }
}

#[cfg(test)]
mod key_run_tests {
    use super::*;

    fn feed(t: &mut KeyRunTracker, frames: &[bool]) {
        for (j, c) in frames.chunks(4).enumerate() {
            let key: Vec<f32> = c.iter().map(|&d| if d { 1.0 } else { -1.0 }).collect();
            t.frame(j as u64, &key);
        }
    }

    #[test]
    fn a_stretch_is_handed_out_when_the_key_goes_up_with_the_edges_of_its_frames() {
        let mut t = KeyRunTracker::default();
        t.set_on(true);
        // sub-frames 52 + k: down for k = 2..=9 (8 frames), up again at k = 10
        let mut f = vec![false; 2];
        f.extend([true; 8]);
        f.extend([false; 2]);
        feed(&mut t, &f);
        assert_eq!(t.done.len(), 1);
        let r = t.done[0];
        assert!((r.t_start - (frame_time(54) - 0.002)).abs() < 1e-9);
        assert!((r.t_end - (frame_time(61) + 0.002)).abs() < 1e-9);
    }

    #[test]
    fn a_stretch_runs_over_the_output_frames_and_a_short_one_is_dropped() {
        let mut t = KeyRunTracker::default();
        t.set_on(true);
        let mut f = vec![true; 2]; // 2 frames: below MIN_KEY_RUN_FRAMES
        f.extend([false; 2]);
        f.extend([true; 6]); // crosses an output frame border
        f.extend([false; 2]);
        feed(&mut t, &f);
        assert_eq!(t.done.len(), 1);
        assert!((t.done[0].t_end - t.done[0].t_start - 6.0 * 0.004).abs() < 1e-9);
    }

    #[test]
    fn it_is_off_by_default_and_an_open_stretch_waits_for_the_close() {
        let mut t = KeyRunTracker::default();
        feed(&mut t, &[true; 8]);
        assert!(t.done.is_empty() && t.open.is_none());
        t.set_on(true);
        feed(&mut t, &[true; 8]);
        assert!(t.done.is_empty() && t.open.is_some());
        t.close();
        assert_eq!(t.done.len(), 1);
    }
}

#[cfg(test)]
mod key_silence_tests {
    use super::*;

    #[test]
    fn the_last_key_down_sub_frame_of_an_output_frame_is_its_time() {
        // output frame 3 covers the feature frames 64..=67
        assert_eq!(
            last_key_down_time(3, &[-1.0, 1.0, -1.0, 0.5]),
            Some(frame_time(67))
        );
        assert_eq!(
            last_key_down_time(3, &[2.0, -1.0, -1.0, -1.0]),
            Some(frame_time(64))
        );
        assert_eq!(
            last_key_down_time(3, &[0.0, -0.5, -1.0, -1.0]),
            None,
            "a logit of 0 (p = 0.5) is key-up"
        );
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    use crate::model::Model;
    use cw_core::decoder::ChannelMemory;
    use std::path::PathBuf;

    fn tiny() -> Arc<Model> {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/model-tiny"
        ));
        Arc::new(Model::load(&dir).unwrap())
    }

    fn one_word() -> ChannelMemory {
        ChannelMemory {
            words: vec![(1.0, "SP9ABC".to_string())],
        }
    }

    /// T44.36: the searches of a decoder that is told so run on the calling thread; by default each has a thread of its own.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn search_here_moves_the_searches_to_the_calling_thread() {
        let mut d = NeuralDecoder::new(tiny()).with_context(Arc::new(cw_lang::NullScorer));
        assert!(!d.context.as_ref().unwrap().is_inline());
        d.search_here();
        assert!(d.context.as_ref().unwrap().is_inline());
        // without a context there is nothing to search
        NeuralDecoder::new(tiny()).search_here();
    }

    #[test]
    fn without_the_memory_the_decoder_has_none_and_ignores_a_set() {
        let mut d = NeuralDecoder::new(tiny());
        assert_eq!(d.take_memory(), None);
        d.set_memory(one_word());
        assert_eq!(d.take_memory(), None);
        // with a context but the memory off: still none
        let mut c = NeuralDecoder::new(tiny()).with_context(Arc::new(cw_lang::NullScorer));
        c.set_memory(one_word());
        assert_eq!(c.take_memory(), None);
    }

    #[test]
    fn with_the_memory_on_the_memory_is_handed_out_and_set_again() {
        let mut d = NeuralDecoder::new(tiny())
            .with_context(Arc::new(cw_lang::NullScorer))
            .with_memory(None, 0.0);
        assert_eq!(d.take_memory(), Some(ChannelMemory::default()));
        d.set_memory(one_word());
        assert_eq!(d.take_memory(), Some(one_word()));
    }
}
