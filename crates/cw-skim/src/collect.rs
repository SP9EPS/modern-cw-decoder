//! From the events of a [`crate::SkimSet`] to stations and spots (SPEC §32): the readings of `cw-spots` per band, in Unix
//! time and with the corrected frequency, into a [`StationBook`] and one spot stream per band. No clock, no files, no sockets.

use crate::clock::ClockMap;
use crate::set::SetEvent;
use crate::stations::StationBook;
use cw_engine::EngineEvent;
use cw_iq::live::{CloseReason, LiveEvent};
use cw_spots::{LiveReadings, PublishRule, Reading, Spot, SpotLimits, SpotStream, TX_GAP_S};
use std::collections::BTreeMap;

/// Open spots per band. A contest band gave 363 new callsigns a minute, which fills the product's 256 in 42 s.
pub const SKIM_OPEN_SPOTS: usize = 4096;
/// Readings kept per open spot: more than a station calling CQ gives in [`SPOT_SPAN_S`].
pub const SKIM_READINGS_PER_SPOT: usize = 256;
/// A spot covers at most this many seconds: a station heard for longer gets the next one.
pub const SPOT_SPAN_S: f64 = 600.0;
/// Seconds of the stream a transmission may be silent beyond [`TX_GAP_S`] before [`Collector::advance`] closes it.
pub const SETTLE_S: f64 = 2.0;

/// The bounds of the spot stream of one band of a skimmer.
pub fn skim_limits() -> SpotLimits {
    SpotLimits {
        max_open: SKIM_OPEN_SPOTS,
        max_readings: SKIM_READINGS_PER_SPOT,
        max_span_s: Some(SPOT_SPAN_S),
    }
}

/// The correction of the receiver's clock: a positive `ppm` means the receiver reads low (the sign of
/// `tools/cqww/match.py`), so the frequency is `rf_hz · (1 + ppm·10⁻⁶)`.
pub fn corrected_hz(rf_hz: f64, ppm: f64) -> f64 {
    rf_hz * (1.0 + ppm * 1e-6)
}

/// One band of a [`Collector`].
#[derive(Clone, Debug)]
pub struct CollectorBand {
    /// Name, as in [`crate::BandConfig`].
    pub name: String,
    /// Correction of the frequency, ppm ([`corrected_hz`]).
    pub ppm: f64,
}

/// Losses of a band since they were last taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GapCount {
    /// Gaps.
    pub gaps: u64,
    /// Frames lost in the gaps of known length.
    pub lost_frames: u64,
    /// Gaps of unknown length.
    pub unknown: u64,
}

struct Band {
    ppm: f64,
    name: String,
    live: LiveReadings,
    stream: SpotStream,
    clock: ClockMap,
    /// Radio frequency and SNR of the decoded tracks.
    tracks: BTreeMap<u32, (f64, f64)>,
    /// `(stream time from which, name of the source)` of the files, ascending.
    sources: Vec<(f64, String)>,
    gaps: GapCount,
    /// Stream time of the last gap: two gaps with nothing between them are one.
    gap_at: Option<f64>,
    /// Stream time the stations were last looked at for expiry.
    expired_at: f64,
}

impl Band {
    fn source_at(&self, stream_s: f64) -> String {
        self.sources
            .iter()
            .rev()
            .find(|s| s.0 < stream_s)
            .or(self.sources.first())
            .map_or_else(|| "live".to_string(), |s| s.1.clone())
    }
}

/// Turns the events of a set into stations and spots.
pub struct Collector {
    bands: Vec<Band>,
    book: StationBook,
}

impl Collector {
    /// A collector for the bands of a set, in the same order; `max_channels` is the budget of decoders (a band holds at most
    /// that many tracks at once).
    pub fn new(bands: &[CollectorBand], max_channels: usize) -> Collector {
        let bands = bands
            .iter()
            .map(|b| Band {
                ppm: b.ppm,
                name: b.name.clone(),
                // stream times; the clock map is applied to the readings
                live: LiveReadings::with_max_channels(0.0, max_channels),
                stream: SpotStream::with_limits(PublishRule::default(), skim_limits()),
                clock: ClockMap::new(),
                tracks: BTreeMap::new(),
                sources: Vec::new(),
                gaps: GapCount::default(),
                gap_at: None,
                expired_at: 0.0,
            })
            .collect();
        Collector {
            bands,
            book: StationBook::new(),
        }
    }

    /// The clock of a band, to anchor or observe.
    pub fn clock_mut(&mut self, band: usize) -> Option<&mut ClockMap> {
        self.bands.get_mut(band).map(|b| &mut b.clock)
    }

