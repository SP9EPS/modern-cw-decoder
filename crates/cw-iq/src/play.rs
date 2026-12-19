//! The playback of the results of an [`crate::job::IqJob`] (T43.4b, M43): the events of the engines of the tracks, in the time of
//! the file, become the events of a live multi-signal session, so that the windows of the program and the page show them as they
//! show the channels of a recording: [`Plan::build`] orders them, turns the stretches in which a track speaks into channels (at
//! most `max_channels` at a time, the strongest tracks win), adds the status every half second; a [`Player`] hands them out up to
//! a time of the file and can start again from the beginning (a jump back, a jump to another place).
//!
//! The rules (the same in both editions, `docs/SPEC.md`): a track that stops for longer than [`LINGER_S`] closes its channel and
//! the next time it speaks it is a new channel; a channel opens with the first character it speaks; when more than `max_channels`
//! would be open, the weakest is closed at that moment (lowest `snr_db_mean`, the higher track number loses a tie) or the new one is
//! not shown (it is a trace on the waterfall only). Nothing is decided by the order in which the events arrived.

use crate::decode::{TrackEvent, TxLine};
use crate::scan::TrackLine;
use cw_core::token::SPACE;
use cw_engine::engine::SILENCE_DBFS;
use cw_engine::{ChannelInfo, EngineEvent};
use std::collections::BTreeMap;

/// A channel closes this long after the last character its track spoke, seconds (the engine's silence timeout of a live channel).
pub const LINGER_S: f64 = 10.0;
/// The status comes every this many seconds of the file, as the engine's worker sends it.
pub const STATUS_STEP_S: f64 = 0.5;

/// One event of the plan.
#[derive(Clone, Debug)]
struct Item {
    t: f64,
    rank: u8,
    track: u32,
    seq: usize,
    ev: EngineEvent,
}

/// A stretch in which one track speaks: a channel.
#[derive(Clone, Debug)]
struct Seg {
    track: u32,
    start: f64,
    /// Time of the last character that is not a space.
    last: f64,
    /// When the channel closes (after `last`, or earlier when a stronger track pushes it out).
    close: f64,
    snr: f64,
    shown: bool,
    channel: u32,
}

/// The events of a file in the order of playing.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    items: Vec<Item>,
    /// Channels that are shown (stretches of speaking that got a channel).
    pub channels: usize,
    /// Stretches of speaking that were not shown because stronger ones had the channels.
    pub left_out: usize,
}

fn rank_of(ev: &EngineEvent) -> u8 {
    match ev {
        EngineEvent::ChannelOpened { .. } => 0,
        EngineEvent::Char { .. } => 1,
        EngineEvent::Revision { .. } => 2,
        EngineEvent::ZoneWarnings { .. } => 3,
        EngineEvent::CallCandidate(_) => 4,
        EngineEvent::ChannelClosed { .. } => 5,
        _ => 6,
    }
}

