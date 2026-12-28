//! What the own receiver knows of the stations of the band (FUNC2.6): which callsigns it read, where, how strong and in which phase, and
//! how long it listened to a frequency where a spot says a station is. It makes the list the Chaser chooses from ([`crate::chase`]).
//!
//! The input is the same for every receiver: the rows of the Radar with their radio frequency, the part of the band that is received
//! and the signals nobody decodes. Mode "Band" gives them through `cw_iq::ears`; the sound of the radio gives its passband, and the
//! stations heard while tuning stay in the memory. The rules were written before the code in `docs/QUESTIONS.md` (entry "FUNC2.6").
//!
//! Nothing here decodes, tunes or sends anything.

use crate::chase::{PhaseSeen, Reading, SpotSeen, Station, Worth, HEARD_KEEP_S};
use crate::radar::{PhaseKind, RadarRow};
use std::collections::BTreeMap;

/// A spot and a reading this near (kHz) are the same place, and a signal nobody decodes this near hides the station.
pub const NEAR_KHZ: f64 = 0.3;
/// More time than this between two looks (seconds) does not count as listening.
pub const MAX_STEP_S: f64 = 2.0;
/// A new transmission says nothing of its phase for its first words: the phase before it holds this long (seconds).
pub const PHASE_HOLD_S: f64 = 2.0;
/// The clock is corrected from this many callsigns that are both spotted and read.
pub const PPM_MIN_CALLS: usize = 5;
/// A spot and a reading of one callsign further apart than this (kHz) say nothing of the clock.
pub const PPM_NEAR_KHZ: f64 = 1.5;
/// The largest correction of the clock, parts per million.
pub const PPM_MAX: f64 = 100.0;
/// The most stations kept; those heard or spotted longest ago go first.
pub const MAX_STATIONS: usize = 2000;

/// A spot of the logger, one per callsign and band.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The callsign.
    pub call: String,
    /// The frequency, kHz.
    pub freq_khz: f64,
    /// Stream time of the spot, seconds.
    pub t_s: f64,
    /// What the logger says it is worth.
    pub worth: Worth,
    /// Somebody else than this program heard it. The own spot that comes back from the logger only brings the worth.
    pub by_others: bool,
}

/// A row of the Radar and where it is on the radio.
#[derive(Clone, Debug, PartialEq)]
pub struct HeardRow {
    /// The row.
    pub row: RadarRow,
    /// Its radio frequency as the receiver measures it, kHz.
    pub freq_khz: f64,
}

/// What the receiver takes in now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coverage {
    /// The lowest and the highest frequency received, kHz.
    pub range_khz: (f64, f64),
    /// The signals that have no decoder, kHz: who is there is not known.
    pub undecoded_khz: Vec<f64>,
}

impl Coverage {
    /// Whether a station at `f` (kHz, as the receiver measures) would be read now.
    fn hears(&self, f: f64) -> bool {
        f >= self.range_khz.0
            && f <= self.range_khz.1
            && !self.undecoded_khz.iter().any(|u| (u - f).abs() <= NEAR_KHZ)
    }
}

#[derive(Clone, Copy, Debug)]
struct Heard {
    /// As the receiver measures it.
    freq_khz: f64,
    t_s: f64,
    snr_db: Option<f32>,
    /// The kind, going on at the last look, the time of its end, the CQs in a row.
    phase: Option<(PhaseKind, bool, f64, u32)>,
    /// The phase is of the transmission before this one, held since this time.
    held_s: Option<f64>,
}

#[derive(Clone, Debug)]
struct Entry {
    id: u32,
    heard: Option<Heard>,
    /// The place of the spot that the listening is counted for, kHz.
    spot_khz: Option<f64>,
    /// The last look that had a spot.
    spotted_s: f64,
    listened_s: f64,
}

/// The key of a station: the callsign and the megahertz (a station can be on two bands).
type Key = (String, i64);

fn key(call: &str, khz: f64) -> Key {
    (call.to_ascii_uppercase(), (khz / 1000.0).floor() as i64)
}

/// The newest usable spot of every station (the logger should send one, two must not fight).
fn newest(spots: &[Spot]) -> BTreeMap<Key, &Spot> {
    let mut by: BTreeMap<Key, &Spot> = BTreeMap::new();
    for s in spots
        .iter()
        .take(MAX_STATIONS)
        .filter(|s| usable(s.freq_khz) && s.t_s.is_finite() && !s.call.is_empty())
    {
        let slot = by.entry(key(&s.call, s.freq_khz)).or_insert(s);
        if s.t_s > slot.t_s {
            *slot = s;
        }
    }
    by
}

