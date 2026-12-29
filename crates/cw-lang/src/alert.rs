//! The "my callsign" alarm (T15.9): the logic around `OwnCallMatcher` that decides what the
//! window (and the web page) shows. Moved from `cw-app` in T18.4. Time comes in as arguments (stream time from the engine, "wall" seconds from
//! the UI clock); nothing here reads a clock.
//!
//! With a second opinion the callsign alarms a second time when only the final text has it ([`AlertCenter::final_text`], T67.16). The alarms of the first
//! reading stay as they are, at the same moment, and none is taken back.

use crate::calls::CallBook;
use crate::over::{OverTracker, OVER_GAP_S};
use crate::owncall::{OwnCallConfig, OwnCallHit, OwnCallKind, OwnCallMatcher};
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use std::collections::VecDeque;

/// The banner disappears after this many seconds (UI clock).
pub const BANNER_S: f64 = 10.0;
/// The channel marker on the waterfall keeps its colour for this long (UI clock).
pub const MARK_S: f64 = 10.0;
/// The history keeps this many alarms.
pub const HISTORY_MAX: usize = 20;
/// Highlights kept for the transcript (older ones refer to text that has long been trimmed).
pub const HIGHLIGHTS_MAX: usize = 200;
/// An exact alarm blinks twice during the first second of the banner.
pub const FLASH_S: f64 = 1.0;

/// The final text has an alarm of its own only when the first reading had no exact callsign this near on the channel, seconds of stream time.
pub const SECOND_NEAR_S: f64 = 8.0;

/// The exact hits of the first reading and the starts of its paragraphs that are remembered: a transmission is judged at most 70 s after its start.
const SEEN_MAX: usize = 256;

/// A quiet watched callsign (the DX callsign of the card) alarms again after this many seconds without being heard.
pub const QUIET_REARM_S: f64 = 120.0;

/// State of the matcher after the settings were applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertState {
    /// No callsign set: the feature is off.
    Off,
    /// Watching for the callsign.
    Active,
    /// The callsign has no callsign shape: the feature is off and the field is red.
    Invalid,
}

/// One alarm as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    /// How sure.
    pub kind: OwnCallKind,
    /// Channel id.
    pub channel: u32,
    /// Stream time of the first matching character.
    pub t_start: f64,
    /// Stream time of the last matching character.
    pub t_end: f64,
    /// Stream time of the start of the transmission the match is in: the time the text shows for its paragraph.
    /// The lists show that of the word ([`Alert::t_start`], T67.46a).
    pub t_para: f64,
    /// The word as decoded.
    pub heard: String,
    /// Frequency of the channel when the alarm came.
    pub freq_hz: f64,
    /// UTC of the alarm (Unix seconds) when the clock anchor is known.
    pub utc_unix_s: Option<f64>,
    /// UTC of the start of its transmission (Unix seconds) when the clock anchor is known.
    pub utc_para_unix_s: Option<f64>,
    /// The watched callsign the alarm is about; `None` for the operator's own callsign.
    pub watched: Option<String>,
    /// The callsign is a quiet one (the DX callsign of the card, PD-3): its words are underlined, not given the background of the
    /// own callsign.
    pub quiet: bool,
    /// Only the second opinion has the callsign there (T67.16).
    pub second: bool,
}

impl Alert {
    /// UTC of the first character of the match (Unix seconds) when the clock anchor is known: the time that the banner and the lists show.
    pub fn utc_word_unix_s(&self) -> Option<f64> {
        self.utc_unix_s.map(|end| end - (self.t_end - self.t_start))
    }
}

/// A part of the transcript to highlight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Highlight {
    /// Channel id.
    pub channel: u32,
    /// First stream time.
    pub t_start: f64,
    /// Last stream time.
    pub t_end: f64,
    /// Exact gets a background, the others an underline.
    pub kind: OwnCallKind,
}

/// A hit waiting for the UI to give it a clock.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingHit {
    /// The hit.
    pub hit: OwnCallHit,
    /// Frequency of its channel.
    pub freq_hz: f64,
    /// The watched callsign the hit is about; `None` for the operator's own callsign.
    pub watched: Option<String>,
    /// Stream time of the start of the transmission the hit is in: the time the text shows for its paragraph.
    pub t_para: f64,
    /// It is of the final text, and the first reading did not have it.
    pub second: bool,
}

/// An exact callsign that a text has, also one that raises no alarm (the operator's own over, a partner that is known).
#[derive(Clone, Debug)]
struct Exact {
    channel: u32,
    watched: Option<String>,
    t_start: f64,
    t_end: f64,
}

/// What reads one text of the channels, the first reading or the final one: the matchers and what they must know of the words around a hit.
#[derive(Clone, Debug, Default)]
struct Ear {
    matcher: Option<OwnCallMatcher>,
    /// Matchers of the watched callsigns (a list kept next to the own callsign, K4).
    watch: Vec<OwnCallMatcher>,
    pending: Vec<PendingHit>,
    /// The latest exact hits.
    exact: VecDeque<Exact>,
    /// Per channel: where the paragraph of the text begins (letters only; pauses and RTTY line breaks, `crate::over`).
    para: Vec<(u32, OverTracker)>,
    /// The latest starts of paragraphs with their channels, for [`AlertCenter::final_text`].
    starts: VecDeque<(u32, f64)>,
    /// Per channel: the last words (upper case, the word being typed excluded), to tell the operator's own overs.
    words: Vec<(u32, OverWords)>,
    /// Per channel: the stream time the operator's own `CQ ... <mycall>` was last sent (he runs on it), RU-11.
    own_run: Vec<(u32, f64)>,
    /// Hits of the own callsign that wait for the word after `DE` (PR-6): `<mycall> DE <partner>` is the partner's over in a
    /// ragchew and alarms once per partner, not at each of his overs.
    held: Vec<HeldHit>,
    /// Per channel: the station whose `<mycall> DE <partner>` has alarmed lately (the ragchew partner) and when.
    partners: Vec<(u32, String, f64)>,
}

/// A watched callsign that alarms once and then stays quiet while it goes on being heard, with the UI times at which it was last heard. The final text has
/// a time of its own: it must not silence the first reading.
#[derive(Clone, Debug, Default)]
struct Quiet {
    call: String,
    first: Option<f64>,
    second: Option<f64>,
}

impl Alert {
    /// Whether this is an exact alarm of the final text, and `other` one of the first reading for a similar callsign there: they are one call.
    fn corrects(&self, other: &Alert) -> bool {
        self.second
            && self.kind == OwnCallKind::Exact
            && other.kind != OwnCallKind::Exact
            && other.channel == self.channel
            && other.watched == self.watched
            && other.t_start - self.t_end <= SECOND_NEAR_S
            && self.t_start - other.t_end <= SECOND_NEAR_S
    }
}

/// The matcher and everything the alarm shows.
#[derive(Clone, Debug, Default)]
pub struct AlertCenter {
    /// Reads the characters as they come; its hits are the alarms.
    first: Ear,
    /// Reads the final text of the channels that have a second opinion.
    second: Ear,
    /// Watched callsigns that alarm once and then stay quiet while they go on being heard: the DX callsign of the card, which the
    /// DX station gives every ten seconds (PD-3).
    quiet: Vec<Quiet>,
    state: Option<AlertState>,
    near_on: bool,
    partial_on: bool,
    banner: Option<(Alert, f64)>,
    history: VecDeque<Alert>,
    /// The latest alarms for a similar callsign whose row in the history an exact one of the final text has.
    replaced: VecDeque<Alert>,
    /// The alarm that was registered last.
    latest: Option<Alert>,
    highlights: Vec<Highlight>,
    marks: Vec<(u32, f64)>,
    /// The strongest kind of the own-callsign alarms since the last [`AlertCenter::take_attention`].
    attention: Option<OwnCallKind>,
    /// The same for the watched callsigns: used only when no own-callsign alarm is waiting.
    attention_watch: Option<OwnCallKind>,
}

/// An own-callsign hit that waits for the words after it.
#[derive(Clone, Debug)]
struct HeldHit {
    hit: PendingHit,
    /// How many words of the channel had been finished when the hit was found.
    count: usize,
    /// The alarm is on its way already (no partner was known): the words after it only teach who the partner is.
    shown: bool,
}

/// A partner that sent `<mycall> DE <partner>` alarms again only after this long without being heard (stream seconds).
pub const PARTNER_QUIET_S: f64 = 900.0;
/// A held hit waits at most this long (stream seconds) for the words after it.
const HOLD_S: f64 = 6.0;

/// The operator is taken to run on a channel for this long (stream seconds) after his own CQ; in his run `TU <mycall>` is
/// his own over, not an alarm.
pub const OWN_RUN_S: f64 = 300.0;