impl Plan {
    /// Builds the plan from the events of the job (`events`, any order between tracks, the order of a track as it came), the tracks
    /// that were decoded (`tracks`: the radio frequency and the strength) and the transmissions (`tx`: the speed of a channel), for
    /// at most `max_channels` channels at a time (0 is taken as 1).
    pub fn build(
        events: &[TrackEvent],
        tracks: &[TrackLine],
        tx: &[TxLine],
        max_channels: usize,
    ) -> Plan {
        let max = max_channels.max(1);
        // the events of every track, in the order they came
        let mut by_track: BTreeMap<u32, Vec<&TrackEvent>> = BTreeMap::new();
        for e in events {
            by_track.entry(e.track).or_default().push(e);
        }
        let info: BTreeMap<u32, &TrackLine> = tracks.iter().map(|t| (t.id, t)).collect();
        // the stretches in which a track speaks
        let mut segs: Vec<Seg> = Vec::new();
        for (&track, evs) in &by_track {
            let snr = info.get(&track).map_or(0.0, |t| t.snr_db_mean);
            // the times the engine closed the track's channel: a stretch of speaking ends at the first of them after its last character
            let mut closes: Vec<f64> = evs
                .iter()
                .filter_map(|e| match e.event {
                    EngineEvent::ChannelClosed { time_s, .. } => Some(time_s),
                    _ => None,
                })
                .collect();
            closes.sort_by(f64::total_cmp);
            let mut times: Vec<f64> = evs
                .iter()
                .filter_map(|e| match &e.event {
                    EngineEvent::Char { ch, .. } if ch.token != SPACE => Some(ch.time_s),
                    _ => None,
                })
                .collect();
            times.sort_by(f64::total_cmp);
            let mut cur: Option<Seg> = None;
            for t in times {
                match &mut cur {
                    Some(s) if t - s.last <= LINGER_S => s.last = t,
                    _ => {
                        if let Some(s) = cur.take() {
                            segs.push(s);
                        }
                        cur = Some(Seg {
                            track,
                            start: t,
                            last: t,
                            close: t,
                            snr,
                            shown: false,
                            channel: 0,
                        });
                    }
                }
            }
            if let Some(s) = cur.take() {
                segs.push(s);
            }
            for s in segs.iter_mut().filter(|s| s.track == track) {
                s.close = s.last + LINGER_S;
                if let Some(&c) = closes.iter().find(|&&c| c >= s.last) {
                    s.close = s.close.min(c);
                }
            }
        }
        segs.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.track.cmp(&b.track)));
        // the channels: at most `max` open at a time, the strongest tracks win
        let mut open: Vec<usize> = Vec::new();
        let mut left_out = 0;
        for i in 0..segs.len() {
            let now = segs[i].start;
            open.retain(|&j| segs[j].close > now);
            if open.len() >= max {
                // the weakest: lowest strength, the higher track number loses a tie
                let weakest = open
                    .iter()
                    .copied()
                    .min_by(|&a, &b| {
                        segs[a]
                            .snr
                            .total_cmp(&segs[b].snr)
                            .then(segs[b].track.cmp(&segs[a].track))
                    })
                    .unwrap_or(0);
                let stronger = segs[i]
                    .snr
                    .total_cmp(&segs[weakest].snr)
                    .then(segs[weakest].track.cmp(&segs[i].track))
                    .is_gt();
                if !stronger {
                    left_out += 1;
                    continue;
                }
                segs[weakest].close = now;
                open.retain(|&j| j != weakest);
            }
            segs[i].shown = true;
            open.push(i);
        }
        for (next, s) in segs.iter_mut().filter(|s| s.shown).enumerate() {
            s.channel = next as u32;
        }
        let shown: Vec<&Seg> = segs.iter().filter(|s| s.shown).collect();
        let mut items: Vec<Item> = Vec::new();
        let mut seq = 0usize;
        let freq_of = |track: u32| info.get(&track).map_or(0.0, |t| t.rf_hz.unwrap_or(t.bb_hz));
        let seg_at = |track: u32, t: f64| -> Option<&Seg> {
            shown
                .iter()
                .copied()
                .filter(|s| s.track == track && t >= s.start - LINGER_S && t <= s.close)
                .min_by(|a, b| (t - a.start).abs().total_cmp(&(t - b.start).abs()))
        };
        for s in &shown {
            let mut push = |t: f64, ev: EngineEvent, items: &mut Vec<Item>| {
                items.push(Item {
                    t,
                    rank: rank_of(&ev),
                    track: s.track,
                    seq,
                    ev,
                });
                seq += 1;
            };
            push(
                s.start,
                EngineEvent::ChannelOpened {
                    channel: s.channel,
                    freq_hz: freq_of(s.track),
                    time_s: s.start,
                },
                &mut items,
            );
            push(
                s.close,
                EngineEvent::ChannelClosed {
                    channel: s.channel,
                    time_s: s.close,
                },
                &mut items,
            );
        }
        for e in events {
            let track = e.track;
            match &e.event {
                EngineEvent::Char { ch, .. } => {
                    // a space before the first character of a stretch belongs to nobody
                    let Some(s) = seg_at(track, ch.time_s)
                        .filter(|s| ch.time_s >= s.start - 1e-9 && ch.time_s <= s.close)
                    else {
                        continue;
                    };
                    let mut ev = e.event.clone();
                    if let EngineEvent::Char { channel, .. } = &mut ev {
                        *channel = s.channel;
                    }
                    items.push(Item {
                        t: ch.time_s,
                        rank: 1,
                        track,
                        seq,
                        ev,
                    });
                    seq += 1;
                }
                EngineEvent::Revision { t_end, .. } | EngineEvent::ZoneWarnings { t_end, .. } => {
                    let Some(s) = seg_at(track, *t_end) else {
                        continue;
                    };
                    let mut ev = e.event.clone();
                    match &mut ev {
                        EngineEvent::Revision { channel, .. }
                        | EngineEvent::ZoneWarnings { channel, .. } => *channel = s.channel,
                        _ => {}
                    }
                    items.push(Item {
                        t: *t_end,
                        rank: rank_of(&ev),
                        track,
                        seq,
                        ev,
                    });
                    seq += 1;
                }
                EngineEvent::CallCandidate(c) => {
                    let Some(s) = seg_at(track, c.t_last) else {
                        continue;
                    };
                    let mut c = c.clone();
                    c.channel = s.channel;
                    let f = freq_of(track);
                    c.freq_min_hz = f;
                    c.freq_max_hz = f;
                    items.push(Item {
                        t: c.t_last,
                        rank: 4,
                        track,
                        seq,
                        ev: EngineEvent::CallCandidate(c),
                    });
                    seq += 1;
                }
                _ => {}
            }
        }
        // the status: the open channels, their speed and the silence since the last character
        let speeds: BTreeMap<u32, Vec<(f64, f64, f32)>> = {
            let mut m: BTreeMap<u32, Vec<(f64, f64, f32)>> = BTreeMap::new();
            for t in tx {
                if let Some(w) = t.wpm {
                    m.entry(t.track)
                        .or_default()
                        .push((t.t_start, t.t_end, w as f32));
                }
            }
            for v in m.values_mut() {
                v.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            m
        };
        let mut chars_at: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        for it in &items {
            if let EngineEvent::Char { channel, ch } = &it.ev {
                if ch.token != SPACE {
                    chars_at.entry(*channel).or_default().push(ch.time_s);
                }
            }
        }
        for v in chars_at.values_mut() {
            v.sort_by(f64::total_cmp);
        }
        if let (Some(t0), Some(t1)) = (
            shown.iter().map(|s| s.start).min_by(f64::total_cmp),
            shown.iter().map(|s| s.close).max_by(f64::total_cmp),
        ) {
            let n = ((t1 - t0) / STATUS_STEP_S).floor() as usize + 1;
            for k in 0..=n {
                let g = (t0 / STATUS_STEP_S).ceil() * STATUS_STEP_S + k as f64 * STATUS_STEP_S;
                if g > t1 + STATUS_STEP_S {
                    break;
                }
                let channels: Vec<ChannelInfo> = shown
                    .iter()
                    .filter(|s| s.start <= g && g < s.close)
                    .map(|s| {
                        let wpm = speeds.get(&s.track).and_then(|v| {
                            v.iter()
                                .rev()
                                .find(|(a, _, _)| *a <= g + STATUS_STEP_S)
                                .map(|(_, _, w)| *w)
                        });
                        let silence = chars_at.get(&s.channel).and_then(|v| {
                            let i = v.partition_point(|&t| t <= g);
                            (i > 0).then(|| g - v[i - 1])
                        });
                        ChannelInfo {
                            channel: s.channel,
                            freq_hz: freq_of(s.track),
                            wpm,
                            key_silence_s: silence,
                            snr_db: None,
                        }
                    })
                    .collect();
                items.push(Item {
                    t: g,
                    rank: 6,
                    track: u32::MAX,
                    seq,
                    ev: EngineEvent::Status {
                        stream_time_s: g,
                        channels,
                        recording_s: None,
                        input_peak_dbfs: SILENCE_DBFS,
                    },
                });
                seq += 1;
            }
        }
        items.sort_by(|a, b| {
            a.t.total_cmp(&b.t)
                .then(a.rank.cmp(&b.rank))
                .then(a.track.cmp(&b.track))
                .then(a.seq.cmp(&b.seq))
        });
        Plan {
            channels: shown.len(),
            left_out,
            items,
        }
    }

    /// Time of the first event, seconds (0 for an empty plan).
    pub fn start_s(&self) -> f64 {
        self.items.first().map_or(0.0, |i| i.t)
    }

    /// Time of the last event, seconds (0 for an empty plan).
    pub fn end_s(&self) -> f64 {
        self.items.last().map_or(0.0, |i| i.t)
    }

    /// Number of events with a time up to `t_s` (what a player at `t_s` has handed out).
    pub fn count_until(&self, t_s: f64) -> usize {
        self.items.partition_point(|i| i.t <= t_s)
    }

    /// Number of events.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there is nothing to play.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// A position in a [`Plan`]: [`Player::advance_to`] hands out what lies up to a time of the file.