fn usable(khz: f64) -> bool {
    khz.is_finite() && khz > 0.0
}

/// The memory of the own reception.
#[derive(Clone, Debug, Default)]
pub struct Reception {
    entries: BTreeMap<Key, Entry>,
    next_id: u32,
    last_s: Option<f64>,
    ppm: f64,
}

impl Reception {
    /// An empty memory.
    pub fn new() -> Self {
        Reception::default()
    }

    /// Forgets everything (another receiver, a new session).
    pub fn reset(&mut self) {
        // the numbers go on, so that an old key never names another station
        *self = Reception {
            next_id: self.next_id,
            ..Reception::default()
        };
    }

    /// The error of the clock of the receiver, parts per million (positive: it measures too high); 0 while too few stations tell.
    pub fn clock_ppm(&self) -> f64 {
        self.ppm
    }

    /// The true frequency of what the receiver measures at `khz`.
    pub fn corrected_khz(&self, khz: f64) -> f64 {
        khz / (1.0 + self.ppm * 1e-6)
    }

    /// Where the receiver measures a station that is truly at `khz`.
    pub fn measured_khz(&self, khz: f64) -> f64 {
        khz * (1.0 + self.ppm * 1e-6)
    }

    fn entry(&mut self, k: Key) -> &mut Entry {
        let next = &mut self.next_id;
        self.entries.entry(k).or_insert_with(|| {
            let id = *next;
            *next = next.wrapping_add(1);
            Entry {
                id,
                heard: None,
                spot_khz: None,
                spotted_s: f64::NEG_INFINITY,
                listened_s: 0.0,
            }
        })
    }

    /// One look, at stream time `now_s` (once a second or more often): what is on the Radar, what is received (`None`: nothing, for
    /// example while the operator transmits) and the spots there are.
    pub fn observe(
        &mut self,
        now_s: f64,
        rows: &[HeardRow],
        coverage: Option<&Coverage>,
        spots: &[Spot],
    ) {
        if !now_s.is_finite() {
            return;
        }
        let step = self
            .last_s
            .map(|t| now_s - t)
            .filter(|d| (0.0..=MAX_STEP_S).contains(d))
            .unwrap_or(0.0);
        self.last_s = Some(now_s);
        for e in self.entries.values_mut() {
            // a transmission goes on only while the Radar says so
            if let Some((_, ongoing, ..)) = e.heard.as_mut().and_then(|h| h.phase.as_mut()) {
                *ongoing = false;
            }
        }
        // the listening of this step, before a new reading or a new place sets it back
        let ppm = self.ppm;
        if let (Some(c), true) = (coverage, step > 0.0) {
            for e in self.entries.values_mut() {
                let at = e
                    .heard
                    .map(|h| h.freq_khz)
                    .or(e.spot_khz.map(|f| f * (1.0 + ppm * 1e-6)));
                if at.is_some_and(|f| c.hears(f)) {
                    e.listened_s += step;
                }
            }
        }
        for (k, s) in newest(spots) {
            let true_heard = |h: Heard| h.freq_khz / (1.0 + ppm * 1e-6);
            let e = self.entry(k);
            let moved = e
                .spot_khz
                .is_some_and(|f| (f - s.freq_khz).abs() > NEAR_KHZ);
            // a newer spot elsewhere: the station went away from where it was read
            if e.heard.is_some_and(|h| {
                s.t_s > h.t_s && (true_heard(h) - s.freq_khz).abs() > NEAR_KHZ.max(clock_slack(ppm))
            }) {
                e.heard = None;
                e.listened_s = 0.0;
            } else if moved && e.heard.is_none() {
                e.listened_s = 0.0;
            }
            e.spot_khz = Some(s.freq_khz);
            e.spotted_s = now_s;
        }
        for r in rows {
            self.hear(now_s, r);
        }
        self.prune(now_s);
        self.set_clock();
    }

