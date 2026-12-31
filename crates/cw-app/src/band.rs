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
use std::collections::{BTreeMap, BTreeSet, VecDeque};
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
/// Of the rows that wait only so many, the newest, keep every bin of the spectrum: 2.6 MB at 384 kHz. A window that is drawn takes them long before.
const PENDING_BINS: usize = 40;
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
    /// The words of `text` that the program could not hear whole (`EngineEvent::WordCut`, T67.69), as byte ranges: without a beginning the first one of a
    /// decoder, without an end the last one of a decoder that was taken away inside it (a stronger station, a gap, the end of a segment). Both may stand
    /// in the middle of the text, as a track goes on in a new decoder. They are never callsigns.
    pub cut: Vec<std::ops::Range<usize>>,
    /// Those of [`TrackEntry::cut`] that have no beginning. The others lack only an end, and such a word is a callsign after all when the row has it
    /// whole before (T44.45).
    pub no_start: Vec<std::ops::Range<usize>>,
}

/// One character of the end of the text of a track.
struct TailChar {
    /// The time by which a revision finds it, seconds of the stream.
    t: f64,
    /// When it was sent as far as is known: the time of the second opinion when it gave one, else `t`.
    sent: f64,
    text: String,
    /// Its word has no end: the decoder was taken away while the station was sending it.
    no_end: bool,
    /// The space between the words of two decoders of a track: no revision takes it away or goes past it.
    border: bool,
}

impl TailChar {
    fn new(t: f64, text: String) -> Self {
        Self {
            t,
            sent: t,
            text,
            no_end: false,
            border: false,
        }
    }