    /// From `from_s` of the stream of a band the frames come from the source `name` (a file name in spots; `live` when never
    /// called).
    pub fn set_source(&mut self, band: usize, from_s: f64, name: &str) {
        if let Some(b) = self.bands.get_mut(band) {
            b.sources.push((from_s, name.to_string()));
            if b.sources.len() > 64 {
                b.sources.remove(0);
            }
        }
    }

    /// The stations.
    pub fn book(&self) -> &StationBook {
        &self.book
    }

    /// The spots of a band that are still open, with what they have now.
    pub fn open_spots(&self, band: usize) -> Vec<Spot> {
        self.bands
            .get(band)
            .map(|b| b.stream.open_spots())
            .unwrap_or_default()
    }

    /// The losses of a band since the last call.
    pub fn take_gaps(&mut self, band: usize) -> GapCount {
        self.bands
            .get_mut(band)
            .map(|b| std::mem::take(&mut b.gaps))
            .unwrap_or_default()
    }

    /// Takes the events of one or more steps. `wpm(band, track)` is the speed of a track decoded now
    /// ([`crate::SkimSet::track_wpm`]); a track that ended takes the speed of its last transmission.
    pub fn events(&mut self, events: &[SetEvent], wpm: impl Fn(usize, u32) -> Option<f64>) {
        let mut ended: BTreeMap<(usize, u32), f64> = BTreeMap::new();
        for e in events {
            if let LiveEvent::Closed { track, tx, .. } = &e.event {
                if let Some(w) = tx.iter().rev().find_map(|t| t.wpm) {
                    ended.insert((e.band, *track), w);
                }
            }
        }
        let mut readings: Vec<Vec<Reading>> = self.bands.iter().map(|_| Vec::new()).collect();
        for e in events {
            let (Some(b), Some(out)) = (self.bands.get_mut(e.band), readings.get_mut(e.band))
            else {
                continue;
            };
            match &e.event {
                LiveEvent::Opened {
                    track,
                    rf_hz: Some(rf),
                    snr_db,
                    ..
                } => {
                    b.tracks.insert(*track, (*rf, *snr_db));
                }
                LiveEvent::Moved {
                    track,
                    rf_hz: Some(rf),
                    ..
                } => {
                    if let Some(t) = b.tracks.get_mut(track) {
                        t.0 = *rf;
                    }
                }
                LiveEvent::Engine(t) => {
                    if let EngineEvent::WordCut { .. } = &t.event {
                        b.live.cut_word(t.track);
                    }
                    if let EngineEvent::Char { ch, .. } = &t.event {
                        if let Some(&(rf, snr)) = b.tracks.get(&t.track) {
                            let w = wpm(e.band, t.track)
                                .or_else(|| ended.get(&(e.band, t.track)).copied());
                            out.extend(b.live.push_char(
                                t.track,
                                ch,
                                rf,
                                Some(snr as f32),
                                w.map(|w| w as f32),
                            ));
                        }
                    }
                }
                LiveEvent::Closed { track, reason, .. } => {
                    // a segment break is not the end of the transmission: the track goes on
                    if *reason != CloseReason::Segment {
                        out.extend(b.live.close_channel(*track));
                        b.tracks.remove(track);
                    }
                }
                LiveEvent::Gap { at_s, lost } => {
                    b.live.discard_all();
                    if lost.is_none() {
                        b.clock.start(*at_s);
                    }
                    // nothing was lost before the first frame
                    if *at_s > 0.0 && b.gap_at != Some(*at_s) {
                        b.gap_at = Some(*at_s);
                        b.gaps.gaps += 1;
                        match lost {
                            Some(n) => b.gaps.lost_frames += n,
                            None => b.gaps.unknown += 1,
                        }
                    }
                }
                LiveEvent::Retune { .. } => b.live.discard_all(),
                _ => {}
            }
        }
        for (k, r) in readings.into_iter().enumerate() {
            self.take(k, r);
        }
    }

    /// Readings of one band in stream time: to Unix time and the corrected frequency, then into the book and the spot stream.
    fn take(&mut self, band: usize, mut readings: Vec<Reading>) {
        let Some(b) = self.bands.get_mut(band) else {
            return;
        };
        readings.sort_by(|a, c| {
            a.t_first
                .total_cmp(&c.t_first)
                .then(a.rf_hz.total_cmp(&c.rf_hz))
                .then_with(|| a.call.cmp(&c.call))
                .then(a.track.cmp(&c.track))
        });
        for mut r in readings {
            let (Some(first), Some(last)) = (b.clock.unix(r.t_first), b.clock.unix(r.t_last))
            else {
                continue;
            };
            r.file = b.source_at(r.t_first);
            r.file_id = b.name.clone();
            r.t_first = first;
            r.t_last = last.max(first);
            r.rf_hz = corrected_hz(r.rf_hz, b.ppm);
            r.rtty |= r.track >= cw_iq::rttyband::RTTY_ID_BASE;
            self.book.add(band, &r);
            b.stream.push_reading(r);
        }
    }

