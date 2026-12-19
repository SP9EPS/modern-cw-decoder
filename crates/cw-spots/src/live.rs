//! Readings from decoded characters as they arrive (T41.2c, D3 variant a): the live counterpart of
//! `readings_of` in `cw-wide`. Characters of a channel are cut into transmissions by the rule of
//! `annotate` (a gap of more than [`TX_GAP_S`] between non-space characters ends one; one of fewer
//! than [`TX_MIN_CHARS`] non-space characters is no transmission); each transmission goes through a
//! fresh [`CallTracker`] without a callsign book, so a book or the language model never decides what
//! a spot says. The input is engine-agnostic: the caller passes characters with the channel's
//! frequency, SNR and speed at that moment. Memory is bounded.

use crate::merge::{call_follows_cq, Reading};
use cw_core::decoder::DecodedChar;
use cw_core::token::{decode, SPACE};
use cw_lang::calltracker::{CallTracker, TrackerConfig};
use std::collections::BTreeMap;

/// A gap longer than this many seconds between two characters ends the transmission (the same
/// value as `ANN_GAP_S` in `cw-engine`; `cw-cli` checks that they stay equal).
pub const TX_GAP_S: f64 = 2.0;
/// A transmission needs at least this many non-space characters (`ANN_MIN_CHARS`).
pub const TX_MIN_CHARS: usize = 3;
/// Characters kept per channel before the transmission is closed early.
pub const MAX_TX_CHARS: usize = 4_000;
/// Channels tracked at once (the one idle longest is closed first).
pub const MAX_CHANNELS: usize = 64;

struct Char {
    ch: DecodedChar,
    rf_hz: f64,
    wpm: Option<f32>,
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
    start_unix: f64,
    chans: BTreeMap<u32, Chan>,
}

impl LiveReadings {
    /// `start_unix` is the Unix time of stream time 0 (0 for a file without a clock).
    pub fn new(start_unix: f64) -> Self {
        Self {
            start_unix,
            chans: BTreeMap::new(),
        }
    }

    /// One decoded character of `channel` (`ch.time_s` is stream time) with the channel's
    /// radio frequency, track SNR and speed now. Returns the readings of a transmission this
    /// character did not belong to (it came after a gap), if any.
    pub fn push_char(
        &mut self,
        channel: u32,
        ch: &DecodedChar,
        rf_hz: f64,
        snr_db: Option<f32>,
        wpm: Option<f32>,
    ) -> Vec<Reading> {
        let mut out = Vec::new();
        if !self.chans.contains_key(&channel) && self.chans.len() >= MAX_CHANNELS {
            let oldest = self
                .chans
                .iter()
                .min_by(|a, b| a.1.last_mark_s.total_cmp(&b.1.last_mark_s))
                .map(|(k, _)| *k);
            if let Some(k) = oldest {
                out.extend(self.close_channel(k));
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
            out.extend(self.close_channel(channel));
        }
        let c = self.chans.entry(channel).or_default();
        if !is_mark && c.chars.is_empty() {
            return out; // leading spaces belong to no transmission
        }
        if is_mark {
            c.marks += 1;
            c.last_mark_s = ch.time_s;
        }
        if snr_db.is_some() {
            c.snr_db = snr_db;
        }
        c.chars.push(Char {
            ch: ch.clone(),
            rf_hz,
            wpm,
        });
        out
    }

    /// Marks `channel` as an RTTY signal (its readings say so; they carry no speed).
    pub fn mark_rtty(&mut self, channel: u32) {
        self.chans.entry(channel).or_default().rtty = true;
    }

    /// Closes the transmissions whose last character is more than [`TX_GAP_S`] before `now_s`
    /// (stream time) and returns their readings.
    pub fn tick(&mut self, now_s: f64) -> Vec<Reading> {
        let due: Vec<u32> = self
            .chans
            .iter()
            .filter(|(_, c)| c.marks > 0 && now_s - c.last_mark_s > TX_GAP_S)
            .map(|(k, _)| *k)
            .collect();
        due.into_iter()
            .flat_map(|k| self.close_channel(k))
            .collect()
    }

    /// Closes the transmission of `channel` (the channel was closed) and returns its readings.
    pub fn close_channel(&mut self, channel: u32) -> Vec<Reading> {
        match self.chans.remove(&channel) {
            Some(c) => self.readings_of(channel, c),
            None => Vec::new(),
        }
    }

    /// Forgets every open transmission without making readings (the radio was retuned: what was heard before and after is not one signal).
    pub fn discard_all(&mut self) {
        self.chans.clear();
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
        let mut tracker = CallTracker::new(TrackerConfig::default(), None);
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
                t_first: self.start_unix + cand.t_first,
                t_last: self.start_unix + cand.t_last,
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
