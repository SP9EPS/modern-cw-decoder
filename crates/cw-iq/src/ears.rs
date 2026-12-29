//! The own reception of the whole slice of a band for the Chaser (FUNC2.6): takes the events of [`crate::live`] into a Radar of radio
//! frequencies and, with what the detector sees, into the memory of [`cw_lang::reception`]. It only reads the events; the decoding is
//! the same with and without it, apart from the frequencies the caller asks to decode first ([`LiveBand::set_wanted`]).

use crate::live::{CloseReason, LiveBand, LiveEvent};
use crate::rttyband::RTTY_ID_BASE;
use cw_engine::utc::Ages;
use cw_engine::EngineEvent;
use cw_lang::chase::Station;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::radar::{RadarBoard, RttyParams};
use cw_lang::reception::{Coverage, HeardRow, Reception, Spot};
use cw_lang::reread::Judged;
use cw_lang::txgate::{TxGate, TxSource};
use std::collections::BTreeMap;

/// Seconds of the stream between two looks at the band; the chooser needs no more and a look costs more than an event.
pub const LOOK_EVERY_S: f64 = 0.5;
/// The own transmissions are remembered for this long, seconds: longer than the decoder holds a character back.
const OWN_KEEP_S: f64 = 60.0;

/// Rows of the inner Radar: every decoder and as many tracks that closed a moment ago.
const EARS_ROWS: usize = 128;

#[derive(Clone, Copy, Debug)]
struct Open {
    bb_hz: f64,
    snr_db: f64,
    /// Time of the last event.
    last_s: f64,
}

/// The ears of the Chaser on mode "Band".
#[derive(Clone, Debug)]
pub struct BandEars {
    cw: RadarBoard,
    rtty: RadarBoard,
    open: BTreeMap<u32, Open>,
    /// How far the second opinion has judged the text of each track.
    judged: Judged,
    center_hz: Option<f64>,
    reception: Reception,
    looked_s: Option<f64>,
    /// The operator transmitted since the last look.
    sent: bool,
    /// When the operator transmitted, in the time of the stream: the receiver has the own signal then.
    tx: TxGate,
    /// How old what was heard is, by the clock.
    ages: Ages,
}

impl Default for BandEars {
    fn default() -> Self {
        let mut rtty = RadarBoard::new();
        rtty.set_rtty(Some(RttyParams {
            baud: 45.45,
            shift_hz: 170.0,
        }));
        let mut cw = RadarBoard::new();
        cw.set_max_rows(EARS_ROWS);
        rtty.set_max_rows(EARS_ROWS);
        BandEars {
            cw,
            rtty,
            open: BTreeMap::new(),
            judged: Judged::default(),
            center_hz: None,
            reception: Reception::new(),
            looked_s: None,
            sent: false,
            tx: TxGate::new(),
            ages: Ages::default(),
        }
    }
}

impl BandEars {
    /// Ears for a stream whose centre is `center_hz` (nothing is gathered while it is not known).
    pub fn new(center_hz: Option<f64>) -> Self {
        BandEars {
            center_hz,
            ..BandEars::default()
        }
    }

    /// The ages by the clock of the stream, for a receiver that was away.
    pub fn set_ages(&mut self, ages: Ages) {
        self.ages = ages;
    }

    /// The format of the exchange and the own callsign, as for the Radar.
    pub fn configure(&mut self, format: ExchangeFormat, own_call: &str) {
        self.cw.configure(format.clone(), own_call);
        self.rtty.configure(format, own_call);
    }

    fn board(&mut self, track: u32) -> &mut RadarBoard {
        if track >= RTTY_ID_BASE {
            &mut self.rtty
        } else {
            &mut self.cw
        }
    }

    /// The tracks are gone (a gap, a retune): what was read stays in the memory.
    fn forget_tracks(&mut self) {
        self.open.clear();
        self.judged = Judged::default();
        self.cw.reset();
        self.rtty.reset();
    }

