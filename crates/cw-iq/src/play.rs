//! The playback of the results of an [`crate::job::IqJob`] (T43.4b, M43): the events of the engines of the tracks, in the time of
//! the file, become the events of a live multi-signal session, so that the windows of the program and the page show them as they
//! show the channels of a recording: [`Plan::build`] orders them, turns the stretches in which a track speaks into channels (at
//! most `max_channels` at a time, the strongest tracks win), adds the status every half second; a [`Player`] hands them out up to
//! a time of the file and can start again from the beginning (a jump back, a jump to another place).
//!
//! The rules (the same in both editions, `docs/SPEC.md`): a track that stops for longer than [`LINGER_S`] closes its channel and
//! the next time it speaks it is a new channel; a channel opens with the first character it speaks; when more than `max_channels`
//! would be open, the weakest is closed at that moment (lowest `snr_db_mean`, the higher track number loses a tie) or the new one is
//! not shown (it is a trace on the waterfall only). Nothing is decided by the order in which the events arrived. The final text of a track with a
//! second opinion is divided among its channels, and each of them has an empty one at its opening: it says that there will be one.

use crate::decode::{TrackEvent, TxLine};
use crate::scan::TrackLine;
use cw_core::decoder::DecodedChar;
use cw_core::token::SPACE;
use cw_engine::engine::SILENCE_DBFS;
use cw_engine::{ChannelInfo, EngineEvent};
use cw_lang::CallCandidate;
use std::collections::BTreeMap;

/// A channel closes this long after the last character its track spoke, seconds (the engine's silence timeout of a live channel).
pub const LINGER_S: f64 = 10.0;
/// A character that the second opinion put before the first one of a channel stands at most this much earlier, seconds.
const ADDED_BEFORE_S: f64 = 1e-4;
/// A letter that the second opinion put in the place of a space before the first letter of a channel stands at most this much before it, seconds: a longer
/// pause ends the transmission.
const LEAD_S: f64 = cw_lang::over::OVER_GAP_S;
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

/// For a run that was stopped: what the second opinion has not judged of each track in `events` (all events of the job), as a last final text that says what
/// was read first. Whoever waits for the second opinion then has that rest too (the list of callsigns, the notes). Empty when every track has come to its
/// end, and without a second opinion.
pub fn unjudged_rest(events: &[TrackEvent]) -> Vec<TrackEvent> {
    let mut rests: BTreeMap<u32, Rest> = BTreeMap::new();
    for e in events {
        if let EngineEvent::FinalText { t, calls, .. } = &e.event {
            let r = rests.entry(e.track).or_default();
            r.upto = r.upto.max(*t);
            r.numbers
                .extend(calls.iter().map(|c| (c.text.as_str(), c.id)));
        }
    }
    for e in events {
        let Some(r) = rests.get_mut(&e.track) else {
            continue;
        };
        match &e.event {
            EngineEvent::Char { ch, .. } if r.is_after(ch.time_s) => r.chars.push(ch.clone()),
            EngineEvent::WordCut { time_s, start, .. } if *start && r.is_after(*time_s) => {
                r.chars.push(DecodedChar::word_cut(*time_s));
            }
            EngineEvent::CallCandidate(c) if r.is_after(c.t_last) => r.calls.push(c.clone()),
            _ => {}
        }
    }
    let rests = rests.into_iter();
    rests.filter_map(|(track, r)| r.event(track)).collect()
}

/// What of a track is not judged ([`unjudged_rest`]).
struct Rest<'a> {
    /// The text is judged up to this time.
    upto: f64,
    /// The numbers of the callsigns of the final text.
    numbers: BTreeMap<&'a str, u32>,
    /// What was read first, after that time.
    chars: Vec<DecodedChar>,
    calls: Vec<CallCandidate>,
}

impl Default for Rest<'_> {
    fn default() -> Self {
        Rest {
            upto: f64::NEG_INFINITY,
            numbers: BTreeMap::new(),
            chars: Vec::new(),
            calls: Vec::new(),
        }
    }
}

