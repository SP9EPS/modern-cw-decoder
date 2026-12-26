//! The stations heard on all bands and how sure we are of them (design 5.1, SPEC §32): a plain book of readings, without a
//! clock. No rule about variants of a callsign.

use cw_spots::{Reading, MERGE_MAX_GAP_S, MERGE_MAX_HZ};
use std::collections::{BTreeMap, VecDeque};

/// Independent readings from which a station is confirmed.
pub const CONFIRMED_READS: u32 = 2;
/// Independent readings from which a station that was heard after `CQ` or `TEST` counts as calling CQ.
pub const CQ_READS: u32 = 3;
/// A station leaves the book this long after its last reading, seconds.
pub const STATION_KEEP_S: f64 = MERGE_MAX_GAP_S;
/// Most stations of one band; the one idle longest leaves first.
pub const MAX_STATIONS_PER_BAND: usize = 4096;
/// Stretches of time kept per station to tell whether a reading is a new one.
const KEEP_SPANS: usize = 8;

/// How sure the book is of a station.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StationState {
    /// Read once.
    Candidate,
    /// [`CONFIRMED_READS`] independent readings.
    Confirmed,
    /// Heard after `CQ` or `TEST`, and [`CQ_READS`] independent readings.
    CallingCq,
}

/// One station as listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    /// Number of the band.
    pub band: usize,
    /// Callsign.
    pub call: String,
    /// Mean radio frequency of its readings, Hz.
    pub rf_hz: f64,
    /// What the book thinks of it.
    pub state: StationState,
    /// Independent readings (readings that overlap in time count once, as in the spots).
    pub n_reads: u32,
    /// Unix time of the first reading.
    pub t_first: f64,
    /// Unix time of the end of the last reading.
    pub t_last: f64,
    /// Peak-to-floor ratio of the last reading, dB.
    pub snr_db: f64,
    /// Speed of the last reading that had one, WPM.
    pub wpm: Option<f64>,
}

#[derive(Clone, Debug)]
struct Entry {
    rf_sum: f64,
    count: u64,
    /// Stretches of time of the readings, those that overlap joined; the oldest are dropped and counted.
    spans: VecDeque<(f64, f64)>,
    dropped: u32,
    cq: bool,
    t_first: f64,
    t_last: f64,
    snr_db: f64,
    wpm: Option<f64>,
}

impl Entry {
    fn mean(&self) -> f64 {
        self.rf_sum / self.count as f64
    }

    fn reads(&self) -> u32 {
        self.dropped + self.spans.len() as u32
    }