#[derive(Clone, Debug)]
pub struct Player {
    plan: Plan,
    pos: usize,
    at_s: f64,
}

impl Player {
    /// A player at the beginning of the plan.
    pub fn new(plan: Plan) -> Self {
        Player {
            plan,
            pos: 0,
            at_s: f64::NEG_INFINITY,
        }
    }

    /// The plan that is played.
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// The time up to which the events were handed out (`-inf` before the first call).
    pub fn at_s(&self) -> f64 {
        self.at_s
    }

    /// Hands out, in order, the events with a time up to `t_s` that were not handed out yet. A time before the present one hands
    /// out nothing: to go back, [`Player::rewind`] and reset the state that takes the events.
    pub fn advance_to(&mut self, t_s: f64, mut sink: impl FnMut(&EngineEvent)) {
        while let Some(it) = self.plan.items.get(self.pos) {
            if it.t > t_s {
                break;
            }
            sink(&it.ev);
            self.pos += 1;
        }
        if t_s > self.at_s {
            self.at_s = t_s;
        }
    }

    /// Takes a newer plan (made from more events) and moves on to where the old one was, handing nothing out. Returns `true` when the new
    /// plan has events at or before that time that the old one did not (a revision or a candidate that came late, or a stretch that
    /// began before it): what was handed out is then not what the plan says and the receiver must be emptied and the player
    /// [`Player::rewind`] and advanced again.
    pub fn replace_plan(&mut self, plan: Plan) -> bool {
        let at = self.at_s;
        let stale = at.is_finite() && plan.count_until(at) != self.plan.count_until(at);
        self.plan = plan;
        self.pos = 0;
        self.at_s = f64::NEG_INFINITY;
        if at.is_finite() {
            self.advance_to(at, |_| {});
        }
        stale
    }

