//! Merging the readings of callsigns into spots (moved from `cw-wide::spots`, T41.2a; SPEC §12.11).
//! One implementation for `cw-lab iq spots` (files) and, later, the live spot stream.

use serde::Serialize;
use std::collections::BTreeMap;

/// Readings of one callsign are merged into a spot when their frequencies differ by at most this
/// many Hz from the spot's mean frequency *(preliminary)*.
pub const MERGE_MAX_HZ: f64 = 300.0;
/// ... and the reading starts at most this many seconds after the spot's last reading ended
/// *(preliminary)*.
pub const MERGE_MAX_GAP_S: f64 = 600.0;
/// A "CQ" word makes the callsigns among the next this-many words CQ callsigns.
const CQ_REACH_WORDS: usize = 3;

/// One reading of one callsign in one transmission (before merging).
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The callsign, no `?`.
    pub call: String,
    /// Confidence of the reading: the lowest honest position confidence of the tracker.
    pub confidence: f64,
    /// Absolute radio frequency, Hz.
    pub rf_hz: f64,
    /// Unix time of the first character of the callsign.
    pub t_first: f64,
    /// Unix time of the last character of the callsign.
    pub t_last: f64,
    /// Peak-to-floor ratio of the track, dB.
    pub snr_db: f64,
    /// Speed estimate of the transmission, WPM.
    pub wpm: Option<f64>,
    /// The callsign follows a `CQ` in the transmission.
    pub cq: bool,
    /// The signal is RTTY.
    pub rtty: bool,
    /// A recording gap overlaps the transmission.
    pub gaps: bool,
    /// Source IQ file name (from the header).
    pub file: String,
    /// Unique key of the source file (`file_id` of the header, else `file`); tracks are
    /// identified by this and `track`.
    pub file_id: String,
    /// Track id within the file.
    pub track: u32,
}

/// One spot (one line of the output file). The field order is the order of the line.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Spot {
    /// The callsign.
    pub call: String,
    /// Noisy-or of the confidences of the independent readings, 0..1.
    pub confidence: f64,
    /// Absolute radio frequency (median of the readings), Hz.
    pub rf_hz: f64,
    /// Unix time of the first reading.
    pub t_first: f64,
    /// Unix time of the end of the last reading.
    pub t_last: f64,
    /// Independent readings merged (readings that overlap in time count once).
    pub n_reads: u32,
    /// Distinct tracks merged.
    pub n_tracks: u32,
    /// Median SNR of the merged transmissions, dB.
    pub snr_db: f64,
    /// Median speed, WPM (absent when no transmission had one).
    pub wpm: Option<f64>,
    /// Any merged reading follows a `CQ`.
    pub cq: bool,
    /// Any merged reading is RTTY.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rtty: bool,
    /// Contest band of `rf_hz` (`40m`, ...), absent outside the contest bands.
    pub band: Option<String>,
    /// Source file of the first reading.
    pub file: String,
    /// Tracks merged, `FILE_ID:TRACK` (`file_id` of the header: the canonical path of the source
    /// file, or its bare name in results of before T20.26), sorted.
    pub tracks: Vec<String>,
    /// Any merged transmission overlaps a recording gap.
    pub gaps: bool,
}

/// Contest band of a frequency in Hz (the table of `tools/cqww/labels.py`).
pub fn band_of_hz(hz: f64) -> Option<&'static str> {
    const BANDS: [(&str, f64, f64); 6] = [
        ("160m", 1800.0, 2000.0),
        ("80m", 3500.0, 4000.0),
        ("40m", 7000.0, 7300.0),
        ("20m", 14000.0, 14350.0),
        ("15m", 21000.0, 21450.0),
        ("10m", 28000.0, 29700.0),
    ];
    let khz = hz / 1000.0;
    BANDS
        .iter()
        .find(|(_, lo, hi)| (*lo..=*hi).contains(&khz))
        .map(|b| b.0)
}

/// Whether `call` in `text` is a calling station's call: a `CQ` word with `call` among the next
/// [`CQ_REACH_WORDS`] words, or a `TEST` word right before or right after `call` (`TEST W1AW`,
/// `W1AW TEST`; in a contest the running station often sends no `CQ`; decision 2026-11-30, T20.34).
pub fn call_follows_cq(text: &str, call: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    let after_cq = words.iter().enumerate().any(|(i, w)| {
        *w == "CQ"
            && words
                .iter()
                .skip(i + 1)
                .take(CQ_REACH_WORDS)
                .any(|x| *x == call)
    });
    after_cq
        || words
            .windows(2)
            .any(|p| (p[0] == "TEST" && p[1] == call) || (p[0] == call && p[1] == "TEST"))
}

fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    })
}

struct Group {
    call: String,
    members: Vec<usize>,
    rf_sum: f64,
    t_last: f64,
}

