//! The feed of spots from the decoder's events (M41, T41.4c/T41.7c): characters of a channel with its radio frequency, SNR and speed →
//! [`LiveReadings`] → [`SpotStream`] (the provisional rule of T41.3). No sockets and no clock of its own: the program (`cw-app`) turns the
//! spots into DX-cluster lines for its server, the page (`cw-web`) sends them to the bridge, and both get the same spots.

use std::collections::BTreeMap;

use crate::{LiveReadings, PublishRule, Reading, SpotLine, SpotStream};
use cw_engine::engine::EngineEvent;
use cw_engine::utc::StreamClock;
use cw_rig::{audio_to_rf, Convention, RigState};

/// A spot to publish: what it says and the Unix time of its last reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Fed {
    /// What the spot says.
    pub line: SpotLine,
    /// Unix time of the last reading, seconds.
    pub unix_s: f64,
}

/// What turns an audio tone into a radio frequency: the radio's state and the display convention.
pub struct RfMap<'a> {
    /// The radio's frequency and mode now.
    pub state: &'a RigState,
    /// What its display shows and the pitch.
    pub conv: &'a Convention,
}

/// A change of the radio's frequency by more than this ends every open transmission without a spot, Hz.
const RETUNE_HZ: f64 = 50.0;

/// What the feed keeps of an open channel.
#[derive(Clone, Copy)]
struct Known {
    freq_hz: f64,
    wpm: Option<f32>,
    snr_db: Option<f32>,
}

/// Engine events in, DX-cluster lines out (no sockets).
pub struct SpotsFeed {
    live: LiveReadings,
    stream: SpotStream,
    known: BTreeMap<u32, Known>,
    node: String,
    clock: StreamClock,
    last_qrg_hz: Option<f64>,
}

/// The part of a callsign that names the station (`DL/SP9ABC/P` and `SP9ABC` are one station): its longest part between slashes.
fn base_call(c: &str) -> &str {
    c.split('/').max_by_key(|p| p.len()).unwrap_or(c)
}

impl SpotsFeed {
    /// A feed for the node `node` (already cleaned, see `cw_spots::clean_node`); `clock` is the clock of the stream, or
    /// the Unix time of stream time 0.
    pub fn new(node: &str, clock: impl Into<StreamClock>) -> Self {
        let clock = clock.into();
        Self {
            live: LiveReadings::new(clock.clone()),
            stream: SpotStream::new(PublishRule::provisional()),
            known: BTreeMap::new(),
            node: node.to_string(),
            clock,
            last_qrg_hz: None,
        }
    }

    /// Starts over for a new stream (a new capture: stream time begins at 0 of `clock`, channel numbers begin again):
    /// every open transmission and spot is forgotten.
    pub fn reset(&mut self, clock: impl Into<StreamClock>) {
        *self = Self::new(&self.node.clone(), clock);
    }

    /// The clock of the same stream knows more now: the receiver came back after an outage (T44.41). Nothing open is forgotten.
    pub fn set_clock(&mut self, clock: StreamClock) {
        self.live.set_clock(clock.clone());
        self.clock = clock;
    }

    /// Takes one engine event. `rf` is the radio frequency map (`None` = no usable frequency: characters are dropped), `own_tx(t)`
    /// tells whether stream time `t` is the operator's own transmission (those characters are dropped too). Returns the spots to publish.
    pub fn event(
        &mut self,
        ev: &EngineEvent,
        rf: Option<&RfMap>,
        own_tx: impl Fn(f64) -> bool,
    ) -> Vec<Fed> {
        let mut readings = Vec::new();
        let mut now = None;
        // the radio was retuned: what was heard before and after is not one signal, so no transmission goes on across it
        if let Some(rf) = rf {
            if self
                .last_qrg_hz
                .is_some_and(|q| (q - rf.state.freq_hz).abs() > RETUNE_HZ)
            {
                self.live.discard_all();
            }
            self.last_qrg_hz = Some(rf.state.freq_hz);
        }
        match ev {
            EngineEvent::Status {
                stream_time_s,
                channels,
                ..
            } => {
                // channels that are not listed any more are closed (their `ChannelClosed` ended their transmission)
                self.known = channels
                    .iter()
                    .map(|c| {
                        (
                            c.channel,
                            Known {
                                freq_hz: c.freq_hz,
                                wpm: c.wpm,
                                snr_db: c.snr_db,
                            },
                        )
                    })
                    .collect();
                now = Some(*stream_time_s);
            }
            EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } => {
                self.known.entry(*channel).or_insert(Known {
                    freq_hz: *freq_hz,
                    wpm: None,
                    snr_db: None,
                });
            }
            EngineEvent::Char { channel, ch } => {
                if let (Some(rf), Some(info)) = (rf, self.known.get(channel)) {
                    if !own_tx(ch.time_s) {
                        // a tone the conversion refuses (outside the radio's range, a mode that is not CW) is no spot
                        if let Ok(hz) = audio_to_rf(rf.state, info.freq_hz, rf.conv) {
                            readings.extend(self.live.push_char(
                                *channel,
                                ch,
                                hz,
                                info.snr_db,
                                info.wpm,
                            ));
                        }
                    }
                }
            }
            // the spots wait for the second opinion (T67.16)
            EngineEvent::FinalText {
                channel, t, chars, ..
            } => readings.extend(self.live.final_text(*channel, *t, chars)),
            EngineEvent::WordCut { channel, .. } => self.live.cut_word(*channel),
            EngineEvent::ChannelClosed { channel, .. } => {
                readings.extend(self.live.close_channel(*channel));
                self.known.remove(channel);
            }
            _ => {}
        }
        if let Some(t) = now {
            readings.extend(self.live.tick(t));
            self.stream.tick(self.clock.at(t));
        }
        self.publish(readings)
    }

    /// Readings made elsewhere (the band mode of an SDR, whose tracks have an exact radio frequency of their own and no radio) go through
    /// the same rule as the readings of [`Self::event`]: the operator's own callsign is left out, the stream decides what is a spot.
    /// `now_unix` is the Unix time now, to close the spots that have not been heard for long.
    pub fn readings(&mut self, readings: Vec<Reading>, now_unix: Option<f64>) -> Vec<Fed> {
        if let Some(t) = now_unix {
            self.stream.tick(t);
        }
        self.publish(readings)
    }

    /// Sorts readings by time and passes them to the spot stream.
    fn publish(&mut self, mut readings: Vec<Reading>) -> Vec<Fed> {
        readings.sort_by(|a, b| a.t_first.total_cmp(&b.t_first));
        let mut out = Vec::new();
        for r in readings {
            // the operator's own callsign is no spot (a monitor or a second receiver hears the own CQ)
            if base_call(&r.call) == base_call(&self.node) {
                continue;
            }
            let pr = self.stream.push_reading(r);
            for p in pr {
                out.push(Fed {
                    line: p.line,
                    unix_s: p.spot.t_last,
                });
            }
        }
        out
    }
}