    fn hear(&mut self, now_s: f64, r: &HeardRow) {
        let (Some(call), Some(age)) = (&r.row.call, r.row.age_s) else {
            return;
        };
        if call.text.contains('?') || !usable(r.freq_khz) || !age.is_finite() {
            return;
        }
        let true_khz = self.corrected_khz(r.freq_khz);
        let k = key(&call.text, true_khz);
        let slack = NEAR_KHZ.max(clock_slack(self.ppm));
        let confirmed = self
            .entries
            .get(&k)
            .and_then(|e| e.spot_khz)
            .is_some_and(|f| (f - true_khz).abs() <= slack);
        if call.uncertain && !confirmed {
            return;
        }
        let e = self.entry(k);
        let t_s = now_s - age.max(0.0);
        // two rows can name one station: the newer reading holds
        if e.heard.is_some_and(|h| h.t_s > t_s) {
            return;
        }
        if e.heard.is_none_or(|h| t_s > h.t_s) {
            e.listened_s = 0.0;
        }
        let mut phase = r
            .row
            .phase
            .as_ref()
            .map(|p| (p.kind, p.ongoing, p.t_end, r.row.cq_count));
        let mut held_s = None;
        if let (None, Some(h)) = (phase, e.heard) {
            let since = h.held_s.unwrap_or(now_s);
            if h.phase.is_some() && now_s - since <= PHASE_HOLD_S {
                (phase, held_s) = (h.phase, Some(since));
            }
        }
        e.heard = Some(Heard {
            freq_khz: r.freq_khz,
            t_s,
            snr_db: r.row.snr_db,
            phase,
            held_s,
        });
    }

    fn prune(&mut self, now_s: f64) {
        for e in self.entries.values_mut() {
            if e.heard.is_some_and(|h| now_s - h.t_s > HEARD_KEEP_S) {
                e.heard = None;
            }
            if e.spotted_s < now_s {
                e.spot_khz = None;
            }
        }
        self.entries
            .retain(|_, e| e.heard.is_some() || e.spot_khz.is_some());
        while self.entries.len() > MAX_STATIONS {
            let oldest = self
                .entries
                .iter()
                .min_by(|a, b| {
                    let t = |e: &Entry| e.heard.map_or(f64::NEG_INFINITY, |h| h.t_s);
                    t(a.1).total_cmp(&t(b.1)).then(a.1.id.cmp(&b.1.id))
                })
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.entries.remove(&k),
                None => break,
            };
        }
    }

    /// The error of the clock: the median of the differences of the stations that are both spotted and read.
    fn set_clock(&mut self) {
        let mut d: Vec<f64> = self
            .entries
            .values()
            .filter_map(|e| {
                let (h, s) = (e.heard?, e.spot_khz?);
                let off = h.freq_khz - s;
                (off.abs() <= PPM_NEAR_KHZ).then_some(off / s * 1e6)
            })
            .collect();
        if d.len() < PPM_MIN_CALLS {
            // what was learnt stays: the clock does not change when the band goes quiet
            return;
        }
        d.sort_by(f64::total_cmp);
        let n = d.len();
        let m = 0.5 * (d[(n - 1) / 2] + d[n / 2]);
        self.ppm = m.clamp(-PPM_MAX, PPM_MAX);
    }

    /// The stations for the Chaser at `now_s`. `spots` are those of the last look; `this_band` says whether a frequency (kHz) is on
    /// the band of the radio.
    pub fn stations(
        &self,
        now_s: f64,
        spots: &[Spot],
        this_band: impl Fn(f64) -> bool,
    ) -> Vec<Station> {
        let by = newest(spots);
        self.entries
            .iter()
            .map(|(k, e)| {
                let spot = by.get(k).copied();
                let reading = e.heard.map(|h| Reading {
                    freq_khz: self.corrected_khz(h.freq_khz),
                    age_s: (now_s - h.t_s).max(0.0),
                    snr_db: h.snr_db,
                });
                // an older spot elsewhere does not confirm the reading; its worth is of the callsign and stays
                let near = |s: &&Spot| {
                    reading.is_none_or(|r| {
                        (r.freq_khz - s.freq_khz).abs() <= NEAR_KHZ.max(clock_slack(self.ppm))
                    })
                };
                let place = reading.map(|r| r.freq_khz).or(e.spot_khz);
                Station {
                    id: e.id,
                    call: k.0.clone(),
                    worth: spot.map_or(Worth::Unknown, |s| s.worth),
                    this_band: place.is_some_and(&this_band),
                    spot: spot.filter(|s| s.by_others).filter(near).map(|s| SpotSeen {
                        freq_khz: s.freq_khz,
                        age_s: (now_s - s.t_s).max(0.0),
                    }),
                    reading,
                    listened_s: e.listened_s,
                    phase: e
                        .heard
                        .and_then(|h| h.phase)
                        .map(|(kind, ongoing, t_end, cq_count)| PhaseSeen {
                            kind,
                            ongoing,
                            age_s: (now_s - t_end).max(0.0),
                            cq_count,
                        }),
                }
            })
            .collect()
    }

    /// The measured frequencies (kHz) that should be decoded first: the multipliers of the spots.
    pub fn wanted_khz(&self, spots: &[Spot]) -> Vec<f64> {
        spots
            .iter()
            .take(MAX_STATIONS)
            .filter(|s| s.worth.is_mult() && usable(s.freq_khz))
            .map(|s| self.measured_khz(s.freq_khz))
            .collect()
    }
}

