//! Readings from decoded characters as they arrive (T41.2c, D3 variant a): the live counterpart of
//! `readings_of` in `cw-wide`. Characters of a channel are cut into transmissions by the rule of
//! `annotate` (a gap of more than [`TX_GAP_S`] between non-space characters ends one; one of fewer
//! than [`TX_MIN_CHARS`] non-space characters is no transmission); each transmission goes through a
//! fresh [`CallTracker`] without a callsign book, so a book or the language model never decides what
//! a spot says. The input is engine-agnostic: the caller passes characters with the channel's
//! frequency, SNR and speed at that moment. Memory is bounded.
//!
//! The text of a channel with a second opinion waits for it (T67.16): its raw characters only say what the frequency, the SNR and the speed were then,
//! and the characters of the final text ([`LiveReadings::final_text`]) take that over.

use crate::merge::{call_follows_cq, Reading};
use cw_core::decoder::DecodedChar;
use cw_core::token::{decode, SPACE};
use cw_engine::utc::StreamClock;
use cw_lang::calltracker::{CallTracker, TrackerConfig};
use std::collections::{BTreeMap, VecDeque};

/// A gap longer than this many seconds between two characters ends the transmission (the same
/// value as `ANN_GAP_S` in `cw-engine`; `cw-cli` checks that they stay equal).
pub const TX_GAP_S: f64 = 2.0;
/// A transmission needs at least this many non-space characters (`ANN_MIN_CHARS`).
pub const TX_MIN_CHARS: usize = 3;
/// Characters kept per channel before the transmission is closed early.
pub const MAX_TX_CHARS: usize = 4_000;
/// Channels tracked at once by default (the one idle longest is closed first).
pub const MAX_CHANNELS: usize = 64;

struct Char {
    ch: DecodedChar,
    rf_hz: f64,
    wpm: Option<f32>,
}

/// Slack of the times of the final text against those of the raw one, seconds: a character that was added before the first one stands a little before it.
const SLACK_S: f64 = 1e-4;

/// Slack of the time up to which a text is judged, seconds: a character right after it is not judged yet.
const EDGE_S: f64 = 1e-6;

/// Where and when a raw character was sent whose final text is still to come.
#[derive(Clone, Copy)]
struct Place {
    t: f64,
    /// It is a letter, no space.
    letter: bool,
    rf_hz: f64,
    snr_db: Option<f32>,
    wpm: Option<f32>,
}

/// The raw characters of a channel that wait for the second opinion, the oldest first.
#[derive(Default)]
struct Waiting {
    /// The spaces too: a letter that the second opinion adds often stands in the place of one.
    places: VecDeque<Place>,
    /// That of the last character of the final text that counts, and whether that was a space: a space may have no other place.
    last: Option<(Place, bool)>,
}

impl Waiting {
    /// When the oldest letter that waits was sent.
    fn letter_s(&self) -> Option<f64> {
        self.places.iter().find(|p| p.letter).map(|p| p.t)
    }
}

#[derive(Default)]
struct Chan {
    chars: Vec<Char>,
    marks: usize,
    last_mark_s: f64,
    snr_db: Option<f32>,
    rtty: bool,
}

/// Turns characters into callsign readings, one transmission at a time.
pub struct LiveReadings {
    clock: StreamClock,
    max_channels: usize,
    chans: BTreeMap<u32, Chan>,
    /// The channels with a second opinion.
    waiting: BTreeMap<u32, Waiting>,
}

impl LiveReadings {
    /// `clock` is the clock of the stream, or the Unix time of stream time 0 (0 for a file without a clock).
    pub fn new(clock: impl Into<StreamClock>) -> Self {
        Self::with_max_channels(clock, MAX_CHANNELS)
    }

    /// Like [`LiveReadings::new`] for a source with more channels than [`MAX_CHANNELS`] (a skimmer: one channel per decoder).
    /// A limit of 0 is taken as 1.
    pub fn with_max_channels(clock: impl Into<StreamClock>, max_channels: usize) -> Self {
        Self {
            clock: clock.into(),
            max_channels: max_channels.max(1),
            chans: BTreeMap::new(),
            waiting: BTreeMap::new(),
        }
    }