/// The words of a channel as they came, to recognise an over of the operator's own (`CQ TEST <mycall>`, `… DE <mycall>`).
#[derive(Clone, Debug, Default)]
struct OverWords {
    done: VecDeque<String>,
    current: String,
    /// All words finished so far.
    count: usize,
}

impl OverWords {
    const KEPT: usize = 5;

    fn push(&mut self, ch: &DecodedChar) {
        if ch.token == cw_core::token::SPACE {
            self.end_word();
        } else {
            self.current
                .push_str(cw_core::token::token_str(ch.token).unwrap_or(""));
        }
    }

    fn end_word(&mut self) {
        if !self.current.is_empty() {
            self.count += 1;
            self.done.push_back(std::mem::take(&mut self.current));
            if self.done.len() > Self::KEPT {
                self.done.pop_front();
            }
        }
    }

    /// The hit word stands after `DE`, or after a `CQ` within the three words before it: the operator sends it. While he runs
    /// (`running`) it also stands after `TU`, `R` or `QSL` (`TU SP9XYZ TEST`, his over to the caller he just worked).
    fn own_over(&self, heard: &str, running: bool) -> bool {
        let mut before: Vec<&str> = self.done.iter().map(String::as_str).collect();
        if before.last().is_some_and(|w| *w == heard) {
            before.pop();
        }
        before.last().is_some_and(|w| *w == "DE")
            || before.iter().rev().take(3).any(|w| *w == "CQ")
            || (running
                && before
                    .last()
                    .is_some_and(|w| matches!(*w, "TU" | "R" | "QSL")))
    }

    /// The hit word follows `CQ` or `DE` (not just `TU`): the operator's run on the channel is on.
    fn starts_run(&self, heard: &str) -> bool {
        self.own_over(heard, false)
    }
}

/// The start of the transmission a channel is in now, `None` before its first character.
fn para_start(paras: &[(u32, OverTracker)], channel: u32) -> Option<f64> {
    paras
        .iter()
        .find(|p| p.0 == channel)
        .and_then(|p| p.1.paragraph_start())
}

/// Keeps the newest [`SEEN_MAX`].
fn keep_newest<T>(seen: &mut VecDeque<T>) {
    if seen.len() > SEEN_MAX {
        seen.pop_front();
    }
}

/// Remembers an exact hit; `watched`: of a watched callsign.
fn note_exact(seen: &mut VecDeque<Exact>, hit: Option<&OwnCallHit>, watched: Option<&str>) {
    if let Some(h) = hit.filter(|h| h.kind == OwnCallKind::Exact) {
        seen.push_back(Exact {
            channel: h.channel,
            watched: watched.map(str::to_string),
            t_start: h.t_start,
            t_end: h.t_end,
        });
        keep_newest(seen);
    }
}

impl Ear {
    /// A decoded character of a channel.
    fn on_char(&mut self, channel: u32, ch: &DecodedChar, freq_hz: f64) {
        if ch.is_word_cut() {
            let own = self.matcher.as_mut().map(|m| m.push(channel, ch));
            debug_assert!(own.flatten().is_none());
            for m in &mut self.watch {
                let _ = m.push(channel, ch);
            }
            if let Some(w) = self.words.iter_mut().find(|w| w.0 == channel) {
                w.1.current.clear();
            }
            return;
        }
        // the paragraph of the text: only letters count, a space stays with the earlier paragraph and an RTTY line break
        // starts the next one at its next letter (L8-a8); the rows of the text do the same, but do not cut a slow word (`RowTracker`)
        let is_space = ch.token == cw_core::token::SPACE;
        if self.para.iter().all(|p| p.0 != channel) {
            self.para.push((channel, OverTracker::new()));
        }
        if let Some((_, tracker)) = self.para.iter_mut().find(|p| p.0 == channel) {
            if !is_space {
                let at = tracker.advance(ch.time_s, ch.time_s);
                if at.new_paragraph {
                    self.starts.push_back((channel, at.paragraph_start));
                    keep_newest(&mut self.starts);
                }
            } else if ch.line_break {
                tracker.line_break(ch.time_s);
            }
        }
        if self.words.iter().all(|w| w.0 != channel) {
            self.words.push((channel, OverWords::default()));
        }
        let words = std::mem::take(&mut self.words);
        let mut own_run = std::mem::take(&mut self.own_run);
        let own_over = |hit: &OwnCallHit, own_run: &mut Vec<(u32, f64)>| {
            Self::is_own_over(&words, own_run, hit)
        };
        if let Some(m) = &mut self.matcher {
            let hit = m.push(channel, ch);
            note_exact(&mut self.exact, hit.as_ref(), None);
            if let Some(hit) = hit.filter(|h| !own_over(h, &mut own_run)) {
                // the word of the hit itself is finished by this very character or a later one: it is not one of the words after it
                let count = 1 + words
                    .iter()
                    .find(|w| w.0 == channel)
                    .map_or(0, |w| w.1.count);
                let t_para = para_start(&self.para, hit.channel).unwrap_or(hit.t_start);
                // only the first word of an over can be `<mycall> DE <partner>`: that one waits for the words after it
                let first = (hit.t_start - t_para).abs() < 1e-9;
                let p = PendingHit {
                    t_para,
                    hit,
                    freq_hz,
                    watched: None,
                    second: false,
                };
                if first {
                    // while a partner is known his next overs wait for the word after `DE`; the first call goes out at once
                    let known = self.partners.iter().any(|(c, _, seen)| {
                        *c == channel
                            && p.hit.t_start >= *seen
                            && p.hit.t_start - seen <= PARTNER_QUIET_S
                    });
                    if !known {
                        self.pending.push(p.clone());
                    }
                    self.held.push(HeldHit {
                        hit: p,
                        count,
                        shown: !known,
                    });
                } else {
                    self.pending.push(p);
                }
            }
        }
        for m in &mut self.watch {
            if let Some(hit) = m.push(channel, ch) {
                note_exact(&mut self.exact, Some(&hit), Some(m.call()));
                self.pending.push(PendingHit {
                    t_para: para_start(&self.para, hit.channel).unwrap_or(hit.t_start),
                    hit,
                    freq_hz,
                    watched: Some(m.call().to_string()),
                    second: false,
                });
            }
        }
        self.words = words;
        self.own_run = own_run;
        if let Some(w) = self.words.iter_mut().find(|w| w.0 == channel) {
            w.1.push(ch);
        }
        self.settle_held(channel, ch.time_s, false);
    }

    /// Decides the held hits of `channel`: `<mycall> DE <partner>` of a partner that alarmed lately is dropped, any other hit
    /// goes on once the words after it are known (or `HOLD_S` seconds have passed, or `flush` says the stream ended).
    fn settle_held(&mut self, channel: u32, now_s: f64, flush: bool) {
        let (done, count): (Vec<String>, usize) = self
            .words
            .iter()
            .find(|w| w.0 == channel)
            .map(|w| (w.1.done.iter().cloned().collect(), w.1.count))
            .unwrap_or_default();
        let mut i = 0;
        while i < self.held.len() {
            let h = &self.held[i];
            if h.hit.hit.channel != channel {
                i += 1;
                continue;
            }
            let after = count.saturating_sub(h.count);
            let word_at = |k: usize| done.len().checked_sub(after).and_then(|b| done.get(b + k));
            let de = word_at(0).is_some_and(|w| w == "DE");
            let decided =
                flush || now_s - h.hit.hit.t_end > HOLD_S || (after >= 1 && !de) || after >= 2;
            if !decided {
                i += 1;
                continue;
            }
            let held = self.held.remove(i);
            let t = held.hit.hit.t_end;
            let partner = if de { word_at(1).cloned() } else { None };
            if let Some(p) = partner {
                let known = self.partners.iter().position(|(c, q, seen)| {
                    *c == channel
                        && crate::sender::same_station(q, &p)
                        && t - seen <= PARTNER_QUIET_S
                });
                self.partners
                    .retain(|(c, q, _)| !(*c == channel && crate::sender::same_station(q, &p)));
                self.partners.push((channel, p, t));
                if known.is_some() {
                    continue;
                }
            }
            if !held.shown {
                self.pending.push(held.hit);
            }
        }
    }

    /// The hit is in an over the operator sends himself (after `DE`, or just after a `CQ`): no alarm for it (
    /// decision 2026-11-30, review loop 8).
    fn is_own_over(
        words: &[(u32, OverWords)],
        own_run: &mut Vec<(u32, f64)>,
        hit: &OwnCallHit,
    ) -> bool {
        let heard = hit.heard.to_uppercase();
        let Some(w) = words.iter().find(|w| w.0 == hit.channel) else {
            return false;
        };
        let running = own_run
            .iter()
            .any(|(c, t)| *c == hit.channel && hit.t_start - t <= OWN_RUN_S && hit.t_start >= *t);
        if w.1.starts_run(&heard) {
            // his CQ (or a call with DE): he runs on this channel from now on
            own_run.retain(|(c, _)| *c != hit.channel);
            own_run.push((hit.channel, hit.t_end));
            return true;
        }
        w.1.own_over(&heard, running)
    }