/// How far (kHz) a reading may be from its spot while the clock is not known yet.
fn clock_slack(ppm: f64) -> f64 {
    if ppm == 0.0 {
        PPM_NEAR_KHZ
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chase::{heard_of, judge, Free, Heard as Hears, LeftOut};
    use crate::radar::{Freshness, PhaseSource, RadarCall, RadarMode, RadarPhase};

    fn row(call: &str, khz: f64, age: f64) -> HeardRow {
        HeardRow {
            freq_khz: khz,
            row: RadarRow {
                channel: 1,
                mode: RadarMode::Cw,
                freq_hz: 0.0,
                call: Some(RadarCall {
                    text: call.into(),
                    uncertain: false,
                    in_book: false,
                }),
                first_call: false,
                last_read_s: None,
                age_s: Some(age),
                freshness: Freshness::Live,
                closed_for_s: None,
                wpm: None,
                last_wpm: None,
                baud: None,
                shift_hz: None,
                snr_db: Some(15.0),
                doubt: None,
                tail: String::new(),
                phase: None,
                cq_count: 0,
                events: Vec::new(),
            },
        }
    }

    fn spot(call: &str, khz: f64, t_s: f64) -> Spot {
        Spot {
            call: call.into(),
            freq_khz: khz,
            t_s,
            worth: Worth::Mult,
            by_others: true,
        }
    }

    fn band() -> Coverage {
        Coverage {
            range_khz: (14000.0, 14090.0),
            undecoded_khz: Vec::new(),
        }
    }

    fn one(r: &Reception, now: f64, spots: &[Spot]) -> Station {
        let v = r.stations(now, spots, |_| true);
        assert_eq!(v.len(), 1, "{v:?}");
        v[0].clone()
    }

    /// Looks once a second from `a` to `b` with nothing on the Radar.
    fn listen(r: &mut Reception, a: u32, b: u32, c: Option<&Coverage>, spots: &[Spot]) {
        for t in a..=b {
            r.observe(f64::from(t), &[], c, spots);
        }
    }

    #[test]
    fn an_empty_frequency_with_a_spot_is_not_heard_after_a_minute_and_not_before() {
        let (c, s) = (band(), [spot("ZL1ABC", 14030.0, 500.0)]);
        let mut r = Reception::new();
        // listening before the spot says nothing
        listen(&mut r, 0, 499, Some(&c), &[]);
        listen(&mut r, 500, 550, Some(&c), &s);
        assert_eq!(heard_of(&one(&r, 550.0, &s)), Hears::NotChecked);
        listen(&mut r, 551, 561, Some(&c), &s);
        assert_eq!(judge(&one(&r, 561.0, &s), false), Err(LeftOut::NotHeard));
    }

    #[test]
    fn out_of_the_window_under_a_signal_or_while_transmitting_nothing_is_checked() {
        let s = [spot("ZL1ABC", 14030.0, 0.0)];
        let outside = Coverage {
            range_khz: (14040.0, 14090.0),
            ..band()
        };
        let hidden = Coverage {
            undecoded_khz: vec![14030.2],
            ..band()
        };
        for c in [Some(&outside), Some(&hidden), None] {
            let mut r = Reception::new();
            listen(&mut r, 0, 300, c, &s);
            let st = one(&r, 300.0, &s);
            assert!(st.listened_s.abs() < 1e-9);
            assert_eq!(heard_of(&st), Hears::NotChecked);
        }
        // a jump of the clock is no listening
        let mut r = Reception::new();
        r.observe(0.0, &[], Some(&band()), &s);
        r.observe(100.0, &[], Some(&band()), &s);
        assert!(one(&r, 100.0, &s).listened_s.abs() < 1e-9);
    }

    #[test]
    fn a_reading_brings_the_level_the_phase_and_the_confirmation() {
        let s = [spot("DL1ABC", 14020.0, 0.0)];
        let mut h = row("DL1ABC", 14020.1, 1.0);
        h.row.phase = Some(RadarPhase {
            kind: PhaseKind::Cq,
            source: PhaseSource::Words,
            t_end: 9.0,
            ongoing: false,
            quote: String::new(),
        });
        h.row.cq_count = 1;
        let mut r = Reception::new();
        r.observe(10.0, &[h], Some(&band()), &s);
        let st = one(&r, 12.0, &s);
        assert!((st.reading.unwrap().age_s - 3.0).abs() < 1e-9);
        assert_eq!(judge(&st, false).unwrap().free, Free::Waiting);
        assert!(st.spot.is_some());
        // a spot of our own that came back brings only the worth
        let own = [Spot {
            by_others: false,
            ..s[0].clone()
        }];
        let st = one(&r, 12.0, &own);
        assert_eq!((st.spot, st.worth), (None, Worth::Mult));
        // gone from the Radar, then ten minutes
        r.observe(500.0, &[], Some(&band()), &[]);
        assert_eq!(r.stations(500.0, &[], |_| true).len(), 1);
        r.observe(620.0, &[], Some(&band()), &[]);
        assert!(r.stations(620.0, &[], |_| true).is_empty());
    }

    #[test]
    fn the_phase_holds_over_the_first_words_of_the_next_transmission_only() {
        let mut h = row("DL1ABC", 14020.0, 0.5);
        h.row.phase = Some(RadarPhase {
            kind: PhaseKind::Cq,
            source: PhaseSource::Words,
            t_end: 9.0,
            ongoing: false,
            quote: String::new(),
        });
        let mut r = Reception::new();
        r.observe(10.0, std::slice::from_ref(&h), Some(&band()), &[]);
        h.row.phase = None;
        for (t, free) in [
            (11.0, true),
            (12.0, true),
            (13.0, true),
            (13.5, false),
            (14.0, false),
        ] {
            r.observe(t, std::slice::from_ref(&h), Some(&band()), &[]);
            let st = one(&r, t, &[]);
            assert_eq!(judge(&st, false).unwrap().free.is_free(), free, "{t}");
        }
    }

    #[test]
    fn two_spots_of_one_station_and_an_old_one_elsewhere_do_not_spoil_the_listening() {
        // the newer of the two counts, look after look
        let two = [spot("ZL1ABC", 14030.0, 2.0), spot("ZL1ABC", 14060.0, 1.0)];
        let mut r = Reception::new();
        listen(&mut r, 2, 12, Some(&band()), &two);
        assert!((one(&r, 12.0, &two).listened_s - 10.0).abs() < 1e-9);
        // read at 14020 with an older spot at 14050: only 14020 is listened to
        let old = [spot("DL1ABC", 14050.0, 1.0)];
        let mut r = Reception::new();
        r.observe(5.0, &[row("DL1ABC", 14020.0, 0.0)], Some(&band()), &old);
        let far = Coverage {
            range_khz: (14040.0, 14060.0),
            undecoded_khz: Vec::new(),
        };
        listen(&mut r, 6, 20, Some(&far), &old);
        assert!(one(&r, 20.0, &old).listened_s.abs() < 1e-9);
    }

    #[test]
    fn an_uncertain_callsign_counts_only_with_a_spot_of_it_there() {
        let mut h = row("DL1ABC", 14020.1, 1.0);
        if let Some(c) = h.row.call.as_mut() {
            c.uncertain = true;
        }
        let mut r = Reception::new();
        r.observe(1.0, std::slice::from_ref(&h), Some(&band()), &[]);
        assert!(r.stations(1.0, &[], |_| true).is_empty());
        let s = [spot("DL1ABC", 14020.0, 1.0)];
        r.observe(2.0, std::slice::from_ref(&h), Some(&band()), &s);
        assert!(one(&r, 2.0, &s).reading.is_some());
        if let Some(c) = h.row.call.as_mut() {
            c.text = "DL1A?C".into();
        }
        let mut r = Reception::new();
        r.observe(2.0, &[h], Some(&band()), &[]);
        assert!(r.stations(2.0, &[], |_| true).is_empty());
    }

    #[test]
    fn a_newer_spot_elsewhere_ends_the_reading_and_starts_the_listening_again() {
        let mut r = Reception::new();
        r.observe(10.0, &[row("DL1ABC", 14020.0, 0.0)], Some(&band()), &[]);
        let id = r.stations(10.0, &[], |_| true)[0].id;
        let s = [spot("DL1ABC", 14050.0, 40.0)];
        listen(&mut r, 11, 39, Some(&band()), &[]);
        listen(&mut r, 40, 50, Some(&band()), &s);
        let st = one(&r, 50.0, &s);
        assert_eq!((st.id, st.reading), (id, None));
        assert!((st.listened_s - 10.0).abs() < 1e-9, "{}", st.listened_s);
        // an older spot elsewhere does not move the station, nor confirm it
        let mut r = Reception::new();
        let s = [spot("DL1ABC", 14050.0, 5.0)];
        r.observe(10.0, &[row("DL1ABC", 14020.0, 0.0)], Some(&band()), &s);
        let st = one(&r, 10.0, &s);
        assert!(st.reading.is_some() && st.spot.is_none());
    }

    #[test]
    fn the_clock_is_corrected_from_five_stations_and_a_moved_one_does_not_spoil_it() {
        let ppm = 23.5;
        let place = |k: u32| 14010.0 + 10.0 * f64::from(k);
        let make = |n: u32| {
            let spots: Vec<Spot> = (0..n)
                .map(|k| spot(&format!("DL{k}ABC"), place(k), 0.0))
                .collect();
            let rows: Vec<HeardRow> = (0..n)
                .map(|k| {
                    let odd = if k == 2 { 0.6 } else { 0.0 };
                    let f = place(k) * (1.0 + ppm * 1e-6) + odd;
                    row(&format!("DL{k}ABC"), f, 0.0)
                })
                .collect();
            let mut r = Reception::new();
            r.observe(1.0, &rows, Some(&band()), &spots);
            (r, spots)
        };
        assert!(make(4).0.clock_ppm().abs() < 1e-9, "too few");
        let (r, spots) = make(5);
        assert!((r.clock_ppm() - ppm).abs() < 0.1, "{}", r.clock_ppm());
        let st = r.stations(1.0, &spots, |_| true);
        assert!((st[0].reading.unwrap().freq_khz - 14010.0).abs() < 0.01);
        assert!((r.wanted_khz(&spots)[0] - 14010.329).abs() < 0.01);
    }

    #[test]
    fn hostile_numbers_and_too_many_spots_stay_in_bounds() {
        let mut r = Reception::new();
        let mut spots: Vec<Spot> = (0..MAX_STATIONS + 50)
            .map(|k| spot(&format!("N{k}"), 14000.0 + k as f64 * 0.01, 0.0))
            .collect();
        spots[0].freq_khz = f64::NAN;
        spots[1].freq_khz = -5.0;
        spots[2].t_s = f64::INFINITY;
        r.observe(f64::NAN, &[], Some(&band()), &spots);
        r.observe(1.0, &[row("DL1ABC", f64::NAN, 1.0)], Some(&band()), &spots);
        r.observe(2.0, &[row("DL1ABC", 14020.0, f64::NAN)], None, &spots);
        let v = r.stations(2.0, &spots, |_| true);
        assert!(v.len() <= MAX_STATIONS && !v.is_empty());
        r.reset();
        assert!(r.stations(2.0, &spots, |_| true).is_empty());
    }

    #[test]
    fn a_radio_alone_remembers_what_it_passed_while_tuning() {
        let mut r = Reception::new();
        let pass = |f: f64| Coverage {
            range_khz: (f - 1.2, f + 1.2),
            undecoded_khz: Vec::new(),
        };
        r.observe(
            1.0,
            &[row("OK1ABC", 14020.0, 0.0)],
            Some(&pass(14020.0)),
            &[],
        );
        listen(&mut r, 2, 100, Some(&pass(14060.0)), &[]);
        let st = one(&r, 100.0, &[]);
        assert_eq!(heard_of(&st), Hears::Earlier);
        assert!(st.listened_s.abs() < 1e-9);
    }
}