    /// The stream of a band was decoded up to `stream_s`: closes the transmissions and spots that are over and drops the
    /// stations not heard for too long.
    pub fn advance(&mut self, band: usize, stream_s: f64) {
        let Some(b) = self.bands.get_mut(band) else {
            return;
        };
        let readings = b.live.tick(stream_s - SETTLE_S);
        let now = b.clock.unix(stream_s);
        self.take(band, readings);
        if let (Some(now), Some(b)) = (now, self.bands.get_mut(band)) {
            b.stream.tick(now - TX_GAP_S - SETTLE_S);
            // once a second of the stream is often enough for a book of thousands
            if stream_s - b.expired_at >= 1.0 {
                b.expired_at = stream_s;
                self.book.expire(band, now);
            }
        }
    }

    /// The end of the input: closes every transmission and every spot.
    pub fn finish(&mut self) {
        for k in 0..self.bands.len() {
            let readings = self.bands[k].live.finish();
            self.take(k, readings);
            self.bands[k].stream.close_all();
        }
    }

    /// The spots that are over since the last call, with their final number of readings, ordered by band and then as they
    /// were closed.
    pub fn take_spots(&mut self) -> Vec<(usize, Spot)> {
        self.bands
            .iter_mut()
            .enumerate()
            .flat_map(|(k, b)| b.stream.take_closed().into_iter().map(move |s| (k, s)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;
    use cw_iq::decode::TrackEvent;

    const T0: f64 = 1_800_000_000.0;

    fn collector(ppm: f64) -> Collector {
        let mut c = Collector::new(
            &[CollectorBand {
                name: "20m".into(),
                ppm,
            }],
            32,
        );
        c.clock_mut(0).unwrap().anchor(0.0, T0);
        c
    }

    fn opened(track: u32, rf: f64) -> SetEvent {
        SetEvent {
            band: 0,
            event: LiveEvent::Opened {
                track,
                bb_hz: 0.0,
                rf_hz: Some(rf),
                t_first: 0.0,
                snr_db: 20.0,
            },
        }
    }

    fn said(track: u32, t0: f64, text: &str) -> Vec<SetEvent> {
        encode(text)
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(i, token)| {
                let time_s = t0 + 0.2 * i as f64;
                SetEvent {
                    band: 0,
                    event: LiveEvent::Engine(TrackEvent {
                        track,
                        time_s,
                        event: EngineEvent::Char {
                            channel: track,
                            ch: DecodedChar::new(token, time_s, 0.95),
                        },
                    }),
                }
            })
            .collect()
    }

    /// T70.6: what is said after a move is at the new frequency.
    #[test]
    fn a_station_that_moved_is_spotted_at_its_new_frequency() {
        let mut c = collector(0.0);
        let mut ev = vec![opened(1, 14_000_000.0)];
        ev.push(SetEvent {
            band: 0,
            event: LiveEvent::Moved {
                track: 1,
                at_s: 0.5,
                bb_hz: 40.0,
                rf_hz: Some(14_000_040.0),
            },
        });
        ev.extend(said(1, 1.0, "CQ CQ DE SP9ABC SP9ABC K"));
        c.events(&ev, |_, _| None);
        c.finish();
        let spots = c.take_spots();
        assert_eq!(spots.len(), 1);
        assert!((spots[0].1.rf_hz - 14_000_040.0).abs() < 1e-6);
    }

    #[test]
    fn every_transmission_of_an_rtty_track_keeps_its_emission() {
        let mut c = collector(0.0);
        let id = cw_iq::rttyband::RTTY_ID_BASE;
        let mut ev = vec![opened(id, 14_105_000.0)];
        ev.extend(said(id, 1.0, "CQ CQ DE SP9ABC SP9ABC K"));
        c.events(&ev, |_, _| None);
        c.advance(0, 12.0);
        c.events(&said(id, 15.0, "CQ CQ DE DL1XYZ DL1XYZ K"), |_, _| None);
        c.finish();
        let spots = c.take_spots();
        assert_eq!(spots.len(), 2);
        assert!(spots.iter().all(|(_, spot)| spot.rtty));
    }

    #[test]
    fn a_positive_ppm_raises_the_frequency_as_in_match_py() {
        assert!((corrected_hz(14_000_000.0, 23.5) - 14_000_329.0).abs() < 1e-6);
        assert!((corrected_hz(28_000_000.0, 23.5) - 28_000_658.0).abs() < 1e-6);
        assert!((corrected_hz(7_000_000.0, -10.0) - 6_999_930.0).abs() < 1e-6);
        let mut c = collector(23.5);
        let mut ev = vec![opened(1, 14_000_000.0)];
        ev.extend(said(1, 1.0, "CQ CQ DE SP9ABC SP9ABC K"));
        c.events(&ev, |_, _| Some(28.0));
        c.finish();
        let spots = c.take_spots();
        assert_eq!(spots.len(), 1);
        let s = &spots[0].1;
        assert_eq!((s.call.as_str(), s.n_reads, s.cq), ("SP9ABC", 1, true));
        assert!((s.rf_hz - 14_000_329.0).abs() < 1e-6, "{}", s.rf_hz);
        assert!((s.wpm.unwrap() - 28.0).abs() < 1e-6);
        assert_eq!(s.tracks, ["20m:1"]);
        assert!(s.t_first > T0 && s.t_first < T0 + 10.0);
        assert!((c.book().list()[0].rf_hz - 14_000_329.0).abs() < 1e-6);
    }

    /// `n` readings of new calls a minute for `minutes`, and `SP9ABC` once at minute 1 and once 5 minutes later. Returns the
    /// readings counted in each spot of `SP9ABC`.
    fn crowded(limits: SpotLimits, n: usize, minutes: usize) -> Vec<u32> {
        let mut s = SpotStream::with_limits(PublishRule::default(), limits);
        let reading = |call: String, t: f64| Reading {
            call,
            confidence: 0.9,
            rf_hz: 14_010_000.0,
            t_first: t,
            t_last: t + 1.0,
            snr_db: 10.0,
            wpm: None,
            cq: false,
            rtty: false,
            gaps: false,
            file: "live".into(),
            file_id: "20m".into(),
            track: 1,
        };
        let mut seen = Vec::new();
        for m in 0..minutes {
            for i in 0..n {
                let t = T0 + 60.0 * m as f64 + 60.0 * i as f64 / n as f64;
                if i == 0 && (m == 1 || m == 6) {
                    s.push_reading(reading("SP9ABC".into(), t));
                }
                s.push_reading(reading(format!("K{}A{}", m, i), t));
                if i % 60 == 0 {
                    s.tick(t);
                }
            }
            seen.extend(s.take_closed().into_iter().filter(|x| x.call == "SP9ABC"));
        }
        s.close_all();
        seen.extend(s.take_closed().into_iter().filter(|x| x.call == "SP9ABC"));
        seen.iter().map(|x| x.n_reads).collect()
    }

    /// 363 new callsigns a minute on one band. With the product's 256 open spots (the old limit) the station waiting for its
    /// second reading is pushed out after 42 s and read twice as a new one; with the skimmer's limits both readings join.
    #[test]
    fn a_crowded_band_does_not_push_out_a_station_waiting_for_another_reading() {
        let old = SpotLimits {
            max_open: cw_spots::MAX_OPEN_SPOTS,
            ..skim_limits()
        };
        assert_eq!(crowded(old, 363, 14), [1, 1], "the old limit loses it");
        assert_eq!(crowded(skim_limits(), 363, 14), [2]);
    }

    #[test]
    fn a_gap_is_counted_once_and_a_silence_starts_a_new_time() {
        let mut c = collector(0.0);
        let gap = |at_s, lost| SetEvent {
            band: 0,
            event: LiveEvent::Gap { at_s, lost },
        };
        c.events(&[gap(5.0, Some(100)), gap(8.0, None)], |_, _| None);
        c.events(&[gap(8.0, None)], |_, _| None);
        assert_eq!(
            c.take_gaps(0),
            GapCount {
                gaps: 2,
                lost_frames: 100,
                unknown: 1
            }
        );
        assert_eq!(c.take_gaps(0), GapCount::default());
        c.set_source(0, 0.0, "a.wav");
        c.clock_mut(0).unwrap().anchor(8.0, T0 + 1000.0);
        c.set_source(0, 8.0, "b.wav");
        let mut ev = vec![opened(2, 14_010_000.0)];
        ev.extend(said(2, 9.0, "TEST SP9ABC"));
        c.events(&ev, |_, _| None);
        c.advance(0, 30.0);
        assert_eq!(c.book().list().len(), 1);
        assert_eq!(c.open_spots(0).len(), 1);
        c.finish();
        let s = c.take_spots().remove(0).1;
        assert_eq!(s.file, "b.wav");
        assert!(s.t_first > T0 + 1000.0);
    }
}