impl Rest<'_> {
    fn is_after(&self, t: f64) -> bool {
        t > self.upto + 1e-6
    }

    /// The last final text of the track.
    fn event(mut self, track: u32) -> Option<TrackEvent> {
        self.number_calls();
        let t = self.chars.last()?.time_s;
        Some(TrackEvent {
            track,
            time_s: t,
            event: EngineEvent::FinalText {
                channel: track,
                t,
                chars: self.chars,
                calls: self.calls,
            },
        })
    }

    /// The callsigns of the first reading have numbers of their own: here each takes that of the same callsign in the final text, or a new one. Two stations
    /// with one number would be one on the list.
    fn number_calls(&mut self) {
        let Some(mut last) = self.numbers.values().max().copied() else {
            return;
        };
        let same = |c: &CallCandidate| Some((c.id, *self.numbers.get(c.text.as_str())?));
        let mut numbers: BTreeMap<u32, u32> = self.calls.iter().filter_map(same).collect();
        for c in &mut self.calls {
            c.id = *numbers.entry(c.id).or_insert_with(|| {
                last = last.saturating_add(1);
                last
            });
        }
    }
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
        EngineEvent::ZoneWarnings { .. } | EngineEvent::WordCut { .. } => 3,
        EngineEvent::FinalText { .. } => 4,
        EngineEvent::CallCandidate(_) => 5,
        EngineEvent::ChannelClosed { .. } => 6,
        _ => 7,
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
        let judged: std::collections::BTreeSet<u32> = events
            .iter()
            .filter(|e| matches!(e.event, EngineEvent::FinalText { .. }))
            .map(|e| e.track)
            .collect();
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
            if judged.contains(&s.track) {
                let first = EngineEvent::FinalText {
                    channel: s.channel,
                    t: s.start - ADDED_BEFORE_S,
                    chars: Vec::new(),
                    calls: Vec::new(),
                };
                push(s.start, first, &mut items);
                // before the first character, which has the same time
                if let Some(x) = items.last_mut() {
                    x.rank = 0;
                }
            }
            push(
                s.close,
                EngineEvent::ChannelClosed {
                    channel: s.channel,
                    time_s: s.close,
                },
                &mut items,
            );
        }
        // how far the text of each track was judged before
        let mut upto: BTreeMap<u32, f64> = BTreeMap::new();
        for e in events {
            let track = e.track;
            match &e.event {
                EngineEvent::FinalText {
                    t, chars, calls, ..
                } => {
                    let before = upto.insert(track, *t).unwrap_or(f64::NEG_INFINITY);
                    // the channels whose text it can say something of
                    let of = shown.iter().filter(|s| {
                        s.track == track && s.start - ADDED_BEFORE_S <= *t && s.close >= before
                    });
                    for s in of {
                        // the time of a letter of this channel; one in the place of a space before the first letter, which is not played, stands right before
                        // that letter
                        let own = |x: f64| {
                            if x >= s.start - ADDED_BEFORE_S {
                                (x <= s.close).then_some(x)
                            } else {
                                (x > s.start - LEAD_S).then_some(s.start - ADDED_BEFORE_S / 10.0)
                            }
                        };
                        let f = freq_of(track);
                        let calls = calls.iter().filter_map(|c| {
                            Some(cw_lang::CallCandidate {
                                channel: s.channel,
                                freq_min_hz: f,
                                freq_max_hz: f,
                                t_last: own(c.t_last)?,
                                ..c.clone()
                            })
                        });
                        let letters = chars.iter().filter_map(|c| {
                            let time_s = own(c.time_s)?;
                            let space_before = c.token == SPACE && c.time_s < s.start;
                            (!space_before).then(|| cw_core::decoder::DecodedChar {
                                time_s,
                                ..c.clone()
                            })
                        });
                        let at = t.clamp(s.start, s.close);
                        let ev = EngineEvent::FinalText {
                            channel: s.channel,
                            t: at,
                            chars: letters.collect(),
                            calls: calls.collect(),
                        };
                        items.push(Item {
                            t: at,
                            rank: rank_of(&ev),
                            track,
                            seq,
                            ev,
                        });
                        seq += 1;
                    }
                }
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
                EngineEvent::WordCut { time_s, start, .. } => {
                    let Some(s) = seg_at(track, *time_s) else {
                        continue;
                    };
                    let t = time_s.min(s.close);
                    items.push(Item {
                        t,
                        rank: rank_of(&e.event),
                        track,
                        seq,
                        ev: EngineEvent::WordCut {
                            channel: s.channel,
                            time_s: t,
                            start: *start,
                        },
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
                        rank: 5,
                        track,
                        seq,
                        ev: EngineEvent::CallCandidate(c),
                    });
                    seq += 1;
                }
                _ => {}
            }
        }
        // a model that failed (FUNC7.8): said once for the file, although every track has its own engine
        if let Some(e) = events
            .iter()
            .filter(|e| matches!(e.event, EngineEvent::DecoderStopped(_)))
            .min_by(|a, b| a.time_s.total_cmp(&b.time_s).then(a.track.cmp(&b.track)))
        {
            items.push(Item {
                t: e.time_s,
                rank: rank_of(&e.event),
                track: e.track,
                seq,
                ev: e.event.clone(),
            });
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
                    rank: 7,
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
    use cw_core::token::{decode, encode};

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
            moves: Vec::new(),
        }
    }

    /// A centre frequency that is typed later gives the tracks their radio frequencies; without one they have none.
    #[test]
    fn a_typed_centre_gives_the_tracks_their_radio_frequencies() {
        let mut tracks = vec![line(1, 10.0), line(2, 20.0)];
        tracks[1].bb_hz = -20_000.0;
        crate::scan::set_center(&mut tracks, Some(7_030_000.0));
        assert!((tracks[1].rf_hz.unwrap() - 7_010_000.0).abs() < 1e-6);
        assert!((tracks[0].rf_hz.unwrap() - 7_030_000.0 - tracks[0].bb_hz).abs() < 1e-6);
        crate::scan::set_center(&mut tracks, None);
        assert!(tracks.iter().all(|t| t.rf_hz.is_none()));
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

    fn call(text: &str, id: u32, t: f64) -> cw_lang::CallCandidate {
        cw_lang::CallCandidate {
            id,
            text: text.into(),
            min_conf: 1.0,
            mean_conf: 1.0,
            seen: 1,
            agree: 1,
            pos_conf: vec![1.0; text.len()],
            t_first: t - 0.5,
            t_last: t,
            status: cw_lang::calltracker::CallStatus::Unknown,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 0.0,
            freq_max_hz: 0.0,
            channel: 77,
        }
    }

    /// The second opinion has judged track 1 up to `t`: `letters` with their times, and the callsigns in them.
    fn judged(t: f64, letters: &[(&str, f64)], calls: Vec<cw_lang::CallCandidate>) -> TrackEvent {
        let of = |(c, t): &(&str, f64)| match chr(1, *t, c).event {
            EngineEvent::Char { ch, .. } => ch,
            _ => unreachable!(),
        };
        TrackEvent {
            track: 1,
            time_s: t,
            event: EngineEvent::FinalText {
                channel: 1,
                t,
                chars: letters.iter().map(of).collect(),
                calls,
            },
        }
    }

    /// What each channel of the plan says, in its order: its raw characters, and its final texts with their callsigns in brackets.
    fn said(plan: Plan) -> Vec<String> {
        let mut said: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        Player::new(plan).advance_to(1e9, |e| {
            let (channel, word) = match e {
                EngineEvent::ChannelOpened { channel, .. } => (*channel, "opened".into()),
                EngineEvent::ChannelClosed { channel, .. } => (*channel, "closed".into()),
                EngineEvent::Char { channel, ch } => (*channel, decode(&[ch.token])),
                EngineEvent::FinalText {
                    channel,
                    chars,
                    calls,
                    ..
                } => {
                    let text = decode(&chars.iter().map(|c| c.token).collect::<Vec<_>>());
                    let of = |c: &cw_lang::CallCandidate| {
                        assert_eq!(c.channel, *channel);
                        assert!((c.freq_min_hz - 7_001_000.0).abs() < 1e-6);
                        format!(" {}", c.text)
                    };
                    let calls: String = calls.iter().map(of).collect();
                    (*channel, format!("[{text}{calls}]"))
                }
                _ => return,
            };
            said.entry(channel).or_default().push(word);
        });
        said.into_values().map(|w| w.join(" ")).collect()
    }

    /// T67.16: the final text of a track goes to the channel that spoke it, with the callsigns; a channel says at its opening that it will have one, and one
    /// of a track without a second opinion never does.
    #[test]
    fn the_final_text_of_a_track_is_divided_among_its_channels() {
        // the track speaks twice, with a pause that makes two channels; the second track has no second opinion
        let spoken = vec![
            chr(1, 1.0, "C"),
            chr(1, 2.0, "Q"),
            chr(1, 40.0, "D"),
            chr(1, 41.0, "E"),
            chr(2, 1.5, "A"),
        ];
        let all = [("C", 1.0), ("Q", 2.0), ("D", 40.0), ("I", 41.0)];
        let calls = || vec![call("DL1ABC", 1, 2.0), call("OK1ABC", 2, 41.0)];
        // the final text of each part, and one that covers both (the second opinion was late)
        let (first, second) = (calls()[..1].to_vec(), calls()[1..].to_vec());
        let apart = [
            judged(0.2, &[], Vec::new()),
            judged(3.5, &all[..2], first),
            judged(42.5, &all[2..], second),
        ];
        let late = [judged(0.2, &[], Vec::new()), judged(42.5, &all, calls())];
        for (finals, last) in [(&apart[..], " []"), (&late[..], "")] {
            let mut ev = spoken.clone();
            ev.extend_from_slice(finals);
            ev.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
            let plan = Plan::build(&ev, &[line(1, 10.0), line(2, 10.0)], &[], 4);
            assert_eq!(plan.channels, 3);
            // the first channel is open for a while after its last character: a later final text says that nothing more came
            let one = format!("opened [] C Q [CQ DL1ABC]{last} closed");
            let others = ["opened A closed", "opened [] D E [DI OK1ABC] closed"];
            assert_eq!(said(plan), [one.as_str(), others[0], others[1]]);
        }
    }

    /// The network wrote a space of its own before the first letter that it read. That space is not played, but the letter that the second opinion puts in its
    /// place is, right before the first one.
    #[test]
    fn a_letter_in_the_place_of_a_space_before_the_first_one_is_played() {
        for gap in [0.0, 0.05, 0.3] {
            let at = 10.0 - gap;
            let mut ev = vec![judged(0.0, &[], Vec::new())];
            ev.extend([chr(1, at, " "), chr(1, 10.0, "K"), chr(1, 10.2, "M")]);
            let all = [("5", at), ("K", 10.0), ("M", 10.2), (" ", 10.2)];
            ev.push(judged(12.0, &all, vec![call("5KM", 1, 10.2)]));
            let plan = Plan::build(&ev, &[line(1, 10.0)], &[], 4);
            let mut times = Vec::new();
            Player::new(plan.clone()).advance_to(1e9, |e| {
                if let EngineEvent::FinalText { chars, .. } = e {
                    times.extend(chars.iter().map(|c| c.time_s));
                }
            });
            assert!(
                times.is_sorted() && (times[0] - 10.0).abs() < 1e-4,
                "{gap}: {times:?}"
            );
            let raw = if gap > 0.0 { "K M" } else { "  K M" };
            let want = format!("opened [] {raw} [5KM  5KM] closed");
            assert_eq!(said(plan), [want], "{gap}");
        }
        // a space there says nothing, and what was sent long before is another transmission
        let mut ev = vec![judged(0.0, &[], Vec::new())];
        ev.extend([chr(1, 9.9, " "), chr(1, 10.0, "K")]);
        let all = [("E", 8.0), (" ", 9.9), ("K", 10.0)];
        ev.push(judged(12.0, &all, vec![call("E", 1, 8.0)]));
        let plan = Plan::build(&ev, &[line(1, 10.0)], &[], 4);
        assert_eq!(said(plan), ["opened [] K [K] closed"]);
    }

    /// T67.69: the marks of a first word without its beginning go with a stopped run into the final text, and to the channel that speaks them.
    #[test]
    fn a_word_without_its_beginning_keeps_its_marks() {
        let mut ev = vec![judged(0.0, &[], Vec::new())];
        for (t, c) in [(1.0, "L"), (1.2, "1")] {
            ev.push(chr(1, t, c));
            ev.push(TrackEvent {
                track: 1,
                time_s: t,
                event: EngineEvent::WordCut {
                    channel: 1,
                    time_s: t,
                    start: true,
                },
            });
        }
        let rest = unjudged_rest(&ev);
        let EngineEvent::FinalText { chars, .. } = &rest[0].event else {
            panic!("{rest:?}");
        };
        let marks: Vec<bool> = chars.iter().map(DecodedChar::is_word_cut).collect();
        assert_eq!(marks, [false, true, false, true]);
        let plan = Plan::build(&ev, &[line(1, 10.0)], &[], 4);
        let starts = plan
            .items
            .iter()
            .filter(|i| matches!(i.ev, EngineEvent::WordCut { start: true, .. }));
        assert_eq!(starts.count(), 2);
    }

    /// A run that was stopped: what the second opinion has not judged stays as it was read first, for whoever waits for the final text.
    #[test]
    fn the_rest_of_a_stopped_run_has_its_first_reading_as_the_final_text() {
        let mut ev = vec![judged(0.0, &[], Vec::new())];
        ev.extend([chr(1, 1.0, "C"), chr(1, 1.2, "Q")]);
        assert_eq!(unjudged_rest(&ev[..1]).len(), 0, "nothing was sent");
        ev.push(judged(3.0, &[("C", 1.0), ("G", 1.2)], Vec::new()));
        assert_eq!(unjudged_rest(&ev).len(), 0, "all is judged");
        let raw_call = |c: cw_lang::CallCandidate| TrackEvent {
            track: 1,
            time_s: c.t_last,
            event: EngineEvent::CallCandidate(c),
        };
        // a callsign of the first reading that has its final text, and one that has not; another track has no second opinion
        ev.push(raw_call(call("K1ABC", 1, 1.2)));
        ev.extend([chr(1, 6.0, "D"), chr(1, 6.2, "E"), chr(2, 6.1, "A")]);
        ev.push(raw_call(call("DL1ABC", 2, 6.2)));
        let rest = unjudged_rest(&ev);
        assert_eq!(rest.len(), 1);
        assert!(rest[0].track == 1 && (rest[0].time_s - 6.2).abs() < 1e-9);
        ev.extend(rest);
        assert_eq!(unjudged_rest(&ev).len(), 0);
        let plan = Plan::build(&ev, &[line(1, 10.0), line(2, 10.0)], &[], 4);
        let want = [
            "opened [] C Q [CG] D E [DE DL1ABC] closed",
            "opened A closed",
        ];
        assert_eq!(said(plan), want);
    }

    /// The two readings number their callsigns each by itself, and the list of the callsigns takes one with the number of another for the same station.
    #[test]
    fn a_callsign_of_the_rest_has_the_number_of_its_station() {
        let named = |text: &str, id: u32, t: f64| {
            let mut c = call(text, 1, t);
            c.id = id;
            c
        };
        let raw_call = |c: CallCandidate| TrackEvent {
            track: 1,
            time_s: c.t_last,
            event: EngineEvent::CallCandidate(c),
        };
        // the final text has two stations; the first reading missed one of them, and read a third one in the rest, badly at first
        let finals = vec![named("K1ABC", 7, 2.0), named("DL1ABC", 8, 3.0)];
        let mut ev = vec![judged(4.0, &[("C", 1.0)], finals)];
        ev.push(raw_call(named("DL1ABC", 7, 3.0)));
        ev.push(chr(1, 9.0, "K"));
        for (text, id, t) in [
            ("DL1ABC", 7, 6.0),
            ("OK1A?C", 8, 7.0),
            ("OK1ABC", 8, 8.0),
            ("K1AB?", 9, 8.5),
            ("K1ABC", 9, 9.0),
        ] {
            ev.push(raw_call(named(text, id, t)));
        }
        let numbers = |rest: &[TrackEvent]| -> Vec<(String, u32)> {
            match &rest[0].event {
                EngineEvent::FinalText { calls, .. } => {
                    calls.iter().map(|c| (c.text.clone(), c.id)).collect()
                }
                other => panic!("{other:?}"),
            }
        };
        let want = [
            ("DL1ABC", 8),
            ("OK1A?C", 9),
            ("OK1ABC", 9),
            ("K1AB?", 7),
            ("K1ABC", 7),
        ];
        let want = want.map(|(text, id)| (text.to_string(), id));
        assert_eq!(numbers(&unjudged_rest(&ev)), want);
        // no callsign in the final text: there is nobody to be taken for another one
        ev[0] = judged(4.0, &[("C", 1.0)], Vec::new());
        let own = [7, 8, 8, 9, 9];
        let ids: Vec<u32> = numbers(&unjudged_rest(&ev)).iter().map(|x| x.1).collect();
        assert_eq!(ids, own);
    }

    #[test]
    fn the_error_of_a_decoder_is_played_once_for_the_file() {
        let error = |track, time_s| TrackEvent {
            track,
            time_s,
            event: EngineEvent::DecoderStopped(format!("track {track}")),
        };
        let events = [chr(1, 1.0, "A"), error(2, 3.0), error(1, 2.0)];
        let mut p = Player::new(Plan::build(&events, &[line(1, 20.0)], &[], 8));
        let mut told = Vec::new();
        p.advance_to(100.0, |e| {
            if let EngineEvent::DecoderStopped(m) = e {
                told.push(m.clone());
            }
        });
        assert_eq!(told, ["track 1"]);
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