    /// Stream time advanced (a status event).
    fn on_tick(&mut self, now_s: f64, freq_of: impl Fn(u32) -> f64) {
        let channels: Vec<u32> = self.held.iter().map(|h| h.hit.hit.channel).collect();
        for c in channels {
            self.settle_held(c, now_s, false);
        }
        if let Some(m) = &mut self.matcher {
            if let Some(hit) = m
                .tick(now_s)
                .filter(|h| !Self::is_own_over(&self.words, &mut self.own_run, h))
            {
                let freq_hz = freq_of(hit.channel);
                self.pending.push(PendingHit {
                    t_para: para_start(&self.para, hit.channel).unwrap_or(hit.t_start),
                    hit,
                    freq_hz,
                    watched: None,
                    second: false,
                });
            }
        }
        for m in &mut self.watch {
            if let Some(hit) = m.tick(now_s) {
                let freq_hz = freq_of(hit.channel);
                self.pending.push(PendingHit {
                    t_para: para_start(&self.para, hit.channel).unwrap_or(hit.t_start),
                    hit,
                    freq_hz,
                    watched: Some(m.call().to_string()),
                    second: false,
                });
            }
        }
    }

    /// A channel was closed.
    fn on_closed(&mut self, channel: u32, freq_hz: f64) {
        self.settle_held(channel, f64::MAX, true);
        if let Some(m) = &mut self.matcher {
            if let Some(hit) = m
                .channel_closed(channel)
                .filter(|h| !Self::is_own_over(&self.words, &mut self.own_run, h))
            {
                self.pending.push(PendingHit {
                    t_para: para_start(&self.para, hit.channel).unwrap_or(hit.t_start),
                    hit,
                    freq_hz,
                    watched: None,
                    second: false,
                });
            }
        }
        for m in &mut self.watch {
            if let Some(hit) = m.channel_closed(channel) {
                self.pending.push(PendingHit {
                    t_para: para_start(&self.para, hit.channel).unwrap_or(hit.t_start),
                    hit,
                    freq_hz,
                    watched: Some(m.call().to_string()),
                    second: false,
                });
            }
        }
        // the channel is gone: its paragraph and its words are not looked up again (L8-a16)
        self.para.retain(|p| p.0 != channel);
        self.words.retain(|w| w.0 != channel);
    }

    /// Forgets what was heard; the callsigns stay.
    fn forget_heard(&mut self) {
        *self = Ear {
            matcher: self.matcher.take(),
            watch: std::mem::take(&mut self.watch),
            ..Ear::default()
        };
    }
}

impl AlertCenter {
    /// Creates the matcher for the settings; an empty callsign switches the feature off and an
    /// invalid one too (reported by the state). Replaces any earlier matcher, keeping history.
    pub fn configure(
        &mut self,
        my_call: &str,
        near_on: bool,
        partial_on: bool,
        book: Option<&CallBook>,
    ) -> AlertState {
        self.near_on = near_on;
        self.partial_on = partial_on;
        let call = my_call.trim();
        let (matcher, state) = if call.is_empty() {
            (None, AlertState::Off)
        } else {
            match OwnCallMatcher::new(OwnCallConfig::with_call(call), book) {
                Ok(m) => (Some(m), AlertState::Active),
                Err(_) => (None, AlertState::Invalid),
            }
        };
        self.second.matcher = matcher.clone();
        self.first.matcher = matcher;
        self.state = Some(state);
        state
    }

    /// Takes another callsign book (the work area has changed) for the own callsign and the watched ones; everything else stays.
    pub fn set_book(&mut self, book: Option<&CallBook>) {
        let watched = self.watched();
        if let Some(call) = self.first.matcher.as_ref().map(|m| m.call().to_string()) {
            self.configure(&call, self.near_on, self.partial_on, book);
        }
        self.configure_watch(&watched, book);
    }

    /// Sets the list of watched callsigns (an alarm like the one for the own callsign, with the
    /// same kinds); replaces the earlier list and keeps the history. Entries that are empty, are
    /// the own callsign, repeat or are not callsigns are left out; the invalid ones are returned
    /// (upper case) so the window can say so.
    pub fn configure_watch(&mut self, calls: &[String], book: Option<&CallBook>) -> Vec<String> {
        let own = self.first.matcher.as_ref().map(|m| m.call().to_string());
        let mut watch: Vec<OwnCallMatcher> = Vec::new();
        let mut invalid = Vec::new();
        for c in calls {
            let call = c.trim().to_uppercase();
            if call.is_empty()
                || own.as_deref() == Some(call.as_str())
                || watch.iter().any(|m| m.call() == call)
            {
                continue;
            }
            match OwnCallMatcher::new(OwnCallConfig::with_call(&call), book) {
                Ok(m) => watch.push(m),
                Err(_) => invalid.push(call),
            }
        }
        self.second.watch = watch.clone();
        self.first.watch = watch;
        invalid
    }