    fn is_space(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// The first word of a decoder that began without its beginning: the times of its first and of its last letter so far.
struct CutWord {
    from: f64,
    to: f64,
    /// The decoder is still the one of the word, so another event of it moves `to`.
    open: bool,
}

/// The table of signals, built from the events of the decoder.
#[derive(Default)]
pub struct TrackTable {
    entries: BTreeMap<u32, TrackEntry>,
    limit: Option<usize>,
    /// The end of the text of each track, character by character with its time: what a revision or the finished text of a transmission
    /// replaces. The text of the entry ends with it.
    tails: BTreeMap<u32, Vec<TailChar>>,
    /// The cut first words of the decoders of each track.
    cuts: BTreeMap<u32, Vec<CutWord>>,
    /// The tracks that another decoder took and that gave no letter since.
    fresh: BTreeSet<u32>,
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
                    cut: Vec::new(),
                    no_start: Vec::new(),
                });
                // a track that was skipped or ended before is decoded now
                e.state = TrackState::Decoding;
                e.bb_hz = *bb_hz;
                e.rf_hz = *rf_hz;
                e.snr_db = *snr_db;
                self.next_decoder(*track);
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
                            let tail = self.tails.entry(t.track).or_default();
                            if !text.trim().is_empty() {
                                e.t_text = t.time_s;
                                // the decoder knows nothing of the text before it: a space keeps its first word off the last one there
                                if self.fresh.remove(&t.track) && !e.text.is_empty() {
                                    if !e.text.ends_with(' ') {
                                        let at = tail.last().map_or(e.t_first, |c| c.t);
                                        tail.push(TailChar::new(at, " ".to_string()));
                                        e.text.push(' ');
                                    }
                                    if let Some(space) = tail.last_mut() {
                                        space.border = true;
                                    }
                                }
                            }
                            e.text.push_str(&text);
                            cut_front(&mut e.text, KEEP_TEXT);
                            tail.push(TailChar::new(ch.time_s, text));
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
                        ctx_times,
                        ..
                    } => {
                        if let Some(e) = self.entries.get_mut(&t.track) {
                            let tail = self.tails.entry(t.track).or_default();
                            let spaced = raw_tokens.first() == Some(&SPACE);
                            let new = ctx_tokens
                                .iter()
                                .map(|&k| cw_core::token::token_str(k).unwrap_or("?").to_string());
                            revise_tail(e, tail, (*t_start, *t_end), spaced, new, ctx_times);
                        }
                    }
                    // the decoder is taken away inside its last word
                    EngineEvent::WordCut { start: false, .. } => {
                        if let Some(tail) = self.tails.get_mut(&t.track) {
                            end_is_missing(tail);
                        }
                    }
                    // said before the first letter of the word and after every one
                    EngineEvent::WordCut {
                        time_s,
                        start: true,
                        ..
                    } => {
                        let cuts = self.cuts.entry(t.track).or_default();
                        match cuts.last_mut().filter(|c| c.open) {
                            Some(c) => c.to = c.to.max(*time_s),
                            None => {
                                // what left the text is not looked for any more
                                let kept = self.tails.get(&t.track).and_then(|v| v.first());
                                cuts.retain(|c| kept.is_some_and(|k| c.to + EPS_S >= k.sent));
                                cuts.push(CutWord {
                                    from: *time_s,
                                    to: *time_s,
                                    open: true,
                                });
                            }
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
                            // nothing of this decoder comes after it: its last letters may be later than the time it says it ended
                            let span = (last.t_start, f64::INFINITY);
                            revise_tail(e, tail, span, false, new, &[]);
                        }
                    }
                }
                // the same track goes on in a new decoder, which is not said to be opened
                if *reason == CloseReason::Segment {
                    self.next_decoder(*track);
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
                    cut: Vec::new(),
                    no_start: Vec::new(),
                });
                if e.state != TrackState::Decoding {
                    e.state = TrackState::Skipped;
                }
            }
            LiveEvent::Gap { .. } | LiveEvent::Retune { .. } | LiveEvent::RttyInfo { .. } => {}
        }
        self.trim();
    }

    /// Another decoder takes `track`: the word that stands there is over, and its first letter begins another one.
    fn next_decoder(&mut self, track: u32) {
        self.ends.end_word(track);
        if let Some(c) = self.cuts.get_mut(&track).and_then(|v| v.last_mut()) {
            c.open = false;
        }
        self.fresh.insert(track);
    }

    /// Keeps [`KEEP_TRACKS`] entries: the ended ones, oldest first, go before the running ones.
    fn trim(&mut self) {
        while self.entries.len() > self.limit.unwrap_or(KEEP_TRACKS) {
            let victim = self
                .entries
                .values()
                .find(|e| !matches!(e.state, TrackState::Decoding))
                .or_else(|| self.entries.values().next())
                .map(|e| e.id);
            match victim {
                Some(id) => self.forget(id),
                None => break,
            }
        }
    }

    /// Takes a row away with everything the table keeps of its track.
    fn forget(&mut self, id: u32) {
        self.entries.remove(&id);
        self.tails.remove(&id);
        self.cuts.remove(&id);
        self.fresh.remove(&id);
        self.ends.forget(id);
    }

    /// `now` are the numbers of every signal the detector sees now, decoded or not ([`cw_iq::live::LiveBand::signals`]). The decoder tells
    /// once that a signal got no decoder and nothing when it vanishes, so a row without one whose signal is not in `now` goes; a row with
    /// text stays, as ended.
    pub fn seen(&mut self, now: &BTreeSet<u32>) {
        let gone: Vec<u32> = self
            .entries
            .values()
            .filter(|e| matches!(e.state, TrackState::Skipped | TrackState::Shed))
            .filter(|e| !now.contains(&e.id))
            .map(|e| e.id)
            .collect();
        for id in gone {
            match self.entries.get_mut(&id) {
                Some(e) if !e.text.trim().is_empty() => e.state = TrackState::Ended,
                _ => self.forget(id),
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
            let Some(tail) = self.tails.get(&e.id) else {
                continue;
            };
            let starts = self.cuts.get(&e.id).into_iter().flatten();
            e.no_start = starts.filter_map(|c| cut_range(&e.text, tail, c)).collect();
            e.cut = e.no_start.clone();
            e.cut.extend(endless(&e.text, tail));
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

/// Two times that are nearer than this are the same.
const EPS_S: f64 = 1e-6;

/// The characters of `tail` of the decoder that wrote at time `t`: the last one whose first letter is not later. The times of two decoders of a
/// track may overlap (the finished text of a segment begins before the last letter of the segment before it), so a time alone does not say
/// which characters it means. The spaces between the decoders belong to none.
fn decoder_of(tail: &[TailChar], t: f64) -> std::ops::Range<usize> {
    let mut end = tail.len();
    for (i, space) in tail.iter().enumerate().rev().filter(|(_, c)| c.border) {
        // (a decoder whose letters a revision took away began right after the space)
        let began = tail[i + 1..end]
            .iter()
            .find(|c| !c.is_space())
            .map_or(space.t + 2.0 * EPS_S, |c| c.t);
        if began <= t + EPS_S {
            return i + 1..end;
        }
        end = i;
    }
    0..end
}

/// Where the cut word `c` stands in `text`, which ends with `tail`: the first word from its first letter on, when it begins within the time of the cut
/// one. A revision that wrote another word there, or took it away, leaves nothing to mark.
fn cut_range(text: &str, tail: &[TailChar], c: &CutWord) -> Option<std::ops::Range<usize>> {
    let from = decoder_of(tail, c.from).start;
    let first = from
        + tail[from..]
            .iter()
            .position(|x| x.t >= c.from - EPS_S && !x.is_space())?;
    if tail[first].sent > c.to + EPS_S {
        return None;
    }
    let after: usize = tail[first..].iter().map(|x| x.text.len()).sum();
    // (the text can be cut inside the word: then its rest is the first word)
    let at = text.len().saturating_sub(after);
    let start = text.get(..at)?.rfind(' ').map_or(0, |i| i + 1);
    let end = text[at..].find(' ').map_or(text.len(), |i| at + i);
    (start < end).then_some(start..end)
}

/// The last word of `tail` has no end.
fn end_is_missing(tail: &mut [TailChar]) {
    let last = tail.iter_mut().rev().skip_while(|c| c.is_space());
    last.take_while(|c| !c.is_space())
        .for_each(|c| c.no_end = true);
}

/// The words of `text`, which ends with `tail`, that have no end.
fn endless(text: &str, tail: &[TailChar]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut after: usize = tail.iter().map(|x| x.text.len()).sum();
    for x in tail {
        let from = text.len().checked_sub(after);
        after -= x.text.len();
        // (the tail may be longer than the text: then its first characters stand nowhere)
        let Some(from) = from.filter(|_| x.no_end) else {
            continue;
        };
        let to = text.len() - after;
        match out.last_mut() {
            Some(word) if word.end == from => word.end = to,
            _ => out.push(from..to),
        }
    }
    out
}

/// The text of a revision in the end of the text of a track: the characters of `tail` from `t_start` to `t_end` are replaced by
/// `new`, each with the time of the character it replaces (the last one's when the text got longer, `t_start` when nothing stood
/// there); the characters before and after keep theirs. Only the characters of one decoder are replaced ([`decoder_of`] with `t_end`). A space in front that is no part of the revised text (`spaced` is false) stays: it is the
/// one of the long pause before, with the time of the first letter. An empty text takes the characters away. The text of `e` is what stood before
/// the tail and the new tail. `sent` are the times of the characters of `new` where the revision knows them. When the last word there had no end, the last
/// one of `new` has none. Nothing happens when the text of `e` and the tail do not end the same.
fn revise_tail(
    e: &mut TrackEntry,
    tail: &mut Vec<TailChar>,
    (t_start, t_end): (f64, f64),
    spaced: bool,
    new: impl Iterator<Item = String>,
    sent: &[f64],
) {
    let old: String = tail.iter().map(|c| c.text.as_str()).collect();
    // the text is cut from the front at [`KEEP_TEXT`] characters and the tail may be longer than that: then nothing stands before it
    let head = match e.text.strip_suffix(old.as_str()) {
        Some(head) => head,
        None if old.ends_with(e.text.as_str()) => "",
        None => return,
    };
    let own = decoder_of(tail, t_end);
    let mut first = own.start + tail[own.clone()].partition_point(|c| c.t < t_start - EPS_S);
    let last = own.start + tail[own].partition_point(|c| c.t <= t_end + EPS_S);
    if !spaced && first < last && tail[first].text == " " {
        first += 1;
    }
    let new: Vec<String> = new.collect();
    let old = &tail[first..last];
    // the finished text of a transmission is mostly the text that stands there: nothing new is known of its characters
    if old.iter().map(|c| &c.text).eq(new.iter()) && sent.is_empty() {
        return;
    }
    let times: Vec<f64> = old.iter().map(|c| c.t).collect();
    let fallback = times.last().copied().unwrap_or(t_start);
    let no_end = old.iter().any(|c| c.no_end);
    let mut new: Vec<TailChar> = new
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let t = times.get(i).copied().unwrap_or(fallback);
            let sent = sent.get(i).copied().unwrap_or(t);
            TailChar {
                sent,
                ..TailChar::new(t, text)
            }
        })
        .collect();
    if no_end {
        end_is_missing(&mut new);
    }
    tail.splice(first..last, new);
    let mut text = head.to_string();
    text.extend(tail.iter().map(|c| c.text.as_str()));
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
    /// Those of them before which sound is missing ([`AwayRows`]): the time of the row and for how long, seconds.
    pub breaks: VecDeque<(f64, f64)>,
    /// The lowest baseband frequency of a row (the middle of its first column), Hz, and the width of a column, Hz.
    pub geometry: (f64, f64),
    /// The table of signals, ready to show.
    pub tracks: Vec<TrackEntry>,
    /// Signals found since the start (decoded or not).
    pub found: u64,
    /// Seconds of the stream received.
    pub time_s: f64,
    /// The most decoders the settings ask for, and the number in force: less while the computer cannot keep up (both 0 before the first look).
    pub max_tracks: usize,
    /// See [`BandView::max_tracks`].
    pub budget: usize,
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
        model: Option<Arc<Model>>,
        max_tracks: usize,
        rtty: bool,
        device: Option<String>,
        context: Option<BandContext>,
    ) -> Result<BandRun, String> {
        let settings = rx.settings();
        let mut cfg = LiveConfig::new(settings.sample_rate, Some(settings.center_hz));
        let cores = cw_iq::capacity::local_cores();
        cfg.max_tracks = max_tracks.clamp(1, cw_iq::capacity::Budget::band(cores).max);
        cfg.hits_kept = Some(cw_iq::live::CONTINUOUS_HITS_KEPT);
        let workers = cw_iq::capacity::band_workers(cores);
        cfg.row_hz = ROW_HZ;
        cfg.row_bins = true;
        cfg.mean_s = cw_lang::cqplace::ROW_S;
        cfg.rtty_only = rtty;
        let source = match context {
            None => Source::Ready(Box::new(
                BandRunner::with_workers(rx, cfg, model, workers).map_err(|e| e.to_string())?,
            )),
            Some(context) => Source::Pending(Box::new(Pending {
                rx,
                cfg,
                model,
                context,
                workers,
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
    model: Option<Arc<Model>>,
    context: BandContext,
    workers: usize,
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
                workers,
            } = *p;
            cfg.context = match context {
                BandContext::Loaded(c) => c,
                BandContext::ToLoad(c) => TrackContext::load(*c).ok().map(Arc::new),
            };
            BandRunner::with_workers(rx, cfg, model, workers).map_err(|e| e.to_string())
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
    let max_tracks = runner.max_tracks();
    let mut table = TrackTable {
        limit: Some((2 * max_tracks).max(KEEP_TRACKS)),
        ..TrackTable::default()
    };
    let mut events: Vec<LiveEvent> = Vec::new();
    let mut audio: Vec<f32> = Vec::new();
    let mut carry: Vec<f32> = Vec::new();
    let mut playback: Option<Playback> = None;
    let mut volume = 0.5f32;
    let mut sound_error: Option<ListenError> = None;
    let mut listening: Option<f64> = None;
    // the frequency listened to that the band knows
    let mut told: Option<f64> = None;
    let mut last_status = Instant::now() - STATUS_EVERY;
    let mut overload_until: Option<Instant> = None;
    let mut geometry = runner.band().row_geometry();
    // the callsign readings of the tracks (the spot server of the window turns them into spots)
    let start_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let mut clock = StreamClock::new(start_unix);
    let mut tap =
        cw_spots::LiveReadings::with_max_channels(clock.clone(), (2 * max_tracks).max(KEEP_TRACKS));
    let pending_limit = PENDING_READINGS.max(max_tracks * 4);
    let mut pending: Vec<cw_spots::Reading> = Vec::new();
    let mut answers: Vec<cw_sdr::CommandAnswer> = Vec::new();
    runner.set_start(start_unix);
    if let Ok(mut v) = shared.lock() {
        v.now_unix = start_unix;
    }
    // the clock of the regulator, which lowers the number of decoders when the decoding falls behind
    let regulated = Instant::now();
    let mut away_rows = AwayRows::default();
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
        if let Some(wanted) = wanted_change(listening, &mut told) {
            runner.band_mut().set_wanted(wanted);
        }
        answers.extend(std::iter::from_fn(|| runner.receiver().take_answer()));
        let n = runner.pump(PUMP_FRAMES, &mut events);
        runner.regulate(regulated.elapsed().as_secs_f64());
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
        if pending.len() > pending_limit {
            let cut = pending.len() - pending_limit;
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
                    if let Some(away) = away_rows.row(r.t_s, &clock) {
                        v.breaks.push_back((r.t_s, away));
                        if v.breaks.len() > KEEP_ROWS {
                            v.breaks.pop_front();
                        }
                    }
                    v.rows.push_back(r);
                }
                while v.rows.len() > PENDING_ROWS {
                    v.rows.pop_front();
                }
                drop_old_bins(&mut v.rows);
                v.geometry = geometry;
                v.readings.append(&mut pending);
                if v.readings.len() > pending_limit {
                    let cut = v.readings.len() - pending_limit;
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
                    let signals = runner.band().signals();
                    table.seen(&signals.iter().map(|x| x.track).collect());
                    v.tracks = table.list();
                    v.found = runner.band().found_tracks();
                    v.time_s = runner.band().time_s();
                    (v.max_tracks, v.budget) = (runner.max_tracks(), runner.budget());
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

/// The station that is listened to keeps its decoder, or gets one ([`cw_iq::live::LiveBand::set_wanted`]): what the band is to be told
/// when `listening` is not what it was `told`; `None` while nothing changed.
fn wanted_change(listening: Option<f64>, told: &mut Option<f64>) -> Option<Vec<f64>> {
    (listening.map(f64::to_bits) != told.map(f64::to_bits)).then(|| {
        *told = listening;
        listening.into_iter().collect()
    })
}

/// A loss shorter than this draws no line in the picture, seconds.
const AWAY_LEAST_S: f64 = 1.0;

/// Finds the rows of the picture before which sound is missing: the receiver was away, or lost so much. The hours of the clock of the stream tell
/// how long it took from one row to the next; what a row takes by itself is the shortest step seen.
#[derive(Default)]
struct AwayRows {
    last: Option<f64>,
    step: Option<f64>,
}

impl AwayRows {
    /// How long sound is missing before the row at the second `t_s` of the stream, when that is [`AWAY_LEAST_S`] or more.
    fn row(&mut self, t_s: f64, clock: &StreamClock) -> Option<f64> {
        let last = self.last.replace(t_s)?;
        let sound = t_s - last;
        if sound <= 0.0 {
            return None;
        }
        let step = self.step.map_or(sound, |s| s.min(sound));
        self.step = Some(step);
        let away = clock.at(t_s) - clock.at(last) - step;
        (away >= AWAY_LEAST_S).then_some(away)
    }
}

/// Takes the bins from the rows that wait too long for the window ([`PENDING_BINS`]).
fn drop_old_bins(rows: &mut VecDeque<WaterRow>) {
    let old = rows.len().saturating_sub(PENDING_BINS);
    // (the ones before were done when they grew old)
    for r in rows.iter_mut().take(old).rev() {
        if r.bins.take().is_none() {
            break;
        }
    }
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

    /// T67.69d: nobody says that the next segment of a track is opened; the words of the two decoders are two words all the same.
    #[test]
    fn a_new_segment_begins_a_new_word() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        typed(1, "CQ DE SP9ABC", 10.0)
            .iter()
            .for_each(|e| t.apply(e));
        assert!(t.list()[0].word_open);
        let last = finished(1, 9.8, 13.4, "CQ DE SP9ABC");
        t.apply(&closed(1, CloseReason::Segment, vec![last]));
        assert!(!t.list()[0].word_open);
        assert_eq!(t.list()[0].text, "CQ DE SP9ABC");
        // the new decoder begins inside the next callsign: that is another word, and it has no beginning
        typed_cut(1, "9ABC SP9ABC", 14.0)
            .iter()
            .for_each(|e| t.apply(e));
        let last = finished(1, 13.8, 17.4, "9ABC SP9ABC");
        t.apply(&closed(1, CloseReason::Ended, vec![last]));
        let text = "CQ DE SP9ABC 9ABC SP9ABC";
        assert_eq!(cut_words(&t), (text.into(), vec!["9ABC".to_string()]));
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

    fn word_cut(track: u32, time_s: f64, start: bool) -> LiveEvent {
        LiveEvent::Engine(TrackEvent {
            track,
            time_s,
            event: EngineEvent::WordCut {
                channel: track,
                time_s,
                start,
            },
        })
    }

    /// [`typed`] of a decoder that began inside its first word: the engine says so before the first letter of the word and after every one.
    fn typed_cut(track: u32, text: &str, from_s: f64) -> Vec<LiveEvent> {
        let word = text.find(' ').unwrap_or(text.len());
        let mut out = vec![word_cut(track, from_s, true)];
        for (i, e) in typed(track, text, from_s).into_iter().enumerate() {
            out.push(e);
            if i < word {
                out.push(word_cut(track, from_s + 0.3 * i as f64, true));
            }
        }
        out
    }

    /// The text of the row of track 1 and the words of it that are cut.
    fn cut_words(t: &TrackTable) -> (String, Vec<String>) {
        let e = t.list().remove(0);
        let words = e.cut.iter().map(|c| e.text[c.clone()].to_string());
        (e.text.clone(), words.collect())
    }

    /// T67.69c: the row knows the first word of a decoder that has no beginning, at the start and after a segment; the text is the same as without it.
    #[test]
    fn a_row_knows_its_words_without_a_beginning() {
        let mut t = TrackTable::default();
        let mut plain = TrackTable::default();
        let mut feed = |t: &mut TrackTable, e: Vec<LiveEvent>| {
            for e in e {
                if !matches!(&e, LiveEvent::Engine(x) if matches!(x.event, EngineEvent::WordCut { .. }))
                {
                    plain.apply(&e);
                }
                t.apply(&e);
            }
            assert_eq!(t.list()[0].text, plain.list()[0].text);
        };
        feed(&mut t, vec![opened(1, 1_000.0, 20.0)]);
        feed(&mut t, typed_cut(1, "1ABC TEST K1ABC ", 10.0));
        let row = |text: &str, cut: &[&str]| {
            let cut: Vec<String> = cut.iter().map(|c| c.to_string()).collect();
            (text.to_string(), cut)
        };
        assert_eq!(cut_words(&t), row("1ABC TEST K1ABC ", &["1ABC"]));
        // the finished text of the segment, then a new decoder that begins inside a word
        let last = finished(1, 9.8, 14.6, "1ABC TEST K1ABC");
        feed(&mut t, vec![closed(1, CloseReason::Segment, vec![last])]);
        feed(&mut t, typed_cut(1, "9XYZ SP9XYZ", 30.0));
        let text = "1ABC TEST K1ABC 9XYZ SP9XYZ";
        assert_eq!(cut_words(&t), row(text, &["1ABC", "9XYZ"]));
        // a new decoder that begins between two words has no such word
        feed(&mut t, vec![opened(1, 1_000.0, 20.0)]);
        feed(&mut t, typed(1, "DL1ABC K", 50.0));
        assert_eq!(cut_words(&t).1, ["1ABC", "9XYZ"]);
        // what left the text is not marked any more
        feed(&mut t, typed(1, &" TEST".repeat(60), 60.0));
        assert_eq!(cut_words(&t).1, Vec::<String>::new());
    }

    /// T44.45 no. 13: a row is marked when the receiver was away or lost a second or more before it, not for a shorter loss.
    #[test]
    fn only_a_missing_second_or_more_marks_a_row() {
        let mut clock = StreamClock::new(1000.0);
        let mut rows = AwayRows::default();
        let steady: Vec<f64> = (0..20).map(|i| 0.1 * f64::from(i)).collect();
        assert!(steady.iter().all(|t| rows.row(*t, &clock).is_none()));
        // 0.8 s lost: the seconds of the stream jump
        assert_eq!(rows.row(2.8, &clock), None);
        let lost = rows.row(5.0, &clock).expect("2.1 s lost");
        assert!((lost - 2.1).abs() < 1e-6, "{lost}");
        // the receiver was away for 12 s: the stream stood, the clock went on
        clock.set(5.05, 1017.05);
        let away = rows.row(5.1, &clock).expect("away");
        assert!((away - 12.0).abs() < 1e-6, "{away}");
        assert_eq!(rows.row(5.2, &clock), None);
    }

    /// T44.45: a callsign that stood whole in the row keeps its colour when it is also the last word before a border or a pulled cable; a word
    /// that did not stand there before, and half a callsign, stay plain.
    #[test]
    fn a_whole_callsign_before_a_border_keeps_its_colour() {
        for reason in [CloseReason::Segment, CloseReason::Gap] {
            for (raw, want) in [
                ("K1ABC K1ABC", 2),
                ("K1ABC CQ K1ABC", 2),
                ("CQ K1ABC", 0),
                ("K1ABC K1AB", 1),
            ] {
                let mut t = TrackTable::default();
                t.apply(&opened(1, 1_000.0, 20.0));
                typed(1, raw, 10.0).iter().for_each(|e| t.apply(e));
                let end = 10.0 + 0.3 * raw.len() as f64;
                t.apply(&word_cut(1, end, false));
                t.apply(&closed(1, reason, vec![finished(1, 9.8, end, raw)]));
                let row = t.list().remove(0);
                assert_eq!(row.cut.len(), 1, "{raw}: the last word has no end");
                let calls = crate::band_ui::called_words(&row);
                assert_eq!(calls.len(), want, "{reason:?} {raw:?}: {calls:?}");
                // Ctrl+Shift+C copies what is coloured, never a piece
                let copied = crate::band_ui::newest_call_of(&row, "");
                assert_eq!(copied, calls.last().map(|c| c.1.clone()), "{raw}");
            }
        }
        // without its beginning a word stays plain, also when it stood there before
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        typed(1, "K1ABC ", 10.0).iter().for_each(|e| t.apply(e));
        t.apply(&closed(1, CloseReason::Segment, Vec::new()));
        typed_cut(1, "K1ABC", 15.0).iter().for_each(|e| t.apply(e));
        t.apply(&word_cut(1, 17.0, false));
        let row = t.list().remove(0);
        assert_eq!(crate::band_ui::called_words(&row).len(), 1, "{row:?}");
    }

    /// T67.69d: the row knows the last word of a decoder that was taken away inside it, also after the finished text and when the track goes on.
    #[test]
    fn a_row_knows_its_words_without_an_end() {
        let table = |raw: &str, is_cut: bool, reason: CloseReason, last: &str| {
            let mut t = TrackTable::default();
            t.apply(&opened(1, 1_000.0, 20.0));
            typed(1, raw, 10.0).iter().for_each(|e| t.apply(e));
            let end = 10.0 + 0.3 * raw.len() as f64;
            if is_cut {
                t.apply(&word_cut(1, end, false));
            }
            t.apply(&closed(1, reason, vec![finished(1, 9.8, end, last)]));
            t
        };
        let shed = CloseReason::Shed;
        let row = |t: &TrackTable, text: &str, cut: &[&str]| {
            let (was, words) = cut_words(t);
            assert_eq!(was.trim(), text);
            assert_eq!(words, cut, "{text}");
        };
        // the finished text is the one that stands there, a corrected one, a longer and a shorter one
        let raw = "TEST K1ABC K1A";
        row(&table(raw, true, shed, raw), raw, &["K1A"]);
        for last in ["TEST K1ABC K1AB", "E TEST K1ABC K1A", "TST K1ABC K1A"] {
            let word = last.rsplit(' ').next().unwrap();
            row(&table(raw, true, shed, last), last, &[word]);
        }
        // a space that the decoder read after the word
        row(
            &table("TEST K1A ", true, shed, "TEST K1A"),
            "TEST K1A",
            &["K1A"],
        );
        // a word that was over is whole
        row(
            &table("TEST K1ABC", false, shed, "TEST K1ABC"),
            "TEST K1ABC",
            &[],
        );
        // the track goes on in a new decoder, which begins inside the rest of the word
        let mut t = table(raw, true, CloseReason::Segment, raw);
        typed_cut(1, "BC K1ABC", 15.0)
            .iter()
            .for_each(|e| t.apply(e));
        row(&t, "TEST K1ABC K1A BC K1ABC", &["BC", "K1A"]);
        // what left the text is not marked any more
        let more = " TEST".repeat(KEEP_TEXT / 5);
        for e in typed(1, &more, 20.0) {
            t.apply(&e);
            let e = t.list().remove(0);
            let words = e.cut.iter().map(|c| &e.text[c.clone()]);
            assert!(words.into_iter().all(|w| "K1A BC".contains(w)), "{e:?}");
        }
        row(&t, more[1..].trim(), &[]);
    }

    /// T67.69d: the finished text of a segment begins before the last letter of the segment before it and ends before its own last one (the
    /// real decoder pads the one and flushes after the other). It takes the place of the characters of its own decoder, the space stays.
    #[test]
    fn the_finished_text_of_a_segment_leaves_the_words_of_the_segment_before_it() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        typed(1, "SP9ABC", 10.0).iter().for_each(|e| t.apply(e));
        let first = finished(1, 9.8, 11.5, "SP9ABC");
        t.apply(&closed(1, CloseReason::Segment, vec![first]));
        typed(1, "SP9ABT", 12.0).iter().for_each(|e| t.apply(e));
        // 11.0 is before the C (11.5) of the first segment, 13.3 before the T (13.5) of this one
        let second = finished(1, 11.0, 13.3, "SP9ABT");
        t.apply(&closed(1, CloseReason::Segment, vec![second]));
        assert_eq!(t.list()[0].text, "SP9ABC SP9ABT");
        // the same for a revision that reaches back, and for one of the older decoder that comes now
        typed(1, "K", 15.0).iter().for_each(|e| t.apply(e));
        t.apply(&revision(1, 11.0, 15.0, "R", true));
        assert_eq!(t.list()[0].text, "SP9ABC SP9ABT R");
        t.apply(&revision(1, 10.0, 11.5, "DL1ABC", true));
        assert_eq!(t.list()[0].text, "DL1ABC SP9ABT R");
        t.apply(&revision(1, 12.0, 13.5, "SP9ABC", true));
        assert_eq!(t.list()[0].text, "DL1ABC SP9ABC R");
        // a decoder whose letters a revision took away: its finished text stays behind the space
        t.apply(&revision(1, 15.0, 15.0, "", true));
        let third = finished(1, 14.0, 15.2, "TU");
        t.apply(&closed(1, CloseReason::Ended, vec![third]));
        assert_eq!(t.list()[0].text, "DL1ABC SP9ABC TU");
    }

    /// T67.69d: a space that the decoder wrote before it was taken away is the space between the two; no second one is added.
    #[test]
    fn a_space_at_the_end_of_a_segment_is_not_doubled() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        typed(1, "CQ ", 10.0).iter().for_each(|e| t.apply(e));
        t.apply(&closed(1, CloseReason::Segment, Vec::new()));
        typed(1, "DE", 12.0).iter().for_each(|e| t.apply(e));
        assert_eq!(t.list()[0].text, "CQ DE");
    }

    /// T67.69d: segments that end in silence or without any letter add nothing; the next letter is one word apart.
    #[test]
    fn segments_without_letters_add_no_space() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        t.apply(&closed(1, CloseReason::Segment, Vec::new()));
        typed(1, "CQ", 10.0).iter().for_each(|e| t.apply(e));
        t.tick(30.0);
        for _ in 0..3 {
            t.apply(&closed(1, CloseReason::Segment, Vec::new()));
            assert_eq!(t.list()[0].text, "CQ");
        }
        typed(1, "DE", 900.0).iter().for_each(|e| t.apply(e));
        assert_eq!(t.list()[0].text, "CQ DE");
    }

    /// T67.69d: a track that lost its decoder and gets another one; both words without an end are marked and stay two words.
    #[test]
    fn a_track_that_lost_its_decoder_goes_on_with_a_new_word() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 1_000.0, 20.0));
        typed(1, "CQ K1A", 10.0).iter().for_each(|e| t.apply(e));
        t.apply(&word_cut(1, 11.5, false));
        t.apply(&closed(1, CloseReason::Shed, Vec::new()));
        t.apply(&opened(1, 1_000.0, 20.0));
        // the second word is cut at both ends
        typed_cut(1, "BC", 20.0).iter().for_each(|e| t.apply(e));
        t.apply(&word_cut(1, 20.3, false));
        t.apply(&closed(1, CloseReason::Gap, Vec::new()));
        let (text, mut words) = cut_words(&t);
        assert_eq!(text, "CQ K1A BC");
        words.sort();
        words.dedup();
        assert_eq!(words, ["BC", "K1A"]);
    }

    /// T67.69d: a track that was dropped from the full table and whose number comes again begins with an empty row and no leftovers.
    #[test]
    fn a_number_that_comes_again_after_its_row_was_dropped_begins_empty() {
        let mut t = TrackTable::default();
        t.apply(&opened(1, 0.0, 20.0));
        typed_cut(1, "1AB", 10.0).iter().for_each(|e| t.apply(e));
        t.apply(&closed(1, CloseReason::Ended, Vec::new()));
        for id in 2..=1 + KEEP_TRACKS as u32 {
            t.apply(&opened(id, f64::from(id), 20.0));
            t.apply(&closed(id, CloseReason::Ended, Vec::new()));
        }
        assert!(t.list().iter().all(|e| e.id != 1));
        t.apply(&opened(1, 0.0, 20.0));
        typed(1, "CQ", 30.0).iter().for_each(|e| t.apply(e));
        let row = t.list().into_iter().find(|e| e.id == 1).unwrap();
        assert_eq!((row.text.as_str(), row.cut.len()), ("CQ", 0));
    }

    /// Whether the word of the row that ends at byte `end` of its text is marked.
    fn is_marked(e: &TrackEntry, end: usize) -> bool {
        let start = e.text[..end].rfind(' ').map_or(0, |i| i + 1);
        e.cut.iter().any(|c| c.start < end && start < c.end)
    }

    /// T67.69d, the real decoder: a station that sends its callsign all the time, in segments of 7 s. At every border of two segments a space
    /// stands between the words of the two decoders; the word before it is marked if and only if the decoder said it has no end, the word
    /// after it if and only if the decoder said it has no beginning. What the network reads inside a segment is not looked at.
    #[test]
    fn the_segments_of_a_station_leave_no_glued_and_no_unmarked_pieces() {
        use cw_sim::iq::{render_iq, IqScene, IqStation};
        let model = cw_iq::trackdec::load_model(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7"),
        )
        .unwrap();
        let rate = 48_000u32;
        let x = render_iq(&IqScene {
            seed: 3,
            sample_rate: rate,
            duration_s: 45.0,
            noise_dbfs: -45.0,
            stations: vec![IqStation {
                text: ["SP9ABC"; 22].join(" "),
                wpm: 26.0,
                offset_hz: 3_000.0,
                snr_db: 25.0,
                start_s: 1.0,
                repeat_gap_s: None,
                carrier: false,
            }],
        });
        let cfg = LiveConfig {
            segment_s: 7.0,
            ..LiveConfig::new(rate, Some(7_000_000.0))
        };
        let mut b = cw_iq::live::LiveBand::new(cfg, model).unwrap();
        let (mut table, mut out) = (TrackTable::default(), Vec::new());
        // what the decoder of this segment said, and the length of the row when the segment before it ended
        let (mut no_start, mut no_end, mut border) = (false, false, None::<usize>);
        let (mut borders, mut cut_ends, mut cut_starts) = (0, 0, 0);
        // the row up to the last border: no later event may change it
        let mut kept = String::new();
        for x in x.chunks(rate as usize / 10) {
            b.push(x, &mut out).unwrap();
            for e in out.drain(..) {
                table.apply(&e);
                let Some(r) = table.list().into_iter().next() else {
                    continue;
                };
                // (the text is shorter than what a row keeps, so a place in it stays)
                assert!(r.text.chars().count() < KEEP_TEXT);
                assert!(r.text.starts_with(&kept), "{kept:?}: {r:?}");
                match &e {
                    LiveEvent::Engine(t) => match &t.event {
                        EngineEvent::WordCut { start: true, .. } => no_start = true,
                        EngineEvent::WordCut { start: false, .. } => no_end = true,
                        EngineEvent::Char { ch, .. } if ch.token != SPACE => {
                            if let Some(end) = border.take() {
                                assert_eq!(r.text.as_bytes()[end], b' ', "{r:?}");
                                assert_eq!(is_marked(&r, r.text.len()), no_start, "{r:?}");
                                borders += 1;
                                kept = r.text[..=end].to_string();
                                cut_starts += usize::from(no_start);
                            }
                        }
                        _ => {}
                    },
                    LiveEvent::Closed {
                        reason: CloseReason::Segment,
                        ..
                    } => {
                        let end = r.text.trim_end().len();
                        assert_eq!(is_marked(&r, end), no_end, "{r:?}");
                        cut_ends += usize::from(no_end);
                        (no_start, no_end, border) = (false, false, Some(end));
                    }
                    _ => {}
                }
            }
        }
        b.finish(&mut out).unwrap();
        out.drain(..).for_each(|e| table.apply(&e));
        let r = table.list().remove(0);
        assert!(r.text.starts_with(&kept), "{kept:?}: {r:?}");
        assert!(borders >= 4, "{borders}");
        assert!(cut_ends >= 4 && cut_starts >= 4, "{cut_ends} {cut_starts}");
    }

    /// T67.69c: after a revision the word that stands in the place of the cut one is marked; when the cut word went away, the next one is not.
    #[test]
    fn a_revision_of_a_word_without_its_beginning_marks_no_other_word() {
        let table = |raw: &str, new: &str, sent: &[f64], last: Option<&str>| {
            let mut t = TrackTable::default();
            t.apply(&opened(1, 1_000.0, 20.0));
            typed_cut(1, raw, 10.0).iter().for_each(|e| t.apply(e));
            let end = 10.0 + 0.3 * raw.len() as f64;
            let mut e = revision(1, 10.0, end, new, !sent.is_empty());
            if let LiveEvent::Engine(TrackEvent {
                event: EngineEvent::Revision { ctx_times, .. },
                ..
            }) = &mut e
            {
                *ctx_times = sent.to_vec();
            }
            t.apply(&e);
            if let Some(x) = last {
                let tx = vec![finished(1, 9.8, end, x)];
                t.apply(&closed(1, CloseReason::Ended, tx));
            }
            assert_eq!(cut_words(&t).0, last.unwrap_or(new));
            cut_words(&t).1
        };
        // without times (the context) and with them (the second opinion)
        assert_eq!(table("1ABE TEST", "1ABC TEST", &[], None), ["1ABC"]);
        let times: Vec<f64> = (0..9).map(|i| 9.9 + 0.3 * f64::from(i)).collect();
        assert_eq!(table("1ABE TEST", "1ABC TEST", &times, None), ["1ABC"]);
        // the cut word is gone: the times say that the callsign is another word, also after the finished text
        let times = [10.6, 10.9, 11.2, 11.5, 11.8];
        for last in [None, Some("K1ABC")] {
            assert!(table("E K1ABC", "K1ABC", &times, last).is_empty());
        }
        // all of the stretch is gone
        assert!(table("1ABE", "", &[], None).is_empty());
    }

    /// T67.69c, the measurement of `docs/results/t6769-uciety-poczatek.md`: Starts in the middle of the traffic of ten simulated stations. A word of the
    /// table that looks like a callsign and that nobody sent is wrong. Run it with `-- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, about a minute"]
    fn starts_in_the_middle_of_the_traffic() {
        use crate::band_ui::called_words;
        use cw_sim::iq::{render_iq, IqScene, IqStation};
        let model = cw_iq::trackdec::load_model(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7"),
        )
        .unwrap();
        let rate = 48_000u32;
        let calls = [
            "DL1ABC", "SP9XYZ", "K1ABC", "OK2XYZ", "HA1ABC", "LZ1XYZ", "OM3XYZ", "S51ABC", "F5XYZ",
            "PA3ABC",
        ];
        let stations = calls.iter().enumerate().map(|(i, c)| IqStation {
            text: format!("{c} {c} TEST {c} 5NN {} TU {c}", 14 + i),
            wpm: 22.0 + 1.5 * i as f64,
            offset_hz: -18_000.0 + 4_000.0 * i as f64,
            snr_db: 22.0,
            start_s: 0.3 * i as f64,
            repeat_gap_s: Some(1.5),
            carrier: false,
        });
        let x = render_iq(&IqScene {
            seed: 6769,
            sample_rate: rate,
            duration_s: 140.0,
            noise_dbfs: -45.0,
            stations: stations.collect(),
        });
        let (mut rows, mut marked, mut before, mut after) = (0, 0, 0, 0);
        let (mut whole_marked, mut whole_lost, mut whole_seen) = (Vec::new(), 0, 0);
        for start in 0..16 {
            let from = ((20.0 + 5.37 * f64::from(start)) * f64::from(rate)) as usize;
            let cfg = LiveConfig::new(rate, Some(7_000_000.0));
            let mut b = cw_iq::live::LiveBand::new(cfg, model.clone()).unwrap();
            let (mut table, mut out) = (TrackTable::default(), Vec::new());
            for x in x[from..from + 25 * rate as usize].chunks(rate as usize / 10) {
                b.push(x, &mut out).unwrap();
                out.drain(..).for_each(|e| table.apply(&e));
            }
            // as the window sees it: the last word is still being sent
            table.tick(b.time_s());
            for e in table.list() {
                rows += 1;
                marked += e.cut.len();
                let old = TrackEntry {
                    cut: Vec::new(),
                    no_start: Vec::new(),
                    ..e.clone()
                };
                let (was, is) = (called_words(&old), called_words(&e));
                let wrong = |v: &[(usize, String)]| {
                    v.iter().filter(|w| !calls.contains(&w.1.as_str())).count()
                };
                before += wrong(&was);
                after += wrong(&is);
                for w in was.iter().filter(|w| calls.contains(&w.1.as_str())) {
                    whole_seen += 1;
                    if is.contains(w) {
                        continue;
                    }
                    if e.cut.iter().any(|c| c.start == w.0) {
                        whole_marked.push(format!("start {start}: {}", e.text));
                    } else {
                        whole_lost += 1;
                    }
                }
                for w in was.iter().filter(|w| !is.contains(w)) {
                    println!("start {start} plain now: {:?} in {}", w.1, e.text);
                }
                for w in is.iter().filter(|w| !calls.contains(&w.1.as_str())) {
                    println!("start {start} still coloured: {:?} in {}", w.1, e.text);
                }
            }
        }
        println!("rows {rows}, cut words {marked}");
        println!("coloured words nobody sent: before {before}, after {after}");
        println!("whole callsigns {whole_seen}, taken for cut {whole_marked:?}, lost otherwise {whole_lost}");
        assert_eq!(whole_lost, 0);
    }

    fn skipped(track: u32) -> LiveEvent {
        LiveEvent::Skipped {
            track,
            bb_hz: 100.0 * f64::from(track),
            snr_db: 10.0,
        }
    }

    /// T44.36: a row without a decoder goes when the detector does not see its signal any more; one with text stays as ended.
    #[test]
    fn a_row_without_a_decoder_goes_with_its_signal() {
        let mut t = TrackTable::default();
        // 1 and 2 were never decoded; 3 had text and lost its decoder; 4 and 5 are decoded and ended
        t.apply(&skipped(1));
        t.apply(&skipped(2));
        for id in [3, 4, 5] {
            t.apply(&opened(id, 100.0 * f64::from(id), 10.0));
            typed(id, "K1ABC", 1.0).iter().for_each(|e| t.apply(e));
        }
        t.apply(&closed(3, CloseReason::Shed, Vec::new()));
        t.apply(&closed(5, CloseReason::Ended, Vec::new()));
        let state = |t: &TrackTable| {
            let mut v: Vec<(u32, TrackState)> = t.list().iter().map(|e| (e.id, e.state)).collect();
            v.sort_by_key(|e| e.0);
            v
        };
        let before = state(&t);
        // all are still there
        t.seen(&BTreeSet::from([1, 2, 3, 4, 5]));
        assert_eq!(state(&t), before);
        t.seen(&BTreeSet::from([2]));
        assert_eq!(
            state(&t),
            [
                (2, TrackState::Skipped),
                (3, TrackState::Ended),
                (4, TrackState::Decoding),
                (5, TrackState::Ended),
            ]
        );
        assert_eq!(t.bb_of(1), None);
        assert!(t.list().iter().all(|e| e.id != 3 || e.text == "K1ABC"));
    }

    /// T44.36: with a budget of one decoder, the weaker of two stations has a row while it is sent and none some seconds after it ended.
    #[test]
    fn a_station_that_never_got_a_decoder_leaves_the_table_when_it_stops() {
        use cw_sim::iq::{render_iq, IqScene, IqStation};
        let model = cw_iq::trackdec::load_model(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7"),
        )
        .unwrap();
        let rate = 48_000u32;
        let station = |text: &str, offset_hz: f64, snr_db: f64, start_s: f64| IqStation {
            text: text.into(),
            wpm: 28.0,
            offset_hz,
            snr_db,
            start_s,
            repeat_gap_s: None,
            carrier: false,
        };
        // the weak one starts later and is over long before the end
        let x = render_iq(&IqScene {
            seed: 4436,
            sample_rate: rate,
            duration_s: 60.0,
            noise_dbfs: -45.0,
            stations: vec![
                station(&["SP9ABC"; 30].join(" "), 3_000.0, 28.0, 1.0),
                station("CQ DE DL1ABC", -5_000.0, 14.0, 6.0),
            ],
        });
        let cfg = LiveConfig {
            max_tracks: 1,
            ..LiveConfig::new(rate, Some(7_000_000.0))
        };
        let mut b = cw_iq::live::LiveBand::new(cfg, model).unwrap();
        let (mut table, mut out) = (TrackTable::default(), Vec::new());
        let weak = |t: &TrackTable| t.list().iter().filter(|e| e.bb_hz < 0.0).count();
        let mut had_row = false;
        for x in x.chunks(rate as usize / 4) {
            b.push(x, &mut out).unwrap();
            out.drain(..).for_each(|e| table.apply(&e));
            table.seen(&b.signals().iter().map(|s| s.track).collect());
            had_row |= weak(&table) > 0;
        }
        assert!(had_row, "the weak station had no row");
        assert_eq!(weak(&table), 0, "{:?}", table.list());
        assert_eq!(table.decoding(), 1);
    }

    /// T44.36: the band hears of what is listened to once, at every change, and of the end of the listening.
    #[test]
    fn the_band_is_told_what_is_listened_to() {
        let mut told = None;
        assert_eq!(wanted_change(None, &mut told), None);
        assert_eq!(wanted_change(Some(1_500.0), &mut told), Some(vec![1_500.0]));
        assert_eq!(wanted_change(Some(1_500.0), &mut told), None);
        assert_eq!(wanted_change(Some(-700.0), &mut told), Some(vec![-700.0]));
        assert_eq!(wanted_change(None, &mut told), Some(Vec::new()));
        assert_eq!(wanted_change(None, &mut told), None);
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