    /// Back to the beginning: the next [`Player::advance_to`] starts with the first event.
    pub fn rewind(&mut self) {
        self.pos = 0;
        self.at_s = f64::NEG_INFINITY;
    }

    /// Whether everything was handed out.
    pub fn finished(&self) -> bool {
        self.pos >= self.plan.items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;

    fn chr(track: u32, t: f64, c: &str) -> TrackEvent {
        let token = if c == " " {
            SPACE
        } else {
            encode(c).unwrap()[0]
        };
        TrackEvent {
            track,
            time_s: t,
            event: EngineEvent::Char {
                channel: track,
                ch: DecodedChar::new(token, t, 0.9),
            },
        }
    }

    fn line(id: u32, snr: f64) -> TrackLine {
        TrackLine {
            ev: "track".into(),
            id,
            t_first: 0.0,
            t_last: 100.0,
            bb_hz: 1000.0 * f64::from(id),
            bb_min_hz: 0.0,
            bb_max_hz: 0.0,
            rf_hz: Some(7_000_000.0 + 1000.0 * f64::from(id)),
            snr_db_max: snr,
            snr_db_mean: snr,
            hits: 20,
            gaps: vec![],
        }
    }

    fn opened(p: &Plan) -> Vec<(u32, f64)> {
        let mut v = Vec::new();
        let mut pl = Player::new(p.clone());
        pl.advance_to(1e9, |e| {
            if let EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } = e
            {
                v.push((*channel, *freq_hz));
            }
        });
        v
    }

    #[test]
    fn a_pause_longer_than_the_linger_makes_a_new_channel_and_the_radio_frequency_is_the_channels()
    {
        let mut ev = vec![chr(1, 1.0, "C"), chr(1, 2.0, "Q"), chr(1, 3.0, " ")];
        ev.push(chr(1, 40.0, "D"));
        ev.push(chr(1, 41.0, "E"));
        let p = Plan::build(&ev, &[line(1, 10.0)], &[], 4);
        assert_eq!(p.channels, 2);
        assert_eq!(opened(&p), vec![(0, 7_001_000.0), (1, 7_001_000.0)]);
        // the space at 3 s is inside the first stretch, so it is played
        let mut pl = Player::new(p);
        let mut chars = 0;
        pl.advance_to(1e9, |e| {
            chars += usize::from(matches!(e, EngineEvent::Char { .. }))
        });
        assert_eq!(chars, 5);
    }