/// Merges readings into spots. Readings of different callsigns are never merged. A reading joins
/// the open spot of its callsign whose mean frequency is within [`MERGE_MAX_HZ`] and which ended
/// at most [`MERGE_MAX_GAP_S`] before the reading starts (the closest in frequency, then the
/// older spot); otherwise it starts a spot. The result is sorted by `t_first`, `rf_hz`, `call`.
pub fn merge_readings(mut readings: Vec<Reading>) -> Vec<Spot> {
    readings.sort_by(|a, b| {
        a.t_first
            .total_cmp(&b.t_first)
            .then(a.rf_hz.total_cmp(&b.rf_hz))
            .then_with(|| a.call.cmp(&b.call))
            .then_with(|| a.file_id.cmp(&b.file_id))
            .then(a.track.cmp(&b.track))
    });
    let mut groups: Vec<Group> = Vec::new();
    let mut by_call: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, r) in readings.iter().enumerate() {
        let open = by_call.entry(r.call.clone()).or_default();
        let best = open
            .iter()
            .copied()
            .filter(|&g| {
                let g = &groups[g];
                let mean = g.rf_sum / g.members.len() as f64;
                (r.rf_hz - mean).abs() <= MERGE_MAX_HZ && r.t_first - g.t_last <= MERGE_MAX_GAP_S
            })
            .min_by(|&a, &b| {
                let d =
                    |g: usize| (r.rf_hz - groups[g].rf_sum / groups[g].members.len() as f64).abs();
                d(a).total_cmp(&d(b)).then(a.cmp(&b))
            });
        match best {
            Some(g) => {
                let g = &mut groups[g];
                g.members.push(i);
                g.rf_sum += r.rf_hz;
                g.t_last = g.t_last.max(r.t_last);
            }
            None => {
                open.push(groups.len());
                groups.push(Group {
                    call: r.call.clone(),
                    members: vec![i],
                    rf_sum: r.rf_hz,
                    t_last: r.t_last,
                });
            }
        }
    }
    let mut spots: Vec<Spot> = groups.iter().map(|g| spot_of(g, &readings)).collect();
    spots.sort_by(|a, b| {
        a.t_first
            .total_cmp(&b.t_first)
            .then(a.rf_hz.total_cmp(&b.rf_hz))
            .then_with(|| a.call.cmp(&b.call))
    });
    spots
}

fn spot_of(g: &Group, readings: &[Reading]) -> Spot {
    // members are in time order (readings are sorted by `t_first`)
    let rs: Vec<&Reading> = g.members.iter().map(|&i| &readings[i]).collect();
    spot_of_refs(&g.call, &rs)
}

/// The spot of readings of one callsign, in time order (shared by the batch merge and the stream).
pub(crate) fn spot_of_refs(call: &str, rs: &[&Reading]) -> Spot {
    // independent readings: those that overlap in time are copies of one signal (a neighbour
    // channel, a side band): the stronger confidence counts once
    let mut clusters: Vec<f64> = Vec::new();
    let mut end = f64::NEG_INFINITY;
    for r in rs {
        if r.t_first <= end && !clusters.is_empty() {
            if let Some(c) = clusters.last_mut() {
                *c = c.max(r.confidence);
            }
        } else {
            clusters.push(r.confidence);
        }
        end = end.max(r.t_last);
    }
    let miss: f64 = clusters.iter().map(|c| 1.0 - c).product();
    let mut tracks: Vec<String> = rs
        .iter()
        .map(|r| format!("{}:{}", r.file_id, r.track))
        .collect();
    tracks.sort();
    tracks.dedup();
    let rf_hz = median(&mut rs.iter().map(|r| r.rf_hz).collect::<Vec<_>>()).unwrap_or(0.0);
    Spot {
        call: call.to_string(),
        confidence: (1.0 - miss).clamp(0.0, 1.0),
        rf_hz,
        t_first: rs.iter().map(|r| r.t_first).fold(f64::INFINITY, f64::min),
        t_last: rs
            .iter()
            .map(|r| r.t_last)
            .fold(f64::NEG_INFINITY, f64::max),
        n_reads: clusters.len() as u32,
        n_tracks: tracks.len() as u32,
        snr_db: median(
            &mut rs
                .iter()
                .map(|r| r.snr_db)
                .filter(|v| v.is_finite())
                .collect::<Vec<_>>(),
        )
        .unwrap_or(f64::NAN),
        wpm: median(&mut rs.iter().filter_map(|r| r.wpm).collect::<Vec<_>>()),
        cq: rs.iter().any(|r| r.cq),
        rtty: rs.iter().any(|r| r.rtty),
        band: band_of_hz(rf_hz).map(str::to_string),
        file: rs.first().map(|r| r.file.clone()).unwrap_or_default(),
        tracks,
        gaps: rs.iter().any(|r| r.gaps),
    }
}