    /// The clock of the same stream knows more now: the receiver came back after an outage (T44.41). Nothing open is forgotten.
    pub fn set_clock(&mut self, clock: StreamClock) {
        self.clock = clock;
    }

    /// One decoded character of `channel` (`ch.time_s` is stream time) with the channel's
    /// radio frequency, track SNR and speed now. Returns the readings of a transmission this
    /// character did not belong to (it came after a gap), if any. One of a channel with a second opinion waits for [`LiveReadings::final_text`].
    pub fn push_char(
        &mut self,
        channel: u32,
        ch: &DecodedChar,
        rf_hz: f64,
        snr_db: Option<f32>,
        wpm: Option<f32>,
    ) -> Vec<Reading> {
        let place = Place {
            t: ch.time_s,
            letter: ch.token != SPACE,
            rf_hz,
            snr_db,
            wpm,
        };
        let Some(w) = self.waiting.get_mut(&channel) else {
            return self.take(channel, ch, &place);
        };
        w.places.push_back(place);
        if w.places.len() > MAX_TX_CHARS {
            w.places.pop_front();
        }
        Vec::new()
    }

    /// The program ended the reading of `channel` in the middle of a word (`EngineEvent::WordCut`): that word is no callsign.
    /// (With a second opinion the final text says it itself.)
    pub fn cut_word(&mut self, channel: u32) {
        if !self.waiting.contains_key(&channel) {
            self.drop_word(channel);
        }
    }

    fn drop_word(&mut self, channel: u32) {
        if let Some(c) = self.chans.get_mut(&channel) {
            while c.chars.pop_if(|x| x.ch.token != SPACE).is_some() {
                c.marks -= 1;
            }
        }
    }

    /// The second opinion has judged the text of `channel` up to `t`; `chars` is its final text since the last time. The first call, with no character, says
    /// that the channel has one. A character of the final text has the frequency, the SNR and the speed of the raw one whose time it has; without one (the
    /// operator was transmitting, the radio had no frequency) it does not count.
    pub fn final_text(&mut self, channel: u32, t: f64, chars: &[DecodedChar]) -> Vec<Reading> {
        let mut w = self.waiting.remove(&channel).unwrap_or_default();
        let mut out = Vec::new();
        for ch in chars {
            if ch.is_word_cut() {
                self.drop_word(channel);
                continue;
            }
            let near = |p: &&Place| (p.t - ch.time_s).abs() <= SLACK_S;
            let own = w.places.iter().find(near).copied();
            let space = ch.token == SPACE;
            // a word that lost its last letter is over all the same
            let last = w.last.filter(|(_, spaced)| space && !spaced);
            if let Some(place) = own.or(last.map(|(place, _)| place)) {
                w.last = Some((place, space));
                out.extend(self.take(channel, ch, &place));
            }
        }
        w.places.retain(|p| p.t > t + EDGE_S);
        self.waiting.insert(channel, w);
        out
    }

    /// A character of a transmission, with its place.
    fn take(&mut self, channel: u32, ch: &DecodedChar, place: &Place) -> Vec<Reading> {
        let mut out = Vec::new();
        if !self.chans.contains_key(&channel) && self.chans.len() >= self.max_channels {
            let oldest = self
                .chans
                .iter()
                .min_by(|a, b| a.1.last_mark_s.total_cmp(&b.1.last_mark_s))
                .map(|(k, _)| *k);
            if let Some(k) = oldest {
                out.extend(self.end(k));
            }
        }
        let is_mark = ch.token != SPACE;
        let gap = self
            .chans
            .get(&channel)
            .is_some_and(|c| is_mark && c.marks > 0 && ch.time_s - c.last_mark_s > TX_GAP_S);
        if gap
            || self
                .chans
                .get(&channel)
                .is_some_and(|c| c.chars.len() >= MAX_TX_CHARS)
        {
            out.extend(self.end(channel));
        }
        let c = self.chans.entry(channel).or_default();
        if !is_mark && c.chars.is_empty() {
            return out; // leading spaces belong to no transmission
        }
        if is_mark {
            c.marks += 1;
            c.last_mark_s = ch.time_s;
        }
        if place.snr_db.is_some() {
            c.snr_db = place.snr_db;
        }
        c.chars.push(Char {
            ch: ch.clone(),
            rf_hz: place.rf_hz,
            wpm: place.wpm,
        });
        out
    }