    fn take(&mut self, r: &Reading) {
        self.rf_sum += r.rf_hz;
        self.count += 1;
        self.cq |= r.cq;
        self.t_first = self.t_first.min(r.t_first);
        if r.t_last >= self.t_last {
            self.t_last = r.t_last;
            self.snr_db = r.snr_db;
        }
        self.wpm = r.wpm.or(self.wpm);
        let mut span = (r.t_first, r.t_last.max(r.t_first));
        self.spans.retain(|s| {
            let overlaps = s.0 <= span.1 && span.0 <= s.1;
            if overlaps {
                span = (span.0.min(s.0), span.1.max(s.1));
            }
            !overlaps
        });
        let at = self.spans.partition_point(|s| s.0 <= span.0);
        self.spans.insert(at, span);
        if self.spans.len() > KEEP_SPANS {
            self.spans.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    fn state(&self) -> StationState {
        let n = self.reads();
        if self.cq && n >= CQ_READS {
            StationState::CallingCq
        } else if n >= CONFIRMED_READS {
            StationState::Confirmed
        } else {
            StationState::Candidate
        }
    }
}

/// The stations of all bands: keyed by callsign and, within [`MERGE_MAX_HZ`] of the mean, by frequency.
#[derive(Clone, Debug, Default)]
pub struct StationBook {
    /// `(band, call)` to the stations of that call, one per frequency.
    by_call: BTreeMap<(usize, String), Vec<Entry>>,
    /// Stations per band.
    count: BTreeMap<usize, usize>,
}

impl StationBook {
    /// An empty book.
    pub fn new() -> StationBook {
        StationBook::default()
    }

    /// Takes a reading of `band`: its frequency is the corrected radio frequency, its times are Unix times.
    pub fn add(&mut self, band: usize, r: &Reading) {
        let key = (band, r.call.clone());
        let found = self.by_call.get_mut(&key).and_then(|v| {
            v.iter_mut()
                .filter(|e| {
                    (r.rf_hz - e.mean()).abs() <= MERGE_MAX_HZ
                        && r.t_first - e.t_last <= STATION_KEEP_S
                })
                .min_by(|a, b| {
                    (r.rf_hz - a.mean())
                        .abs()
                        .total_cmp(&(r.rf_hz - b.mean()).abs())
                })
        });
        if let Some(e) = found {
            e.take(r);
            return;
        }
        if self.count.get(&band).copied().unwrap_or(0) >= MAX_STATIONS_PER_BAND {
            self.drop_oldest(band);
        }
        let mut e = Entry {
            rf_sum: 0.0,
            count: 0,
            spans: VecDeque::new(),
            dropped: 0,
            cq: false,
            t_first: r.t_first,
            t_last: r.t_first,
            snr_db: r.snr_db,
            wpm: None,
        };
        e.take(r);
        self.by_call.entry(key).or_default().push(e);
        *self.count.entry(band).or_insert(0) += 1;
    }

    fn drop_oldest(&mut self, band: usize) {
        let mut oldest: Option<(f64, String, usize)> = None;
        for ((b, call), v) in self.by_call.range((band, String::new())..) {
            if *b != band {
                break;
            }
            for (i, e) in v.iter().enumerate() {
                if oldest.as_ref().is_none_or(|o| e.t_last < o.0) {
                    oldest = Some((e.t_last, call.clone(), i));
                }
            }
        }
        let Some((_, call, i)) = oldest else {
            return;
        };
        let key = (band, call);
        if let Some(v) = self.by_call.get_mut(&key) {
            v.remove(i);
            if v.is_empty() {
                self.by_call.remove(&key);
            }
            if let Some(n) = self.count.get_mut(&band) {
                *n -= 1;
            }
        }
    }

    /// Removes the stations of `band` whose last reading ended more than [`STATION_KEEP_S`] before `now_s` (Unix time).
    pub fn expire(&mut self, band: usize, now_s: f64) {
        let mut gone = 0;
        self.by_call.retain(|(b, _), v| {
            if *b == band {
                let n = v.len();
                v.retain(|e| now_s - e.t_last <= STATION_KEEP_S);
                gone += n - v.len();
            }
            !v.is_empty()
        });
        if let Some(n) = self.count.get_mut(&band) {
            *n -= gone;
        }
    }

    /// All stations, ordered by band, frequency and callsign.
    pub fn list(&self) -> Vec<Station> {
        let mut v: Vec<Station> = self
            .by_call
            .iter()
            .flat_map(|((band, call), entries)| {
                entries.iter().map(move |e| Station {
                    band: *band,
                    call: call.clone(),
                    rf_hz: e.mean(),
                    state: e.state(),
                    n_reads: e.reads(),
                    t_first: e.t_first,
                    t_last: e.t_last,
                    snr_db: e.snr_db,
                    wpm: e.wpm,
                })
            })
            .collect();
        v.sort_by(|a, b| {
            a.band
                .cmp(&b.band)
                .then(a.rf_hz.total_cmp(&b.rf_hz))
                .then_with(|| a.call.cmp(&b.call))
        });
        v
    }

    /// `(stations, of them calling CQ)` of a band.
    pub fn counts(&self, band: usize) -> (usize, usize) {
        let mut n = (0, 0);
        for ((b, _), v) in self.by_call.range((band, String::new())..) {
            if *b != band {
                break;
            }
            n.0 += v.len();
            n.1 += v
                .iter()
                .filter(|e| e.state() == StationState::CallingCq)
                .count();
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(call: &str, rf: f64, t: f64, cq: bool) -> Reading {
        Reading {
            call: call.into(),
            confidence: 0.9,
            rf_hz: rf,
            t_first: t,
            t_last: t + 3.0,
            snr_db: 12.0,
            wpm: Some(27.0),
            cq,
            rtty: false,
            gaps: false,
            file: "live".into(),
            file_id: "40m".into(),
            track: 1,
        }
    }

    #[test]
    fn the_states_follow_the_independent_readings() {
        let mut b = StationBook::new();
        b.add(0, &r("SP9ABC", 7_010_000.0, 0.0, false));
        // a copy of the same transmission from a neighbouring track: not another reading
        b.add(0, &r("SP9ABC", 7_010_100.0, 1.0, false));
        assert_eq!(b.list()[0].state, StationState::Candidate);
        b.add(0, &r("SP9ABC", 7_010_000.0, 20.0, false));
        assert_eq!(
            (b.list()[0].state, b.list()[0].n_reads),
            (StationState::Confirmed, 2)
        );
        b.add(0, &r("SP9ABC", 7_010_000.0, 40.0, true));
        assert_eq!(b.list()[0].state, StationState::CallingCq);
        // CQ with two readings is only confirmed
        b.add(0, &r("DL1XYZ", 7_020_000.0, 0.0, true));
        b.add(0, &r("DL1XYZ", 7_020_000.0, 30.0, true));
        assert_eq!(b.list()[1].state, StationState::Confirmed);
        assert_eq!(b.counts(0), (2, 1));
        assert_eq!(b.counts(1), (0, 0));
    }

    #[test]
    fn frequency_and_band_keep_stations_apart_and_they_expire() {
        let mut b = StationBook::new();
        b.add(0, &r("SP9ABC", 7_010_000.0, 0.0, false));
        b.add(0, &r("SP9ABC", 7_010_301.0, 5.0, false));
        b.add(1, &r("SP9ABC", 14_010_000.0, 500.0, false));
        assert_eq!(b.list().len(), 3);
        b.expire(0, 603.0 + 0.5);
        assert_eq!(b.list().len(), 2);
        b.expire(0, 700.0);
        assert_eq!((b.list().len(), b.list()[0].band), (1, 1));
        assert_eq!(b.counts(0), (0, 0));
    }

    #[test]
    fn a_band_holds_a_bounded_number_of_stations() {
        let mut b = StationBook::new();
        for i in 0..MAX_STATIONS_PER_BAND + 5 {
            b.add(0, &r(&format!("K{i}AB"), 7e6, i as f64 * 0.01, false));
        }
        assert_eq!(b.counts(0).0, MAX_STATIONS_PER_BAND);
        assert!(b.list().iter().all(|s| s.call != "K0AB"));
    }
}