    #[test]
    fn the_strongest_tracks_have_the_channels_and_a_tie_goes_to_the_lower_track() {
        // three tracks speak together; two channels
        let ev: Vec<TrackEvent> = (1..=3)
            .flat_map(|id| vec![chr(id, 1.0, "A"), chr(id, 2.0, "B")])
            .collect();
        let tracks = [line(1, 10.0), line(2, 20.0), line(3, 10.0)];
        let p = Plan::build(&ev, &tracks, &[], 2);
        assert_eq!(p.channels, 2);
        assert_eq!(p.left_out, 1);
        let freqs: Vec<f64> = opened(&p).iter().map(|x| x.1).collect();
        // track 1 (10 dB) and track 2 (20 dB) are shown, track 3 (10 dB, higher number) is not
        assert!(
            freqs.contains(&7_001_000.0) && freqs.contains(&7_002_000.0),
            "{freqs:?}"
        );
        // a stronger track arriving later pushes the weakest out at that moment
        let late: Vec<TrackEvent> = vec![
            chr(1, 1.0, "A"),
            chr(1, 9.0, "B"),
            chr(2, 5.0, "A"),
            chr(2, 8.0, "B"),
        ];
        let p = Plan::build(&late, &[line(1, 5.0), line(2, 30.0)], &[], 1);
        assert_eq!(p.channels, 2);
        let mut pl = Player::new(p);
        let mut closed = Vec::new();
        pl.advance_to(1e9, |e| {
            if let EngineEvent::ChannelClosed { channel, time_s } = e {
                closed.push((*channel, *time_s));
            }
        });
        assert_eq!(
            closed[0],
            (0, 5.0),
            "the weak one is closed when the strong one starts: {closed:?}"
        );
    }

    #[test]
    fn every_stretch_of_a_track_ends_at_its_own_close_and_a_late_event_makes_the_player_stale() {
        let closed = |t: f64| TrackEvent {
            track: 1,
            time_s: t,
            event: EngineEvent::ChannelClosed {
                channel: 1,
                time_s: t,
            },
        };
        let mut ev = vec![chr(1, 1.0, "C"), chr(1, 2.0, "Q"), closed(4.0)];
        ev.extend([chr(1, 40.0, "D"), chr(1, 41.0, "E"), closed(46.0)]);
        let p = Plan::build(&ev, &[line(1, 10.0)], &[], 4);
        let mut closes = Vec::new();
        Player::new(p.clone()).advance_to(1e9, |e| {
            if let EngineEvent::ChannelClosed { time_s, .. } = e {
                closes.push(*time_s);
            }
        });
        assert_eq!(closes.len(), 2);
        assert!(
            (closes[0] - 4.0).abs() < 1e-9 && (closes[1] - 46.0).abs() < 1e-9,
            "{closes:?}"
        );
        // a revision that comes late, with a time the player has passed
        let mut pl = Player::new(Plan::build(&ev[..2], &[line(1, 10.0)], &[], 4));
        pl.advance_to(5.0, |_| {});
        assert!(!pl.replace_plan(Plan::build(&ev[..2], &[line(1, 10.0)], &[], 4)));
        let mut more = ev[..2].to_vec();
        more.push(chr(1, 3.0, "E"));
        assert!(pl.replace_plan(Plan::build(&more, &[line(1, 10.0)], &[], 4)));
        assert!((pl.at_s() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn the_status_comes_every_half_second_with_the_open_channels() {
        let ev = vec![chr(1, 1.0, "A"), chr(1, 2.0, "B")];
        let p = Plan::build(&ev, &[line(1, 10.0)], &[], 4);
        let mut pl = Player::new(p);
        let mut status: Vec<(f64, usize, Option<f64>)> = Vec::new();
        pl.advance_to(1e9, |e| {
            if let EngineEvent::Status {
                stream_time_s,
                channels,
                ..
            } = e
            {
                status.push((
                    *stream_time_s,
                    channels.len(),
                    channels.first().and_then(|c| c.key_silence_s),
                ));
            }
        });
        assert!(status
            .windows(2)
            .all(|w| (w[1].0 - w[0].0 - 0.5).abs() < 1e-9));
        let at_3 = status.iter().find(|s| (s.0 - 3.0).abs() < 1e-9).unwrap();
        assert_eq!(at_3.1, 1);
        assert!(
            (at_3.2.unwrap() - 1.0).abs() < 1e-9,
            "the silence since the last character: {at_3:?}"
        );
        assert!(pl.finished());
        pl.rewind();
        assert!(!pl.finished());
        assert_eq!(pl.at_s(), f64::NEG_INFINITY);
        assert_eq!(pl.plan().channels, 1);
    }
}