    /// Sets the watched callsigns that are quiet: they raise one alarm when they appear (or come back after [`QUIET_REARM_S`] of
    /// silence) and not at every identification, and their words in the text are underlined, not given the background of the own
    /// callsign (PD-3). A callsign that stays on the list keeps the time of its latest hit.
    pub fn set_quiet(&mut self, calls: &[String]) {
        let old = std::mem::take(&mut self.quiet);
        self.quiet = calls
            .iter()
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty())
            .map(|call| {
                let had = old.iter().find(|q| q.call == call).cloned();
                had.unwrap_or(Quiet {
                    call,
                    ..Quiet::default()
                })
            })
            .collect();
    }

    /// The watched callsigns that have a matcher.
    pub fn watched(&self) -> Vec<String> {
        let calls = self.first.watch.iter().map(|m| m.call().to_string());
        calls.collect()
    }

    /// The state set by the last [`AlertCenter::configure`] (off before the first).
    pub fn state(&self) -> AlertState {
        self.state.unwrap_or(AlertState::Off)
    }

    /// True when a matcher is watching.
    #[cfg(test)]
    pub fn active(&self) -> bool {
        self.first.matcher.is_some()
    }

    /// A decoded character of a channel.
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar, freq_hz: f64) {
        self.first.on_char(channel, ch, freq_hz);
    }

    /// The final text of `channel` since the last time; it is judged up to `t` (T67.16). It gives an alarm only for an exact callsign that the first
    /// reading did not have within [`SECOND_NEAR_S`], with the same exceptions as the first one.
    pub fn final_text(&mut self, channel: u32, t: f64, chars: &[DecodedChar], freq_hz: f64) {
        for ch in chars {
            self.second.on_char(channel, ch, freq_hz);
        }
        // no word of the transmission comes any more after a hit that waits for one; the silence of a long sign ends no word
        let ended = chars.last().is_some_and(|c| c.token == SPACE);
        let last = chars.iter().rev().find(|c| c.token != SPACE);
        let over = ended && last.is_some_and(|c| t - c.time_s >= OVER_GAP_S - 0.1);
        self.second.settle_held(channel, t, over);
        self.take_second();
    }

    /// The hits of the final text that are alarms.
    fn take_second(&mut self) {
        let first = &self.first;
        let new = std::mem::take(&mut self.second.pending).into_iter();
        let new = new.filter(|p| {
            let had = first.exact.iter().any(|e| {
                e.channel == p.hit.channel
                    && e.watched == p.watched
                    && p.hit.t_start - e.t_end <= SECOND_NEAR_S
                    && e.t_start - p.hit.t_end <= SECOND_NEAR_S
            });
            p.hit.kind == OwnCallKind::Exact && !had
        });
        let new: Vec<PendingHit> = new
            .map(|mut p| {
                // the paragraph is that of the text on the screen, also when its first letters were taken away
                let begins = |x: &&(u32, f64)| x.0 == p.hit.channel && x.1 <= p.hit.t_start + 1e-3;
                if let Some(x) = first.starts.iter().rev().find(begins) {
                    p.t_para = x.1;
                }
                p.second = true;
                p
            })
            .collect();
        self.first.pending.extend(new);
    }

    /// Stream time advanced (a status event).
    pub fn on_tick(&mut self, now_s: f64, freq_of: impl Fn(u32) -> f64) {
        self.first.on_tick(now_s, freq_of);
    }

    /// A channel was closed; its final text has come before.
    pub fn on_closed(&mut self, channel: u32, freq_hz: f64) {
        self.first.on_closed(channel, freq_hz);
        self.second.on_closed(channel, freq_hz);
        self.take_second();
    }

    /// Takes the hits found since the last call.
    pub fn take_pending(&mut self) -> Vec<PendingHit> {
        std::mem::take(&mut self.first.pending)
    }

    /// Registers a hit at UI time `now_s`. Returns true when it was accepted (its kind is
    /// enabled): it goes to the history and the transcript highlights, marks the channel on
    /// the waterfall and asks for the window's attention once; the banner is replaced only when
    /// there is none, or the new alarm is of the same or a stronger kind. An alarm of the final text never silences one of the first reading: that one comes
    /// as it would without a second opinion (T67.16).
    pub fn register(&mut self, p: PendingHit, utc_anchor: Option<f64>, now_s: f64) -> bool {
        let hit = p.hit;
        let watched = p.watched;
        let enabled = match hit.kind {
            OwnCallKind::Exact => true,
            OwnCallKind::Near => self.near_on,
            OwnCallKind::Partial => self.partial_on,
        };
        if !enabled {
            return false;
        }
        // a quiet callsign (the DX callsign of the card): one alarm when it appears, none while it goes on being heard; its words are
        // underlined and never given the background of the own callsign (PD-3)
        let quiet_slot = watched
            .as_ref()
            .and_then(|w| self.quiet.iter().position(|q| q.call == *w));
        let mut hl_kind = hit.kind;
        if let Some(i) = quiet_slot {
            hl_kind = OwnCallKind::Near;
            let q = &mut self.quiet[i];
            let (before, slot) = if p.second {
                ([q.first, q.second], &mut q.second)
            } else {
                ([q.first, None], &mut q.first)
            };
            *slot = Some(now_s);
            if before.iter().flatten().any(|t| now_s - t < QUIET_REARM_S) {
                self.highlights.push(Highlight {
                    channel: hit.channel,
                    t_start: hit.t_start,
                    t_end: hit.t_end,
                    kind: hl_kind,
                });
                if self.highlights.len() > HIGHLIGHTS_MAX {
                    self.highlights.remove(0);
                }
                return false;
            }
        }
        let alert = Alert {
            kind: hit.kind,
            channel: hit.channel,
            t_start: hit.t_start,
            t_end: hit.t_end,
            t_para: p.t_para,
            heard: hit.heard,
            freq_hz: p.freq_hz,
            utc_unix_s: utc_anchor.map(|a| a + hit.t_end),
            utc_para_unix_s: utc_anchor.map(|a| a + p.t_para),
            watched,
            quiet: quiet_slot.is_some(),
            second: p.second,
        };
        self.highlights.push(Highlight {
            channel: alert.channel,
            t_start: alert.t_start,
            t_end: alert.t_end,
            kind: hl_kind,
        });
        if self.highlights.len() > HIGHLIGHTS_MAX {
            self.highlights.remove(0);
        }
        // one row, one banner and one beep per transmission and kind (`SP9XYZ DE G3XYZ ... SP9XYZ DE G3XYZ` is one call, L8-d6); the
        // second hit is still highlighted in the text. One of the first reading takes the row of one of the final text. An exact one of that has the row of
        // the similar callsign that the first reading had there, whichever came first: it is one call
        let same = |h: &Alert| {
            h.channel == alert.channel
                && (h.t_para - alert.t_para).abs() < 1e-9
                && h.kind == alert.kind
                && h.watched == alert.watched
        };
        let mut rows = self.history.iter().chain(&self.replaced);
        if rows.any(|h| same(h) && (alert.second || !h.second)) {
            return false;
        }
        self.history.retain(|h| !same(h));
        let rows = std::mem::take(&mut self.history).into_iter();
        let (mut gone, rows): (VecDeque<Alert>, _) = rows.partition(|h| alert.corrects(h));
        self.history = rows;
        if self.history.iter().any(|h| h.corrects(&alert)) {
            gone.push_back(alert.clone());
        } else {
            self.history.push_front(alert.clone());
            self.history.truncate(HISTORY_MAX);
        }
        self.replaced.extend(gone);
        let old = self.replaced.len().saturating_sub(HISTORY_MAX);
        self.replaced.drain(..old);
        self.marks.retain(|(c, _)| *c != alert.channel);
        self.marks.push((alert.channel, now_s + MARK_S));
        // an alarm for the own callsign is never pushed out of the banner by a watched one
        let replace = match self.banner_at(now_s) {
            None => true,
            Some(old) => (alert.watched.is_none(), alert.kind) >= (old.watched.is_none(), old.kind),
        };
        if replace {
            self.banner = Some((alert.clone(), now_s));
        }
        let slot = if alert.watched.is_none() {
            &mut self.attention
        } else {
            &mut self.attention_watch
        };
        *slot = Some(slot.map_or(alert.kind, |k| k.max(alert.kind)));
        self.latest = Some(alert);
        true
    }

    /// The banner to show at UI time `now_s` (none after [`BANNER_S`] or after a click).
    pub fn banner_at(&self, now_s: f64) -> Option<&Alert> {
        self.banner
            .as_ref()
            .filter(|(_, shown)| now_s - shown < BANNER_S)
            .map(|(a, _)| a)
    }

    /// Seconds since the banner appeared, for the blink.
    pub fn banner_age(&self, now_s: f64) -> Option<f64> {
        self.banner.as_ref().map(|(_, shown)| now_s - shown)
    }

    /// Closes the banner (a click).
    pub fn dismiss_banner(&mut self) {
        self.banner = None;
    }

    /// The strongest kind of the alarms registered since the last call: the window asks for
    /// attention once per call, not every frame.
    /// An alarm for the own callsign takes precedence: a watched one asks only when there is none.
    pub fn take_attention(&mut self) -> Option<OwnCallKind> {
        let watched = self.attention_watch.take();
        self.attention.take().or(watched)
    }

    /// Forgets what was heard: the alarms and their marks, the words and overs of the channels, the quiet callsigns' last hits. The
    /// callsigns that are watched, the own callsign and the switches stay. For a recording that is played again (T43.4c): its alarms
    /// are not counted twice.
    pub fn forget_heard(&mut self) {
        self.first.forget_heard();
        self.second.forget_heard();
        self.banner = None;
        self.history.clear();
        self.replaced.clear();
        self.highlights.clear();
        self.marks.clear();
        self.attention = None;
        self.attention_watch = None;
        for q in &mut self.quiet {
            (q.first, q.second) = (None, None);
        }
    }

    /// The alarm of the last [`AlertCenter::register`] that said true. It is not always the first row of [`AlertCenter::history`]: a similar callsign of the
    /// first reading that comes after the exact one of the final text has no row (T67.16).
    pub fn latest(&self) -> Option<&Alert> {
        self.latest.as_ref()
    }

    /// The alarms, newest first.
    pub fn history(&self) -> impl Iterator<Item = &Alert> {
        self.history.iter()
    }

    /// The highlights for the transcript.
    pub fn highlights(&self) -> &[Highlight] {
        &self.highlights
    }

    /// True while the channel's waterfall marker has the alarm colour.
    pub fn channel_marked(&self, channel: u32, now_s: f64) -> bool {
        self.marks
            .iter()
            .any(|(c, until)| *c == channel && now_s < *until)
    }
}

/// Brightness (0 to 1) of the blink of an exact alarm `age_s` seconds after it appeared: two
/// pulses in the first [`FLASH_S`], then 0.
pub fn flash_level(age_s: f64) -> f64 {
    if !(0.0..FLASH_S).contains(&age_s) {
        return 0.0;
    }
    0.5 * (1.0 - (4.0 * std::f64::consts::PI * age_s).cos())
}