    /// Marks `channel` as an RTTY signal (its readings say so; they carry no speed).
    pub fn mark_rtty(&mut self, channel: u32) {
        self.chans.entry(channel).or_default().rtty = true;
    }

    /// Closes the transmissions whose last character is more than [`TX_GAP_S`] before `now_s`
    /// (stream time) and returns their readings. What a channel has sent since then and the second opinion has not judged yet goes on with the transmission
    /// when it began within that time.
    pub fn tick(&mut self, now_s: f64) -> Vec<Reading> {
        let waiting = &self.waiting;
        let next = |k: &u32| waiting.get(k).and_then(Waiting::letter_s);
        let due: Vec<u32> = self
            .chans
            .iter()
            .filter(|(k, c)| {
                let heard_s = next(k).unwrap_or(now_s);
                c.marks > 0 && heard_s - c.last_mark_s > TX_GAP_S
            })
            .map(|(k, _)| *k)
            .collect();
        due.into_iter().flat_map(|k| self.end(k)).collect()
    }

    /// Closes the transmission of `channel` (the channel was closed) and returns its readings.
    pub fn close_channel(&mut self, channel: u32) -> Vec<Reading> {
        self.waiting.remove(&channel);
        self.end(channel)
    }

    /// Ends the transmission of `channel` and returns its readings.
    fn end(&mut self, channel: u32) -> Vec<Reading> {
        match self.chans.remove(&channel) {
            Some(c) => self.readings_of(channel, c),
            None => Vec::new(),
        }
    }

    /// Forgets every open transmission without making readings (the radio was retuned: what was heard before and after is not one signal).
    pub fn discard_all(&mut self) {
        self.chans.clear();
        for w in self.waiting.values_mut() {
            *w = Waiting::default();
        }
    }

    /// Closes every transmission (end of the stream) in channel order.
    pub fn finish(&mut self) -> Vec<Reading> {
        let ids: Vec<u32> = self.chans.keys().copied().collect();
        ids.into_iter()
            .flat_map(|k| self.close_channel(k))
            .collect()
    }

    fn readings_of(&self, channel: u32, c: Chan) -> Vec<Reading> {
        if c.marks < TX_MIN_CHARS {
            return Vec::new();
        }
        let marks: Vec<&Char> = c.chars.iter().filter(|x| x.ch.token != SPACE).collect();
        let n = marks.len() as f64;
        let rf_hz = marks.iter().map(|x| x.rf_hz).sum::<f64>() / n;
        let wpms: Vec<f64> = marks.iter().filter_map(|x| x.wpm.map(f64::from)).collect();
        let wpm = (!wpms.is_empty()).then(|| wpms.iter().sum::<f64>() / wpms.len() as f64);
        let tokens: Vec<u8> = c.chars.iter().map(|x| x.ch.token).collect();
        let text = decode(&tokens).trim().to_string();
        let mut tracker = CallTracker::new(
            TrackerConfig {
                report_numbers: true,
                ..TrackerConfig::default()
            },
            None,
        );
        for x in &c.chars {
            tracker.push(0, rf_hz, &x.ch);
        }
        tracker.finish();
        let mut out = Vec::new();
        for cand in tracker.candidates() {
            if cand.text.contains('?') {
                continue;
            }
            out.push(Reading {
                confidence: f64::from(cand.min_conf).clamp(0.0, 1.0),
                rf_hz,
                t_first: self.clock.at(cand.t_first),
                t_last: self.clock.at(cand.t_last),
                snr_db: c.snr_db.map_or(f64::NAN, f64::from),
                wpm,
                cq: call_follows_cq(&text, &cand.text),
                rtty: c.rtty,
                gaps: false,
                file: "live".into(),
                file_id: "live".into(),
                track: channel,
                call: cand.text,
            });
        }
        out
    }
}

#[cfg(test)]
mod channel_limit_tests {
    use super::*;

    #[test]
    fn the_channel_limit_is_the_one_asked_for() {
        let mut l = LiveReadings::with_max_channels(0.0, 2);
        let ch = DecodedChar::new(2, 1.0, 1.0);
        for channel in 0..5 {
            l.push_char(channel, &ch, 7e6, None, None);
        }
        assert_eq!(l.chans.len(), 2);
    }
}