    /// Takes one event of the band.
    pub fn apply(&mut self, ev: &LiveEvent) {
        // what the receiver hears while the operator transmits is that transmission: no station gets its text
        if let LiveEvent::Engine(t) = ev {
            let own = match &t.event {
                EngineEvent::Char { ch, .. } => self.tx.covers(ch.time_s),
                EngineEvent::CallCandidate(c) => self.tx.overlaps(c.t_first, c.t_last),
                _ => false,
            };
            if own {
                return;
            }
        }
        match ev {
            LiveEvent::Opened {
                track,
                bb_hz,
                t_first,
                snr_db,
                ..
            } => {
                self.judged.open(*track);
                self.board(*track).on_opened(*track, *bb_hz, *t_first);
                self.open.insert(
                    *track,
                    Open {
                        bb_hz: *bb_hz,
                        snr_db: *snr_db,
                        last_s: *t_first,
                    },
                );
            }
            // the look at the band every second gives the row its new tone
            LiveEvent::Moved { track, bb_hz, .. } => {
                if let Some(o) = self.open.get_mut(track) {
                    o.bb_hz = *bb_hz;
                }
            }
            LiveEvent::Engine(t) => {
                if let Some(o) = self.open.get_mut(&t.track) {
                    o.last_s = o.last_s.max(t.time_s);
                }
                match &t.event {
                    EngineEvent::Char { ch, .. } => {
                        let waits = self.judged.hear(t.track, ch.time_s);
                        self.board(t.track).hear(t.track, ch, waits);
                    }
                    EngineEvent::WordCut { time_s, .. } => {
                        let waits = self.judged.awaits(t.track);
                        let cut = cw_core::decoder::DecodedChar::word_cut(*time_s);
                        self.board(t.track).hear(t.track, &cut, waits);
                    }
                    EngineEvent::CallCandidate(c) if self.judged.covers(t.track, c.t_last) => {}
                    EngineEvent::CallCandidate(c) => {
                        let waits = self.judged.awaits(t.track);
                        self.board(t.track).on_candidate(c, waits);
                    }
                    // the rows say what the second opinion reads (T67.16)
                    EngineEvent::FinalText {
                        t: upto,
                        chars,
                        calls,
                        ..
                    } => {
                        let (mut chars, mut calls) = (chars.clone(), calls.clone());
                        self.judged
                            .final_text(t.track, *upto, &mut chars, &mut calls);
                        self.board(t.track)
                            .final_text(t.track, *upto, &chars, &calls);
                    }
                    _ => {}
                }
            }
            LiveEvent::Closed { track, reason, tx } => {
                // the same track goes on in a new decoder
                if *reason == CloseReason::Segment {
                    return;
                }
                if let Some(o) = self.open.remove(track) {
                    let end = tx.last().map_or(o.last_s, |x| x.t_end);
                    self.board(*track).on_closed(*track, end);
                    self.judged.close(*track, end);
                }
            }
            LiveEvent::Gap { .. } => self.forget_tracks(),
            LiveEvent::Retune { center_hz, .. } => {
                self.forget_tracks();
                self.center_hz = Some(*center_hz);
            }
            LiveEvent::Skipped { .. } | LiveEvent::RttyInfo { .. } => {}
        }
    }

    /// To be called after the events of every step were taken: looks at the band every [`LOOK_EVERY_S`] and says whether it looked, so
    /// that the caller asks for the stations only then. `transmitting` while the operator sends, when the receiver does not hear the
    /// band; a step with it spoils the listening of the whole look.
    pub fn observe(&mut self, band: &LiveBand, transmitting: bool, spots: &[Spot]) -> bool {
        let now = band.time_s();
        self.sent |= transmitting;
        self.tx.report(TxSource::Radio, now, transmitting);
        self.tx.prune_before(now - OWN_KEEP_S);
        // the time only goes back with another stream
        if self
            .looked_s
            .is_some_and(|t| (0.0..LOOK_EVERY_S).contains(&(now - t)))
        {
            return false;
        }
        self.looked_s = Some(now);
        let transmitting = std::mem::take(&mut self.sent);
        for (rtty, board) in [(false, &mut self.cw), (true, &mut self.rtty)] {
            let items = self
                .open
                .iter()
                .filter(|(t, _)| (**t >= RTTY_ID_BASE) == rtty)
                .map(|(t, o)| (*t, o.bb_hz, None, Some(o.snr_db as f32), None));
            board.on_status(now, items);
        }
        let Some(center) = self.center_hz else {
            return true;
        };
        let khz = |bb: f64| (center + bb) / 1000.0;
        let rows = self.rows(now);
        let (lo, hi) = band.window_bb_hz();
        let coverage = Coverage {
            range_khz: (khz(lo), khz(hi)),
            undecoded_khz: band
                .signals()
                .iter()
                .filter(|s| !s.decoded)
                .map(|s| khz(s.bb_hz))
                .collect(),
        };
        self.reception
            .observe(now, &rows, (!transmitting).then_some(&coverage), spots);
        true
    }

    /// The rows of the inner Radar at `now_s` with their radio frequencies as the receiver measures them; none while the centre is not
    /// known.
    pub fn rows(&self, now_s: f64) -> Vec<HeardRow> {
        let Some(center) = self.center_hz else {
            return Vec::new();
        };
        let more = |t: f64, now: f64| self.ages.more(t, now);
        self.cw
            .rows_aged(now_s, true, &more)
            .into_iter()
            .chain(self.rtty.rows_aged(now_s, true, &more))
            .map(|row| HeardRow {
                freq_khz: (center + row.freq_hz) / 1000.0,
                row,
            })
            .collect()
    }

    /// The baseband frequencies to give to [`LiveBand::set_wanted`]: the multipliers of the spots.
    pub fn wanted_bb_hz(&self, spots: &[Spot]) -> Vec<f64> {
        let Some(center) = self.center_hz else {
            return Vec::new();
        };
        self.reception
            .wanted_khz(spots)
            .into_iter()
            .map(|f| f * 1000.0 - center)
            .collect()
    }

    /// The stations for the Chaser (see [`Reception::stations`]).
    pub fn stations(
        &self,
        now_s: f64,
        spots: &[Spot],
        this_band: impl Fn(f64) -> bool,
    ) -> Vec<Station> {
        self.reception.stations(now_s, spots, this_band)
    }

    /// The memory (the correction of the clock).
    pub fn reception(&self) -> &Reception {
        &self.reception
    }
}