/// Whether a character that was heard at stream time `t` on `channel` lies in a highlight: the strongest kind of those.
pub fn highlight_for(highlights: &[Highlight], channel: u32, t: f64) -> Option<OwnCallKind> {
    const EPS: f64 = 1e-9;
    highlights
        .iter()
        .filter(|h| h.channel == channel)
        .filter(|h| t >= h.t_start - EPS && t <= h.t_end + EPS)
        .map(|h| h.kind)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn ch(c: &str, t: f64) -> DecodedChar {
        DecodedChar::new(encode(c).unwrap()[0], t, 0.9)
    }

    fn hit(kind: OwnCallKind, t0: f64, t1: f64) -> PendingHit {
        PendingHit {
            hit: OwnCallHit {
                kind,
                channel: 0,
                t_start: t0,
                t_end: t1,
                heard: "SP9XYZ".into(),
                cost: 0.0,
            },
            freq_hz: 612.0,
            watched: None,
            t_para: t0,
            second: false,
        }
    }

    fn center() -> AlertCenter {
        let mut c = AlertCenter::default();
        assert_eq!(c.configure("SP9XYZ", true, true, None), AlertState::Active);
        c
    }

    #[test]
    fn an_empty_or_invalid_callsign_means_no_matcher() {
        let mut c = AlertCenter::default();
        assert_eq!(c.state(), AlertState::Off);
        assert_eq!(c.configure("", true, true, None), AlertState::Off);
        assert!(!c.active());
        assert_eq!(c.configure("   ", true, true, None), AlertState::Off);
        assert_eq!(c.configure("HELLO", true, true, None), AlertState::Invalid);
        assert!(!c.active());
        // characters are ignored without a matcher
        c.on_char(0, &ch("S", 1.0), 600.0);
        assert!(c.take_pending().is_empty());
    }

    fn type_word(c: &mut AlertCenter, word: &str, t0: f64) {
        for (i, x) in word.chars().enumerate() {
            c.on_char(0, &ch(&x.to_string(), t0 + 0.1 * i as f64), 600.0);
        }
    }

    #[test]
    fn the_alarm_carries_the_start_of_its_transmission_for_the_lists() {
        // L7-B4: the callsign comes after other words of one transmission; a pause of more than the paragraph gap before them
        let mut c = center();
        type_word(&mut c, "CQ", 10.0);
        type_word(&mut c, "TEST", 11.0);
        type_word(&mut c, "SP9XYZ", 12.5);
        c.on_tick(30.0, |_| 600.0);
        let hits = c.take_pending();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].t_para - 10.0).abs() < 1e-9, "{:?}", hits[0]);
        assert!(hits[0].hit.t_start > 12.0);
        assert!(c.register(hits[0].clone(), Some(1000.0), 1.0));
        let a = c.history().next().expect("an alarm");
        assert!((a.t_para - 10.0).abs() < 1e-9);
        assert!((a.utc_para_unix_s.expect("utc") - 1010.0).abs() < 1e-9);
        // the lists show the time of the word itself, which comes later in the transmission
        assert!(a.t_start > a.t_para + 1.0);
        assert!((a.utc_word_unix_s().expect("utc") - 1000.0 - a.t_start).abs() < 1e-9);
        // a pause longer than the gap starts another transmission
        let mut c = center();
        type_word(&mut c, "CQ", 10.0);
        type_word(&mut c, "SP9XYZ", 20.0);
        c.on_tick(40.0, |_| 600.0);
        let hits = c.take_pending();
        assert!((hits[0].t_para - 20.0).abs() < 1e-9, "{:?}", hits[0]);
    }

    fn type_text(c: &mut AlertCenter, text: &str, t0: f64) {
        for (i, x) in text.chars().enumerate() {
            let tok = if x == ' ' {
                cw_core::token::SPACE
            } else {
                encode(&x.to_string()).unwrap()[0]
            };
            c.on_char(0, &DecodedChar::new(tok, t0 + 0.1 * i as f64, 0.9), 600.0);
        }
    }

    #[test]
    fn an_over_the_operator_sends_himself_gives_no_alarm() {
        // decision 2026-11-30: `CQ TEST <mycall>` and `<call> DE <mycall>` are the operator's own transmissions
        for own in [
            "CQ TEST SP9XYZ TEST ",
            "TU DE SP9XYZ ",
            "CQ CQ DE SP9XYZ SP9XYZ K ",
        ] {
            let mut c = center();
            type_text(&mut c, own, 10.0);
            c.on_tick(60.0, |_| 600.0);
            assert!(c.take_pending().is_empty(), "{own}");
        }
        // the callsign in the other station's over (a call to the operator) still gives one
        for other in ["SP9XYZ DE DL1ABC K ", "DL1ABC DE SP9XYZ K ", "TU SP9XYZ "] {
            let mut c = center();
            type_text(&mut c, other, 10.0);
            c.on_tick(60.0, |_| 600.0);
            let n = c.take_pending().len();
            assert_eq!(n, usize::from(other != "DL1ABC DE SP9XYZ K "), "{other}");
        }
    }

    #[test]
    fn in_his_own_run_tu_and_his_callsign_is_his_own_over() {
        // RU-11: `CQ TEST <mycall>` starts a run; `TU <mycall> TEST` to every caller after it is his own over, no alarm
        let mut c = center();
        type_text(&mut c, "CQ TEST SP9XYZ TEST ", 10.0);
        type_text(&mut c, "TU SP9XYZ TEST ", 40.0);
        type_text(&mut c, "R TU SP9XYZ TEST ", 70.0);
        c.on_tick(120.0, |_| 600.0);
        assert!(c.take_pending().is_empty(), "no alarm in his own run");
        // a station that calls him in the middle of his run still gives one
        let mut c = center();
        type_text(&mut c, "CQ TEST SP9XYZ TEST ", 10.0);
        type_text(&mut c, "SP9XYZ DE DL1ABC K ", 40.0);
        c.on_tick(80.0, |_| 600.0);
        assert_eq!(c.take_pending().len(), 1);
        // after the run is over (no CQ for five minutes) `TU SP9XYZ` is an alarm again
        let mut c = center();
        type_text(&mut c, "CQ TEST SP9XYZ TEST ", 10.0);
        type_text(&mut c, "TU SP9XYZ ", 10.0 + OWN_RUN_S + 60.0);
        c.on_tick(500.0, |_| 600.0);
        assert_eq!(c.take_pending().len(), 1);
    }

    #[test]
    fn a_ragchew_partner_alarms_once_not_at_each_of_his_overs() {
        // PR-6: `<mycall> DE <partner>` at the start of every over of the partner
        let mut c = center();
        type_text(&mut c, "SP9XYZ DE G3XYZ TNX FER CALL K ", 10.0);
        c.on_tick(20.0, |_| 600.0);
        assert_eq!(c.take_pending().len(), 1, "the first call alarms");
        for t0 in [60.0, 110.0, 160.0] {
            type_text(&mut c, "SP9XYZ DE G3XYZ R R NAME TOM K ", t0);
            c.on_tick(t0 + 10.0, |_| 600.0);
        }
        assert!(c.take_pending().is_empty(), "his later overs do not");
        // another station that calls in the middle of the QSO does
        type_text(&mut c, "SP9XYZ DE DL1ABC K ", 200.0);
        c.on_tick(210.0, |_| 600.0);
        assert_eq!(c.take_pending().len(), 1);
        // and so does the partner after a long silence
        type_text(
            &mut c,
            "SP9XYZ DE G3XYZ K ",
            200.0 + PARTNER_QUIET_S + 100.0,
        );
        c.on_tick(1300.0, |_| 600.0);
        assert_eq!(c.take_pending().len(), 1);
    }

    #[test]
    fn the_paragraph_of_an_alarm_follows_letters_and_rtty_line_breaks() {
        // L8-a8: a space inside a quiet break does not count as a character of the paragraph
        let mut c = center();
        type_text(&mut c, "R TNX ", 10.0);
        c.on_char(
            0,
            &DecodedChar::new(cw_core::token::SPACE, 12.0, 0.9),
            600.0,
        );
        type_text(&mut c, "SP9XYZ ", 14.5);
        c.on_tick(40.0, |_| 600.0);
        let hits = c.take_pending();
        assert!((hits[0].t_para - 14.5).abs() < 1e-9, "{:?}", hits[0]);
        // an RTTY line break starts the next paragraph at its next letter, whatever the pause
        let mut c = center();
        type_text(&mut c, "R TNX ", 10.0);
        c.on_char(0, &DecodedChar::line_break(10.8, 0.9), 600.0);
        type_text(&mut c, "SP9XYZ ", 11.0);
        c.on_tick(40.0, |_| 600.0);
        let hits = c.take_pending();
        assert!((hits[0].t_para - 11.0).abs() < 1e-9, "{:?}", hits[0]);
    }

    #[test]
    fn two_hits_in_one_transmission_are_one_row_and_one_beep() {
        // L8-d6
        let mut c = center();
        let mut p = hit(OwnCallKind::Exact, 10.0, 11.0);
        p.t_para = 9.0;
        assert!(c.register(p.clone(), None, 1.0));
        let mut again = hit(OwnCallKind::Exact, 14.0, 15.0);
        again.t_para = 9.0;
        assert!(
            !c.register(again, None, 2.0),
            "the same transmission and kind"
        );
        assert_eq!(c.history().count(), 1);
        assert_eq!(c.highlights().len(), 2, "both are marked in the text");
        let mut next = hit(OwnCallKind::Exact, 40.0, 41.0);
        next.t_para = 39.0;
        assert!(c.register(next, None, 3.0), "another transmission");
        assert_eq!(c.history().count(), 2);
    }

    #[test]
    fn a_watched_callsign_gives_an_alarm_that_names_it() {
        let mut c = center();
        let bad = c.configure_watch(
            &[
                "3y0j".into(),
                "  ".into(),
                "HELLO".into(),
                "3Y0J".into(),
                "SP9XYZ".into(),
            ],
            None,
        );
        assert_eq!(bad, ["HELLO"], "the invalid one is reported");
        assert_eq!(
            c.watched(),
            ["3Y0J"],
            "no empty entry, no repeat, not the own call"
        );
        type_word(&mut c, "3Y0J", 1.0);
        let pending = c.take_pending();
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].watched.as_deref(), Some("3Y0J"));
        assert_eq!(pending[0].hit.kind, OwnCallKind::Exact);
        assert!(c.register(pending[0].clone(), None, 5.0));
        let a = c.history().next().unwrap();
        assert_eq!(a.watched.as_deref(), Some("3Y0J"));
        // the own callsign still gives its own alarm, without a name
        type_word(&mut c, "SP9XYZ", 10.0);
        let own = c.take_pending();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].watched, None);
    }

    #[test]
    fn the_watch_list_follows_the_kinds_of_alarm_and_can_be_emptied() {
        let mut c = AlertCenter::default();
        // the list works without an own callsign
        assert_eq!(c.configure("", true, false, None), AlertState::Off);
        assert!(c.configure_watch(&["ZL7DX".into()], None).is_empty());
        type_word(&mut c, "ZL7DX", 1.0);
        let hits = c.take_pending();
        assert_eq!(hits.len(), 1);
        // a partial hit is not enabled: not registered
        let mut partial = hits[0].clone();
        partial.hit.kind = OwnCallKind::Partial;
        assert!(!c.register(partial, None, 1.0));
        assert!(c.configure_watch(&[], None).is_empty());
        assert!(c.watched().is_empty());
        type_word(&mut c, "ZL7DX", 20.0);
        assert!(c.take_pending().is_empty());
    }

    #[test]
    fn the_dx_callsign_of_the_card_alarms_once_and_is_underlined_not_given_the_own_background() {
        // PD-3: the DX station gives its callsign every ten seconds; the operator waits for his own
        let mut c = center();
        c.configure_watch(&["3Y0J".into()], None);
        c.set_quiet(&["3Y0J".into()]);
        let mut registered = Vec::new();
        for (i, t) in [10.0, 20.0, 30.0, 40.0].iter().enumerate() {
            type_word(&mut c, "3Y0J", *t);
            for p in c.take_pending() {
                registered.push(c.register(p, None, *t + 1.0));
            }
            let _ = i;
        }
        assert_eq!(
            registered,
            [true, false, false, false],
            "one alarm, not four"
        );
        assert_eq!(c.history().count(), 1);
        // every hit is underlined in the text, none has the background of the own callsign
        assert_eq!(c.highlights().len(), 4);
        assert!(c.highlights().iter().all(|h| h.kind == OwnCallKind::Near));
        // after two minutes of silence it alarms again
        type_word(&mut c, "3Y0J", 300.0);
        let p = c.take_pending().remove(0);
        assert!(c.register(p, None, 301.0));
        // a callsign of the list that is not quiet alarms every time, as before
        let mut d = center();
        d.configure_watch(&["ZL7DX".into()], None);
        let mut n = 0;
        for t in [10.0, 20.0, 30.0] {
            type_word(&mut d, "ZL7DX", t);
            for p in d.take_pending() {
                n += usize::from(d.register(p, None, t + 1.0));
            }
        }
        // (one row, one banner per transmission and kind: each word here is its own transmission)
        assert_eq!(n, 3);
        assert!(d.highlights().iter().all(|h| h.kind == OwnCallKind::Exact));
    }

    #[test]
    fn a_new_own_callsign_that_is_in_the_list_is_left_out_of_it_on_the_next_configure() {
        let mut c = center();
        c.configure_watch(&["DL1ABC".into()], None);
        assert_eq!(c.watched(), ["DL1ABC"]);
        assert_eq!(c.configure("DL1ABC", true, true, None), AlertState::Active);
        c.configure_watch(&["DL1ABC".into()], None);
        assert!(
            c.watched().is_empty(),
            "the own callsign is not watched twice"
        );
    }

    #[test]
    fn changing_the_callsign_makes_a_new_matcher() {
        let mut c = center();
        for (i, t) in "SP9XYZ".chars().enumerate() {
            c.on_char(0, &ch(&t.to_string(), 1.0 + 0.1 * i as f64), 600.0);
        }
        assert_eq!(c.take_pending().len(), 1);
        // the same text is not our call any more
        assert_eq!(c.configure("DL1ABC", true, true, None), AlertState::Active);
        for (i, t) in "SP9XYZ".chars().enumerate() {
            c.on_char(0, &ch(&t.to_string(), 20.0 + 0.1 * i as f64), 600.0);
        }
        assert!(c.take_pending().is_empty());
        for (i, t) in "DL1ABC".chars().enumerate() {
            c.on_char(0, &ch(&t.to_string(), 40.0 + 0.1 * i as f64), 600.0);
        }
        assert_eq!(c.take_pending().len(), 1);
    }

    #[test]
    fn a_stronger_alarm_replaces_the_banner_and_a_weaker_one_does_not() {
        let mut c = center();
        assert!(c.register(hit(OwnCallKind::Near, 1.0, 2.0), None, 100.0));
        assert_eq!(c.banner_at(100.5).unwrap().kind, OwnCallKind::Near);
        // exact replaces near
        assert!(c.register(hit(OwnCallKind::Exact, 3.0, 4.0), None, 101.0));
        assert_eq!(c.banner_at(101.5).unwrap().kind, OwnCallKind::Exact);
        // a partial one does not replace the exact one, but is in the history
        assert!(c.register(hit(OwnCallKind::Partial, 5.0, 6.0), None, 102.0));
        assert_eq!(c.banner_at(102.5).unwrap().kind, OwnCallKind::Exact);
        assert_eq!(c.history().count(), 3);
        assert_eq!(c.history().next().unwrap().kind, OwnCallKind::Partial);
        // an equal kind replaces (newer information)
        assert!(c.register(hit(OwnCallKind::Exact, 7.0, 8.0), None, 103.0));
        assert_eq!(c.banner_at(103.5).unwrap().t_start, 7.0);
    }

    fn watched_hit(kind: OwnCallKind, t0: f64, t1: f64) -> PendingHit {
        PendingHit {
            watched: Some("3Y0J".to_string()),
            ..hit(kind, t0, t1)
        }
    }

    #[test]
    fn an_own_callsign_alarm_is_never_pushed_out_by_a_watched_one() {
        let mut c = center();
        // own callsign, only near; then the watched call exactly: the banner stays with the own one
        assert!(c.register(hit(OwnCallKind::Near, 1.0, 2.0), None, 100.0));
        assert!(c.register(watched_hit(OwnCallKind::Exact, 3.0, 4.0), None, 101.0));
        let banner = c.banner_at(101.5).unwrap();
        assert!(
            banner.watched.is_none(),
            "the own callsign keeps the banner"
        );
        assert_eq!(banner.kind, OwnCallKind::Near);
        assert_eq!(
            c.history().count(),
            2,
            "the watched alarm is in the history"
        );
        // attention (and so the sound) is for the own callsign, in a batch with a watched Exact
        assert_eq!(c.take_attention(), Some(OwnCallKind::Near));
        assert_eq!(c.take_attention(), None);
        // a watched alarm asks when it is alone
        c.dismiss_banner();
        assert!(c.register(watched_hit(OwnCallKind::Partial, 5.0, 6.0), None, 102.0));
        assert_eq!(c.take_attention(), Some(OwnCallKind::Partial));
        // and the own callsign replaces a watched banner at once, of any kind
        assert!(c.register(hit(OwnCallKind::Partial, 7.0, 8.0), None, 102.5));
        assert!(c.banner_at(103.0).unwrap().watched.is_none());
        // a watched one replaces a watched one of the same or lesser kind only
        c.dismiss_banner();
        assert!(c.register(watched_hit(OwnCallKind::Exact, 9.0, 10.0), None, 104.0));
        assert!(c.register(watched_hit(OwnCallKind::Near, 11.0, 12.0), None, 105.0));
        assert_eq!(c.banner_at(105.5).unwrap().kind, OwnCallKind::Exact);
    }

    #[test]
    fn the_banner_expires_after_ten_seconds_of_the_given_clock() {
        let mut c = center();
        c.register(hit(OwnCallKind::Exact, 1.0, 2.0), None, 50.0);
        assert!(c.banner_at(59.9).is_some());
        assert!(c.banner_at(60.0).is_none());
        // after expiry any alarm shows
        c.register(hit(OwnCallKind::Partial, 30.0, 31.0), None, 70.0);
        assert_eq!(c.banner_at(70.5).unwrap().kind, OwnCallKind::Partial);
        c.dismiss_banner();
        assert!(c.banner_at(70.6).is_none());
        assert_eq!(c.history().count(), 2, "dismissing keeps the history");
    }

    #[test]
    fn disabled_kinds_are_not_registered() {
        let mut c = AlertCenter::default();
        c.configure("SP9XYZ", false, false, None);
        assert!(!c.register(hit(OwnCallKind::Near, 1.0, 2.0), None, 1.0));
        assert!(!c.register(hit(OwnCallKind::Partial, 1.0, 2.0), None, 1.0));
        assert!(c.register(hit(OwnCallKind::Exact, 1.0, 2.0), None, 1.0));
        assert_eq!(c.history().count(), 1);
        assert_eq!(c.highlights().len(), 1);
    }

    #[test]
    fn forgetting_what_was_heard_empties_the_alarms_and_keeps_the_settings() {
        let mut c = center();
        c.register(hit(OwnCallKind::Exact, 1.0, 2.0), None, 1.0);
        assert_eq!(c.history().count(), 1);
        c.forget_heard();
        assert_eq!(c.history().count(), 0);
        assert_eq!(c.take_attention(), None);
        // the own callsign is still watched: a new hit is an alarm
        c.register(hit(OwnCallKind::Exact, 5.0, 6.0), None, 5.0);
        assert_eq!(c.history().count(), 1);
    }

    #[test]
    fn history_is_limited_to_twenty_and_attention_is_taken_once() {
        let mut c = center();
        for i in 0..25 {
            c.register(
                hit(OwnCallKind::Near, f64::from(i), f64::from(i) + 0.5),
                None,
                f64::from(i),
            );
        }
        assert_eq!(c.history().count(), HISTORY_MAX);
        assert_eq!(c.history().next().unwrap().t_start, 24.0);
        assert_eq!(c.take_attention(), Some(OwnCallKind::Near));
        assert_eq!(c.take_attention(), None);
        c.register(hit(OwnCallKind::Near, 50.0, 51.0), None, 50.0);
        c.register(hit(OwnCallKind::Exact, 52.0, 53.0), None, 51.0);
        assert_eq!(
            c.take_attention(),
            Some(OwnCallKind::Exact),
            "the strongest of the batch"
        );
    }

    #[test]
    fn utc_comes_from_the_anchor() {
        let mut c = center();
        c.register(hit(OwnCallKind::Exact, 10.0, 12.0), Some(1_000_000.0), 1.0);
        assert_eq!(c.history().next().unwrap().utc_unix_s, Some(1_000_012.0));
        // another transmission (the same one would be one row, L8-d6)
        c.register(hit(OwnCallKind::Exact, 100.0, 102.0), None, 30.0);
        assert_eq!(c.history().next().unwrap().utc_unix_s, None);
    }

    #[test]
    fn highlights_cover_the_matching_characters_of_their_channel_only() {
        let mut c = center();
        c.register(hit(OwnCallKind::Exact, 10.0, 10.5), None, 1.0);
        let h = c.highlights();
        assert_eq!(highlight_for(h, 0, 10.0), Some(OwnCallKind::Exact));
        assert_eq!(highlight_for(h, 0, 10.5), Some(OwnCallKind::Exact));
        assert_eq!(highlight_for(h, 0, 10.6), None);
        assert_eq!(highlight_for(h, 0, 9.9), None);
        assert_eq!(highlight_for(h, 1, 10.2), None, "another channel");
        // the strongest kind wins where highlights overlap
        c.register(hit(OwnCallKind::Partial, 10.0, 10.2), None, 2.0);
        assert_eq!(
            highlight_for(c.highlights(), 0, 10.1),
            Some(OwnCallKind::Exact)
        );
    }

    #[test]
    fn the_channel_marker_lasts_ten_seconds() {
        let mut c = center();
        c.register(hit(OwnCallKind::Exact, 1.0, 2.0), None, 100.0);
        assert!(c.channel_marked(0, 105.0));
        assert!(!c.channel_marked(0, 110.5));
        assert!(!c.channel_marked(3, 105.0));
    }

    #[test]
    fn the_blink_has_two_pulses_in_the_first_second() {
        assert!(flash_level(0.0).abs() < 1e-9);
        assert!((flash_level(0.25) - 1.0).abs() < 1e-9);
        assert!(flash_level(0.5).abs() < 1e-9);
        assert!((flash_level(0.75) - 1.0).abs() < 1e-9);
        assert_eq!(flash_level(1.0), 0.0);
        assert_eq!(flash_level(-1.0), 0.0);
        assert_eq!(flash_level(5.0), 0.0);
    }

    #[test]
    fn pending_hits_wait_for_the_ui_clock() {
        let mut c = center();
        for (i, t) in "SP9XYZ".chars().enumerate() {
            c.on_char(2, &ch(&t.to_string(), 5.0 + 0.1 * i as f64), 640.0);
        }
        let p = c.take_pending();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].hit.channel, p[0].freq_hz), (2, 640.0));
        assert!(c.take_pending().is_empty());
        assert!(c.history().next().is_none(), "nothing registered yet");
    }

    /// The final text `text` of channel 0, its letters from `t0` on, judged when its transmission is over.
    fn judge(c: &mut AlertCenter, text: &str, t0: f64) -> Vec<PendingHit> {
        let letter = |(i, x): (usize, char)| match (x, t0 + 0.1 * i as f64) {
            (' ', t) => DecodedChar::new(SPACE, t, 1.0),
            (x, t) => ch(&x.to_string(), t),
        };
        let mut chars: Vec<DecodedChar> = text.chars().enumerate().map(letter).collect();
        let end = t0 + 0.1 * (chars.len() - 1) as f64;
        chars.push(DecodedChar::new(SPACE, end, 1.0));
        c.final_text(0, end + 1.5, &chars, 600.0);
        c.take_pending()
    }

    /// The first reading of a transmission of channel 0; its alarms.
    fn hear(c: &mut AlertCenter, text: &str, t0: f64) -> Vec<PendingHit> {
        type_text(c, text, t0);
        c.on_tick(t0 + 0.1 * text.len() as f64 + 7.0, |_| 600.0);
        c.take_pending()
    }

    #[test]
    fn a_callsign_that_only_the_final_text_has_alarms_a_second_time() {
        let mut c = center();
        assert!(hear(&mut c, "E SP9XYA", 10.0)
            .iter()
            .all(|p| p.hit.kind != OwnCallKind::Exact));
        let hits = judge(&mut c, "SP9XYZ", 10.2);
        assert_eq!(hits.len(), 1, "{hits:?}");
        let p = &hits[0];
        assert!(p.second && p.hit.kind == OwnCallKind::Exact && p.hit.heard == "SP9XYZ");
        // the paragraph is that of the text on the screen
        assert!((p.t_para - 10.0).abs() < 1e-9, "{p:?}");
        assert!(c.register(p.clone(), None, 1.0));
        assert!(c.history().next().is_some_and(|a| a.second));
        // a word of a watched callsign too
        assert!(c.configure_watch(&["DL1ABC".into()], None).is_empty());
        hear(&mut c, "R TU DL1ABO", 40.0);
        let hits = judge(&mut c, "R TU DL1ABC", 40.0);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].second && hits[0].watched.as_deref() == Some("DL1ABC"));
    }

    #[test]
    fn the_final_text_is_silent_where_the_first_reading_had_the_callsign_and_where_that_would_be() {
        let mut c = center();
        let first = hear(&mut c, "TEST SP9XYZ K", 10.0);
        assert!(first.len() == 1 && !first[0].second);
        assert!(judge(&mut c, "TEST SP9XYZ K", 10.0).is_empty());
        // the caller repeats it and the first reading has it only then
        hear(&mut c, "R SP9XYA", 60.0);
        assert_eq!(hear(&mut c, "R SP9XYZ", 64.0).len(), 1);
        assert!(judge(&mut c, "R SP9XYZ", 60.0).is_empty());
        // like the callsign or a part of it
        hear(&mut c, "TEST", 80.0);
        assert!(judge(&mut c, "TEST SP9XYA", 80.0).is_empty());
        assert!(judge(&mut c, "SP9XY", 90.0).is_empty());
        // the operator's own over, read right or not
        hear(&mut c, "CQ TEST SP9XYZ", 100.0);
        assert!(judge(&mut c, "CQ TEST SP9XYZ", 100.0).is_empty());
        hear(&mut c, "CQ TEST SP9XYA", 120.0);
        assert!(judge(&mut c, "CQ TEST SP9XYZ", 120.0).is_empty());
    }

    #[test]
    fn a_known_partner_and_a_transmission_that_has_alarmed_stay_silent_in_the_final_text_too() {
        let mut c = center();
        assert_eq!(hear(&mut c, "SP9XYZ DE DL1ABC K", 10.0).len(), 1);
        assert!(judge(&mut c, "SP9XYZ DE DL1ABC K", 10.0).is_empty());
        hear(&mut c, "SP9XYA DE DL1ABC K", 60.0);
        assert!(
            judge(&mut c, "SP9XYZ DE DL1ABC K", 60.0).is_empty(),
            "the partner"
        );
        hear(&mut c, "SP9XYA DE G3XYZ K", 90.0);
        assert_eq!(
            judge(&mut c, "SP9XYZ DE G3XYZ K", 90.0).len(),
            1,
            "another one"
        );
        // nothing after it, so nobody says who it is: it does not wait for the next transmission
        hear(&mut c, "SP9XYA", 120.0);
        assert_eq!(judge(&mut c, "SP9XYZ", 120.0).len(), 1);
        // the same transmission has alarmed 10 s before: marked in the text, no second row
        let long = |last: &str| format!("SP9XYZ {}{last}", "R R ".repeat(25));
        let mut c = center();
        let first = hear(&mut c, &long("SP9XYA"), 10.0);
        assert!(c.register(first[0].clone(), None, 1.0));
        let hits = judge(&mut c, &long("SP9XYZ"), 10.0);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(!c.register(hits[0].clone(), None, 20.0));
        assert_eq!((c.history().count(), c.highlights().len()), (1, 2));
    }

    #[test]
    fn an_alarm_of_the_final_text_does_not_silence_one_of_the_first_reading() {
        let mut c = center();
        // the caller sends his callsign twice within a paragraph; the first reading has it only at the second time, after the final text of the first one
        assert!(hear(&mut c, "E SPTTYZ", 2.0).is_empty());
        let second = judge(&mut c, "R SP9XYZ", 2.0).remove(0);
        assert!(c.register(second.clone(), None, 4.0));
        assert_eq!(c.take_attention(), Some(OwnCallKind::Exact));
        let first = hear(&mut c, "R SP9XYZ", 5.0).remove(0);
        assert!(!first.second && (first.t_para - second.t_para).abs() < 1e-9);
        assert!(c.register(first.clone(), None, 6.0), "as without it");
        assert_eq!(c.take_attention(), Some(OwnCallKind::Exact), "it beeps");
        // there is one row, that of the first reading, and nothing more comes for this transmission
        let rows = |c: &AlertCenter| c.history().map(|a| a.second).collect::<Vec<_>>();
        assert_eq!(rows(&c), [false]);
        assert!(c.banner_at(6.0).is_some_and(|a| !a.second));
        assert!(!c.register(second, None, 7.0) && !c.register(first, None, 8.0));
        assert_eq!((rows(&c), c.highlights().len()), (vec![false], 4));
        assert_eq!(c.take_attention(), None);
    }

    #[test]
    fn an_exact_callsign_of_the_final_text_takes_the_row_of_the_similar_one_it_corrects() {
        let mut c = center();
        hear(&mut c, "TEST SP9XXZ", 10.0);
        let near = hit(OwnCallKind::Near, 10.5, 11.0);
        assert!(c.register(near.clone(), None, 12.0));
        // another call long before stays
        assert!(c.register(hit(OwnCallKind::Near, -60.0, -59.0), None, 12.0));
        let exact = judge(&mut c, "TEST SP9XYZ", 10.0).remove(0);
        assert_eq!(exact.hit.kind, OwnCallKind::Exact);
        assert!(c.register(exact, None, 14.0));
        let rows = |c: &AlertCenter| c.history().map(|a| a.kind).collect::<Vec<_>>();
        assert_eq!(rows(&c), [OwnCallKind::Exact, OwnCallKind::Near]);
        // the similar one has beeped: once more in its transmission is no second alarm
        assert!(!c.register(near.clone(), None, 15.0));
        assert_eq!(rows(&c).len(), 2);
        c.forget_heard();
        assert!(c.register(near, None, 16.0));
    }

    #[test]
    fn a_similar_callsign_that_comes_after_the_exact_one_of_the_final_text_beeps_and_gets_no_row() {
        let mut c = center();
        hear(&mut c, "TEST SP9XXZ", 10.0);
        let exact = judge(&mut c, "TEST SP9XYZ", 10.0).remove(0);
        assert!(c.register(exact, None, 14.0));
        assert_eq!(c.take_attention(), Some(OwnCallKind::Exact));
        // the last word of a transmission is told after a silence: it comes as it would without a second opinion
        let near = hit(OwnCallKind::Near, 10.5, 11.0);
        assert!(c.register(near.clone(), None, 14.5));
        assert_eq!(c.take_attention(), Some(OwnCallKind::Near));
        // who tells of it (the session log, the page) gets the similar one, not the row that stands first
        assert_eq!(c.latest().map(|a| a.kind), Some(OwnCallKind::Near));
        let rows = |c: &AlertCenter| c.history().map(|a| a.kind).collect::<Vec<_>>();
        assert_eq!(rows(&c), [OwnCallKind::Exact]);
        assert_eq!(c.banner_at(15.0).map(|a| a.kind), Some(OwnCallKind::Exact));
        assert!(!c.register(near, None, 15.0), "once");
        // that of another call, of another channel and of a watched callsign have their own
        let mut channel = hit(OwnCallKind::Near, 10.5, 11.0);
        channel.hit.channel = 7;
        let mut watched = hit(OwnCallKind::Near, 10.5, 11.0);
        watched.watched = Some("SP9XYA".into());
        let later = hit(OwnCallKind::Partial, 40.0, 41.0);
        for (n, p) in [channel, watched, later].into_iter().enumerate() {
            assert!(c.register(p, None, 16.0));
            assert_eq!(rows(&c).len(), n + 2);
        }
    }

    #[test]
    fn a_quiet_callsign_of_the_final_text_does_not_keep_the_first_reading_quiet() {
        let mut c = center();
        c.configure_watch(&["3Y0J".into()], None);
        c.set_quiet(&["3Y0J".into()]);
        hear(&mut c, "TU 3YTTJ", 10.0);
        let second = judge(&mut c, "TU 3Y0J", 10.0).remove(0);
        assert!(second.second && c.register(second.clone(), None, 12.0));
        // the next transmissions: the first reading has the callsign, and alarms once
        let mut first = Vec::new();
        for t in [20.0, 30.0] {
            for p in hear(&mut c, "TU 3Y0J", t) {
                first.push(c.register(p, None, t + 1.0));
            }
        }
        assert_eq!(first, [true, false]);
        // the final text is quiet while either of them hears it, and alarms again two minutes after that
        let at = |t0: f64| PendingHit {
            t_para: t0,
            ..second.clone()
        };
        assert!(!c.register(at(100.0), None, 140.0));
        assert!(!c.register(at(200.0), None, 250.0));
        assert!(c.register(at(400.0), None, 371.0));
        // the settings are applied again: the times stay
        c.set_quiet(&["3y0j ".into(), "DL1ABC".into()]);
        assert!(!c.register(at(500.0), None, 372.0));
        c.forget_heard();
        assert!(c.register(at(600.0), None, 373.0));
    }

    #[test]
    fn the_first_alarms_are_the_same_with_and_without_a_second_opinion() {
        let texts = [
            "CQ TEST SP9XYZ",
            "SP9XYZ DE DL1ABC",
            "SP9XYA 5NN",
            "TU SP9XYZ",
            "SP9X",
        ];
        let run = |second: bool| {
            let mut c = center();
            let mut all = Vec::new();
            for (i, text) in texts.iter().enumerate() {
                let t0 = 20.0 * i as f64;
                all.push(hear(&mut c, text, t0));
                if second {
                    judge(&mut c, "R SP9XYZ DE G3XYZ", t0);
                }
            }
            c.on_closed(0, 600.0);
            all
        };
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn another_book_takes_the_place_of_the_first_for_the_own_and_the_watched_callsigns() {
        let near = |c: &mut AlertCenter| {
            // one letter off both callsigns: another station when the book knows it
            type_text(c, "SP9XYA ", 1.0);
            type_text(c, "K1ABD ", 20.0);
            c.take_pending().len()
        };
        let book = |calls: &[&str]| CallBook::from_calls(calls.iter().map(|c| c.to_string()));
        let one = || {
            let mut c = AlertCenter::default();
            c.configure("SP9XYZ", true, true, Some(&book(&["W1AW"])));
            c.configure_watch(&["K1ABC".into()], Some(&book(&["W1AW"])));
            c
        };
        assert!(near(&mut one()) > 0);
        let mut c = one();
        c.set_book(Some(&book(&["W1AW", "SP9XYA", "K1ABD"])));
        assert_eq!((c.watched(), near(&mut c)), (vec!["K1ABC".into()], 0));
        // without an own callsign there is none afterwards either
        let mut c = AlertCenter::default();
        c.set_book(None);
        assert_eq!(c.state(), AlertState::Off);
    }
}
