#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What reads the text of the channels, with a second opinion (T67.16, SPEC §35 "Reszta programu"): the exchange cards, the Radar and the DX watch show the
//! first reading at once, and once the final text of a transmission is out they show what they would show had they read that from the beginning.
//!
//! A scene is what an engine with a second opinion gives out: raw characters, the callsigns read from them, a status every 0.5 s and, some time after a
//! transmission has ended, its final text with the callsigns read from that. Two sets of readers take it: those of the program ([`Seen::program`]) and those
//! that get the final text alone, each character of it when the raw one at its place came ([`Seen::final_text_only`]).

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};
use cw_lang::alert::AlertCenter;
use cw_lang::dxwatch::DxWatch;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::owncall::OwnCallKind;
use cw_lang::qso::QsoBank;
use cw_lang::radar::RadarBoard;
use cw_lang::reread::{Cleared, Judged};
use cw_lang::revised::place;
use cw_lang::{CallCandidate, CallTracker, TrackerConfig};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Seconds per character.
const CHAR_S: f64 = 0.1;
/// A transmission ends after this silence, seconds.
const OVER_S: f64 = 1.5;
/// The times of a final text and of a raw one count as the same within this, seconds.
const SAME_S: f64 = 1e-4;

/// One transmission: its channel, when it begins, its first reading and its final text (`None`: the channel has no second opinion).
#[derive(Clone, Debug)]
struct Over {
    channel: u32,
    t0: f64,
    raw: String,
    own: Option<String>,
}

fn over(channel: u32, t0: f64, raw: &str, own: &str) -> Over {
    Over {
        channel,
        t0,
        raw: raw.into(),
        own: Some(own.into()),
    }
}

/// What a final text brings, in its order: characters with their times, and the callsigns, each after the character that ended its word.
#[derive(Clone, Debug)]
enum Own {
    Char(DecodedChar),
    Call(CallCandidate),
}

/// One thing that the engine or the operator does.
#[derive(Clone, Debug)]
enum Ev {
    Opened(u32, f64),
    Raw(u32, DecodedChar),
    RawCall(CallCandidate),
    Final(u32, f64, Vec<Own>),
    /// The stream time.
    Status,
    Closed(u32),
    /// The station is forgotten (the frequency changed).
    Forget,
    OwnCall(&'static str),
    Format(ExchangeFormat),
    Swap,
    /// The contact on the main card is in the log.
    Logged,
    /// "Clear", and its undo.
    Clear,
    Undo,
}

/// The tone of a channel. Three stations are heard; one that comes back has the next number at the same tone.
fn hz(channel: u32) -> f64 {
    500.0 + 100.0 * f64::from(channel % 3)
}

fn chars(text: &str, t0: f64) -> Vec<DecodedChar> {
    let of = |(i, &token): (usize, &u8)| DecodedChar::new(token, t0 + CHAR_S * i as f64, 0.9);
    encode(text).unwrap().iter().enumerate().map(of).collect()
}

/// The events of `overs` in their order of time, each with that time. The final text of a transmission comes `late(n)` seconds after it has ended (`n` is its
/// number). A channel of `close` closes so many seconds after its last character: what is not out by then comes right before that.
fn scene(
    overs: &[Over],
    late: impl Fn(usize) -> f64,
    close: &BTreeMap<u32, f64>,
) -> Vec<(f64, Ev)> {
    let new = || CallTracker::new(TrackerConfig::default(), None);
    let (mut first, mut own) = (BTreeMap::new(), BTreeMap::new());
    let mut evs: Vec<(f64, Ev)> = Vec::new();
    let mut end = 0.0f64;
    let last_char = |o: &Over| o.t0 + CHAR_S * (encode(&o.raw).unwrap().len() - 1) as f64;
    let last_of = |channel: u32| {
        let own = overs.iter().filter(|o| o.channel == channel);
        own.map(last_char).fold(0.0, f64::max)
    };
    let closed: BTreeMap<u32, f64> = close.iter().map(|(&c, x)| (c, last_of(c) + x)).collect();
    for (n, o) in overs.iter().enumerate() {
        let raw = chars(&o.raw, o.t0);
        let (t_start, t_last) = (raw[0].time_s, raw[raw.len() - 1].time_s);
        let tracker = first.entry(o.channel).or_insert_with(|| {
            evs.push((o.t0 - 0.05, Ev::Opened(o.channel, hz(o.channel))));
            if o.own.is_some() {
                // the first final text is empty: it says that there will be one
                evs.push((o.t0 - 0.05, Ev::Final(o.channel, o.t0 - 0.05, vec![])));
            }
            new()
        });
        for ch in &raw {
            evs.push((ch.time_s, Ev::Raw(o.channel, ch.clone())));
            if let Some(c) = tracker.push(o.channel, hz(o.channel), ch) {
                evs.push((ch.time_s, Ev::RawCall(c)));
            }
        }
        // the end of the last word is known a while later
        let space = DecodedChar::new(SPACE, t_last, 1.0);
        if let Some(c) = tracker.push(o.channel, hz(o.channel), &space) {
            evs.push((
                (t_last + 1.0).min(closed.get(&o.channel).copied().unwrap_or(f64::MAX)),
                Ev::RawCall(c),
            ));
        }
        let closes = closed.get(&o.channel).copied().unwrap_or(f64::MAX);
        let at = (t_last + OVER_S + late(n)).min(closes);
        end = end.max(at);
        let Some(text) = &o.own else {
            continue;
        };
        let (raw_tokens, tokens) = (encode(&o.raw).unwrap(), encode(text).unwrap());
        let placed = place(&raw, t_start, t_last, &raw_tokens, &tokens).unwrap();
        let mut text: Vec<DecodedChar> = tokens
            .iter()
            .zip(&placed)
            .map(|(&token, p)| DecodedChar::new(token, p.time_s, 1.0))
            .collect();
        if let Some(last) = text.last().map(|c| c.time_s) {
            text.push(DecodedChar::new(SPACE, last, 1.0));
        }
        let tracker = own.entry(o.channel).or_insert_with(new);
        let mut items = Vec::new();
        for ch in text {
            let call = tracker.push(o.channel, hz(o.channel), &ch);
            items.push(Own::Char(ch));
            items.extend(call.map(Own::Call));
        }
        evs.push((at, Ev::Final(o.channel, at.min(t_last + OVER_S), items)));
    }
    evs.extend(closed.iter().map(|(&c, &t)| (t, Ev::Closed(c))));
    for i in 0..(2.0 * (end + 4.0)) as usize {
        evs.push((0.5 * i as f64, Ev::Status));
    }
    evs.sort_by(|a, b| a.0.total_cmp(&b.0));
    evs
}

/// The readers of the text, and what they show in the end.
struct Seen {
    cards: QsoBank,
    radar: RadarBoard,
    dx: DxWatch,
    /// The open channels, each with the time of its last character.
    open: BTreeMap<u32, Option<f64>>,
    /// The cards before "Clear".
    old: Option<QsoBank>,
    /// The cards take the callsigns at the tones from the Radar.
    names: bool,
}

impl Seen {
    fn new(per_channel: bool, names: bool) -> Self {
        let mut cards = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
        cards.set_per_channel(per_channel);
        let mut radar = RadarBoard::new();
        radar.configure(ExchangeFormat::RstZone, "SP9XYZ");
        Seen {
            cards,
            radar,
            dx: DxWatch::new(Some("D4DX".into())),
            open: BTreeMap::new(),
            old: None,
            names,
        }
    }

    /// After every event.
    fn name_tones(&mut self) {
        if self.names {
            self.cards.set_tone_calls(self.radar.tone_calls(), false);
        }
    }

    /// What does not come from the text is the same for both.
    fn rest(&mut self, t: f64, ev: &Ev) {
        match ev {
            Ev::Opened(channel, hz) => {
                self.open.insert(*channel, None);
                self.cards.open_channel(*channel, *hz);
                self.radar.on_opened(*channel, *hz, t);
            }
            Ev::Status => {
                let silence = |last: &Option<f64>| last.map(|x| (t - x - 0.05).max(0.0));
                let open: Vec<(u32, Option<f64>)> =
                    self.open.iter().map(|(c, x)| (*c, silence(x))).collect();
                self.radar.on_status(
                    t,
                    open.iter()
                        .map(|(c, s)| (*c, hz(*c), Some(24.0), Some(12.0), *s)),
                );
                for (c, s) in open {
                    self.cards.set_key_silence(c, s);
                    self.dx.set_key_silence(c, s);
                }
                self.cards.tick(t);
                self.dx.tick(t);
            }
            Ev::Closed(channel) => {
                self.open.remove(channel);
                self.radar.on_closed(*channel, t);
                self.cards.end_channel(*channel);
                self.dx.end_channel(*channel);
            }
            Ev::Forget => self.cards.forget_station(),
            Ev::OwnCall(call) => {
                self.cards.set_own_call(call);
                self.radar.configure(self.cards.format().clone(), call);
            }
            Ev::Format(format) => {
                self.cards.set_format(format.clone());
                let own = self.cards.own_call().unwrap_or("").to_string();
                self.radar.configure(format.clone(), &own);
            }
            Ev::Swap => self.cards.swap_roles(None),
            Ev::Logged => self.cards.close_logged(None, "1", "DL1ABC", 0),
            Ev::Clear => {
                let fresh = self.cards.fresh();
                self.old = Some(std::mem::replace(&mut self.cards, fresh));
                self.radar.reset();
            }
            Ev::Undo => self.cards.take_back(self.old.take().unwrap()),
            Ev::Raw(..) | Ev::RawCall(_) | Ev::Final(..) => {}
        }
    }

    /// Both editions read so.
    fn program(evs: &[(f64, Ev)], per_channel: bool) -> Seen {
        Seen::program_with(evs, per_channel, false)
    }

    fn program_with(evs: &[(f64, Ev)], per_channel: bool, names: bool) -> Seen {
        let mut s = Seen::new(per_channel, names);
        let (mut judged, mut cleared) = (Judged::default(), Cleared::default());
        let mut heard = None;
        for (t, ev) in evs {
            match ev {
                Ev::Raw(channel, ch) => {
                    s.open.insert(*channel, Some(ch.time_s));
                    heard = Some(ch.time_s);
                    let waits = judged.hear(*channel, ch.time_s);
                    s.cards.hear(*channel, ch, waits);
                    s.dx.hear(*channel, ch, waits);
                    s.radar.hear(*channel, ch, waits);
                }
                Ev::RawCall(c) if judged.covers(c.channel, c.t_last) => {}
                Ev::RawCall(c) => {
                    let waits = judged.awaits(c.channel);
                    s.radar.on_candidate(c, waits);
                    s.cards.candidate(c, waits);
                }
                Ev::Final(channel, t, items) => {
                    let (mut chars, mut calls) = (Vec::new(), Vec::new());
                    for x in items {
                        match x {
                            Own::Char(ch) => chars.push(ch.clone()),
                            Own::Call(c) => calls.push(c.clone()),
                        }
                    }
                    judged.final_text(*channel, *t, &mut chars, &mut calls);
                    cleared.take_out(*channel, *t, &mut chars.clone(), &mut calls.clone());
                    s.cards.final_text(*channel, *t, &chars, &calls);
                    s.dx.final_text(*channel, *t, &chars);
                    s.radar.final_text(*channel, *t, &chars, &calls);
                }
                _ => s.rest(*t, ev),
            }
            match ev {
                Ev::Opened(channel, _) => judged.open(*channel),
                Ev::Closed(channel) => judged.close(*channel, *t),
                Ev::Clear => cleared.clear(heard, &judged),
                Ev::Undo => {
                    for x in cleared.undo() {
                        s.cards.final_text(x.channel, x.t, &x.chars, &x.calls);
                    }
                }
                _ => {}
            }
            s.name_tones();
        }
        s
    }

    /// The readers of a text that is final from the beginning.
    fn final_text_only(evs: &[(f64, Ev)], per_channel: bool, names: bool) -> Seen {
        let mut s = Seen::new(per_channel, names);
        // what the final text of each channel says, with whether there will be one at all
        let mut own: BTreeMap<u32, VecDeque<Own>> = BTreeMap::new();
        for (_, ev) in evs {
            if let Ev::Final(channel, _, items) = ev {
                own.entry(*channel).or_default().extend(items.clone());
            }
        }
        // the channels that were heard since they opened, and since the cards were cleared
        let mut heard = BTreeSet::new();
        for (t, ev) in evs {
            // whatever a channel hears first makes its card, or takes over that of the one that closed at its tone; the card reads nothing of it
            match ev {
                Ev::Raw(channel, ch) if heard.insert(*channel) => {
                    s.cards.hear(*channel, ch, true);
                    s.cards.final_text(*channel, ch.time_s, &[], &[]);
                }
                Ev::Clear => heard.clear(),
                _ => {}
            }
            // the characters up to this time, and the callsigns right after them
            let upto = match ev {
                Ev::Raw(channel, ch) => Some((*channel, ch.time_s)),
                Ev::Final(channel, t, _) => Some((*channel, *t)),
                _ => None,
            };
            if let Some((channel, upto)) = upto {
                while let Some(x) = own.get_mut(&channel).and_then(|q| {
                    q.pop_front_if(|x| match x {
                        Own::Char(ch) => ch.time_s <= upto + SAME_S,
                        Own::Call(_) => true,
                    })
                }) {
                    match x {
                        Own::Char(ch) => {
                            s.cards.push(channel, &ch);
                            s.dx.push(channel, &ch);
                            s.radar.on_char(channel, &ch);
                        }
                        Own::Call(c) => {
                            s.radar.on_call(&c);
                            s.cards.candidate(&c, false);
                        }
                    }
                }
            }
            match ev {
                Ev::Raw(channel, ch) => {
                    s.open.insert(*channel, Some(ch.time_s));
                    if !own.contains_key(channel) {
                        s.cards.push(*channel, ch);
                        s.dx.push(*channel, ch);
                        s.radar.on_char(*channel, ch);
                    }
                }
                Ev::RawCall(c) if !own.contains_key(&c.channel) => {
                    s.radar.on_call(c);
                    s.cards.candidate(c, false);
                }
                Ev::RawCall(_) | Ev::Final(..) => {}
                _ => s.rest(*t, ev),
            }
            s.name_tones();
        }
        s
    }

    /// Everything the readers show at `now_s`, as text.
    fn shown(&self, now_s: f64) -> Vec<String> {
        let b = &self.cards;
        let mut out = vec![
            format!("areas {:?}", b.areas(None)),
            format!("before {:?}", b.previous(9, None)),
            format!("cards {:?}", b.channel_cards(None)),
            format!("swap {:?}", b.swap_state(None)),
            format!("dx {:?} {:?}", self.dx.station(now_s), self.dx.view(now_s)),
        ];
        out.extend(b.channel_cards(None).iter().map(|c| {
            let before = b.channel_previous(c.channel, 9, None);
            format!("before on {} {before:?}", c.channel)
        }));
        let rows = self.radar.rows(now_s, true);
        out.extend(rows.iter().map(|r| format!("radar {r:?}")));
        out
    }
}

/// The stations that run, by the cards of the channels with the callsigns at their tones: as the program shows them, and by the final text alone.
fn named(evs: &[(f64, Ev)]) -> [Vec<Option<String>>; 2] {
    let runs = |s: Seen| {
        let cards = s.cards.channel_cards(None).into_iter();
        cards.map(|c| c.areas.run.call).collect()
    };
    let program = Seen::program_with(evs, true, true);
    [runs(program), runs(Seen::final_text_only(evs, true, true))]
}

/// The program shows in the end what it would show had it read the final text alone.
fn check(name: &str, overs: &[Over], evs: &[(f64, Ev)]) {
    let now_s = evs.last().unwrap().0;
    for per_channel in [false, true] {
        let seen = Seen::program(evs, per_channel).shown(now_s);
        let want = Seen::final_text_only(evs, per_channel, false).shown(now_s);
        for (a, b) in seen.iter().zip(&want) {
            assert_eq!(a, b, "{name}, cards per channel: {per_channel}: {overs:#?}");
        }
        assert_eq!(seen.len(), want.len(), "{name}: {overs:#?}");
    }
}

/// A contest on `channel` from `t` on: a station that runs and its callers, with the errors of a weak signal in the first reading. Returns when the last
/// transmission has ended.
fn contest(rng: &mut Rng, channel: u32, mut t: f64, overs: &mut Vec<Over>, second: bool) -> f64 {
    const RUNS: [&str; 4] = ["DL1ABC", "D4DX", "K1ABC", "9A1AB"];
    const CALLERS: [&str; 6] = ["SP9XYZ", "OK2AB", "G3ABC", "PA3ABC", "YU7AB", "S52AB"];
    let run = *rng.pick(&RUNS);
    let mut end = t;
    for _ in 0..rng.int_range(2, 7) {
        let caller = *rng.pick(&CALLERS);
        let zone = rng.int_range(1, 40);
        let text = match rng.int_range(0, 8) {
            0 => format!("CQ TEST {run} {run} TEST"),
            1 => format!("{caller} 5NN {zone}"),
            2 => format!("TU {run} TEST"),
            3 => caller.to_string(),
            4 => format!("{caller} {caller}"),
            5 => format!("R 5NN {zone} TU"),
            6 => format!("TU {run} UP"),
            7 => format!("{run} UP"),
            _ => format!("TU {caller} 5NN {zone}"),
        };
        let raw = if rng.bool(0.4) {
            text.clone()
        } else {
            misread(rng, &text)
        };
        let gone = rng.bool(0.1);
        let own = if gone { String::new() } else { text };
        end = t + CHAR_S * encode(&raw).unwrap().len() as f64;
        overs.push(Over {
            channel,
            t0: t,
            raw,
            own: second.then_some(own),
        });
        t = end + rng.range(1.7, 6.0);
    }
    end
}

/// `text` with letters that are changed, left out or added, and spaces that are left out.
fn misread(rng: &mut Rng, text: &str) -> String {
    const LETTERS: [char; 8] = ['E', 'T', 'I', 'N', 'A', '5', 'S', 'M'];
    let mut out = String::new();
    for c in text.chars() {
        if rng.bool(0.05) {
            out.push(*rng.pick(&LETTERS));
        }
        if c == ' ' && !rng.bool(0.1) || c != ' ' && !rng.bool(0.2) {
            out.push(c);
        } else if c != ' ' && rng.bool(0.7) {
            out.push(*rng.pick(&LETTERS));
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        "E".into()
    } else {
        out
    }
}

#[test]
fn in_the_end_every_reader_shows_what_the_final_text_says() {
    let mut rng = Rng::from_seed(6716);
    let (mut other, mut forgotten, mut back) = (0, 0, 0);
    let (mut names, mut raw_names) = (Vec::new(), 0);
    for n in 0..400 {
        let (mut overs, mut close) = (Vec::new(), BTreeMap::new());
        for channel in 0..rng.int_range(1, 3) as u32 {
            // one of ten channels has no second opinion
            let second = !rng.bool(0.1);
            let t0 = rng.range(0.5, 3.0);
            let end = contest(&mut rng, channel, t0, &mut overs, second);
            if !rng.bool(0.5) {
                continue;
            }
            let after = rng.range(0.3, 4.0);
            close.insert(channel, after);
            // the station comes back, or another one at its tone
            if rng.bool(0.6) {
                back += 1;
                let t0 = end + after + rng.range(0.2, 5.0);
                contest(&mut rng, channel + 3, t0, &mut overs, second);
                if rng.bool(0.5) {
                    close.insert(channel + 3, rng.range(0.3, 4.0));
                }
            }
        }
        let late: Vec<f64> = overs.iter().map(|_| rng.range(0.05, 2.0)).collect();
        let mut evs = scene(&overs, |n| late[n], &close);
        let end = evs.last().unwrap().0;
        let act = match rng.int_range(0, 9) {
            0 => Some(Ev::Forget),
            1 => Some(Ev::OwnCall("OK2AB")),
            2 => Some(Ev::Format(ExchangeFormat::RstSerial)),
            3 => Some(Ev::Logged),
            4 => Some(Ev::Clear),
            _ => None,
        };
        let mut name = format!("scene {n}");
        if let Some(act) = act {
            forgotten += usize::from(matches!(act, Ev::Forget));
            let at = rng.range(1.0, end);
            name = format!("{name}, {act:?} at {at:.2} s");
            evs.insert(until(&evs, at), (at, act));
        }
        check(&name, &overs, &evs);
        // the first reading alone would show something else, or the scenes prove nothing
        let raw: Vec<(f64, Ev)> = evs
            .iter()
            .filter(|(_, ev)| !matches!(ev, Ev::Final(..)))
            .cloned()
            .collect();
        let first = Seen::program(&raw, true).shown(end);
        other += usize::from(first != Seen::program(&evs, true).shown(end));
        let [seen, want] = named(&evs);
        raw_names += usize::from(named(&raw)[0] != want);
        if seen != want {
            names.push(format!("{name}: {seen:?}, not {want:?}"));
        }
    }
    assert!(
        other > 300 && forgotten > 20 && back > 100,
        "{other} of 400, {forgotten} forgotten, {back} came back"
    );
    // the callsign at the tone comes from the Radar: it may confirm one that the card had to take or leave when a channel closed before
    assert!(
        names.is_empty() && raw_names > 100,
        "{names:#?} and {raw_names} of 400"
    );
}

/// An alarm: when it came, its channel, the callsign and how sure that is; whether only the final text has it; and the start of its paragraph.
#[derive(Clone, Debug, PartialEq)]
struct Rang {
    t: f64,
    channel: u32,
    watched: Option<String>,
    kind: OwnCallKind,
    second: bool,
    t_para: f64,
}

/// The alarms for the own callsign and two that are watched, one of which is quiet. The clock of the window is that of the stream.
fn alarms(evs: &[(f64, Ev)]) -> Vec<Rang> {
    let mut a = AlertCenter::default();
    a.configure("SP9XYZ", true, true, None);
    assert!(a
        .configure_watch(&["OK2AB".into(), "G3ABC".into()], None)
        .is_empty());
    a.set_quiet(&["OK2AB".into()]);
    let mut out = Vec::new();
    for (t, ev) in evs {
        match ev {
            Ev::Raw(channel, ch) => a.on_char(*channel, ch, hz(*channel)),
            Ev::Final(channel, upto, items) => {
                let chars = items.iter().filter_map(|x| match x {
                    Own::Char(ch) => Some(ch.clone()),
                    Own::Call(_) => None,
                });
                a.final_text(*channel, *upto, &chars.collect::<Vec<_>>(), hz(*channel));
            }
            Ev::Status => a.on_tick(*t, hz),
            Ev::Closed(channel) => a.on_closed(*channel, hz(*channel)),
            _ => {}
        }
        for p in a.take_pending() {
            let rang = Rang {
                t: *t,
                channel: p.hit.channel,
                watched: p.watched.clone(),
                kind: p.hit.kind,
                second: p.second,
                t_para: p.t_para,
            };
            if a.register(p, None, *t) {
                out.push(rang);
            }
        }
    }
    out
}

/// Adds a station to `overs` that calls again and again from `t` on. The first reading has its callsign now and then only, the final text nearly always.
fn calling(rng: &mut Rng, channel: u32, mut t: f64, overs: &mut Vec<Over>) {
    let call = *rng.pick(&["SP9XYZ", "OK2AB", "G3ABC"]);
    for _ in 0..rng.int_range(2, 6) {
        let text = match rng.int_range(0, 2) {
            0 => call.to_string(),
            1 => format!("{call} {call}"),
            _ => format!("R {call} 5NN"),
        };
        let mut heard = |right: f64| match rng.bool(right) {
            true => text.clone(),
            false => misread(rng, &text),
        };
        let (raw, own) = (heard(0.4), heard(0.9));
        let end = t + CHAR_S * encode(&raw).unwrap().len() as f64;
        overs.push(Over {
            channel,
            t0: t,
            raw,
            own: Some(own),
        });
        t = end + rng.range(1.7, 5.0);
    }
}

#[test]
fn the_final_text_only_adds_alarms() {
    let mut rng = Rng::from_seed(20261226);
    let (mut all, mut added, mut after) = (0, 0, 0);
    for n in 0..400 {
        let (mut overs, mut close) = (Vec::new(), BTreeMap::new());
        for channel in 0..rng.int_range(1, 3) as u32 {
            let t0 = rng.range(0.5, 3.0);
            if rng.bool(0.5) {
                contest(&mut rng, channel, t0, &mut overs, true);
            } else {
                calling(&mut rng, channel, t0, &mut overs);
            }
            if rng.bool(0.3) {
                close.insert(channel, rng.range(0.3, 4.0));
            }
        }
        let late: Vec<f64> = overs.iter().map(|_| rng.range(0.05, 2.0)).collect();
        let evs = scene(&overs, |n| late[n], &close);
        let raw: Vec<(f64, Ev)> = evs
            .iter()
            .filter(|(_, ev)| !matches!(ev, Ev::Final(..)))
            .cloned()
            .collect();
        let (with, without) = (alarms(&evs), alarms(&raw));
        let (second, first): (Vec<Rang>, Vec<Rang>) = with.into_iter().partition(|r| r.second);
        assert_eq!(first, without, "scene {n}");
        // the final text rang before the first reading did, for the same callsign in the same paragraph
        let before = |x: &Rang| {
            let same = |s: &&Rang| {
                s.t <= x.t
                    && (s.channel, &s.watched, s.kind) == (x.channel, &x.watched, x.kind)
                    && (s.t_para - x.t_para).abs() < 1e-9
            };
            second.iter().any(|s| same(&s))
        };
        after += first.iter().filter(|x| before(x)).count();
        all += first.len();
        added += second.len();
    }
    assert!(
        all > 500 && added > 100 && after > 10,
        "{all} alarms of the first reading, {added} more, {after} came after one of the final text"
    );
}

/// The final text of a long transmission comes in parts, as with "revise as it goes": a part is out while the station still sends, and its end falls anywhere
/// in a word.
fn in_parts(rng: &mut Rng, whole: Vec<(f64, Ev)>) -> Vec<(f64, Ev)> {
    let mut evs = Vec::new();
    for (t, ev) in whole {
        let Ev::Final(channel, upto, items) = &ev else {
            evs.push((t, ev));
            continue;
        };
        let time = |x: &Own| match x {
            Own::Char(ch) => Some(ch.time_s),
            Own::Call(_) => None,
        };
        let first = items.iter().find_map(time).unwrap_or(0.0);
        let last = items.iter().rev().find_map(time).unwrap_or(0.0);
        let parts = if last - first < 0.8 {
            1
        } else {
            rng.int_range(1, 4)
        };
        let mut cuts: Vec<f64> = (1..parts).map(|_| rng.range(first, last)).collect();
        cuts.sort_by(f64::total_cmp);
        let (mut rest, mut out) = (VecDeque::from(items.clone()), 0.0f64);
        for cut in cuts {
            let mut part = Vec::new();
            // a callsign stays with the space before it
            while let Some(x) = rest.pop_front_if(|x| time(x).is_none_or(|x| x <= cut)) {
                part.push(x);
            }
            // the parts of a channel come in their order
            out = out.max(cut + rng.range(0.2, 0.7)).min(t);
            evs.push((out, Ev::Final(*channel, cut, part)));
        }
        evs.push((t, Ev::Final(*channel, *upto, rest.into())));
    }
    evs.sort_by(|a, b| a.0.total_cmp(&b.0));
    evs
}

#[test]
fn the_final_text_may_come_in_parts_and_from_many_channels() {
    let mut rng = Rng::from_seed(20261225);
    let mut parts = 0;
    for n in 0..150 {
        // every tenth scene has many channels on one card: that is read again now and then only, so it stays quiet for a while in the end
        let channels = if n % 10 == 9 { 14 } else { rng.int_range(1, 3) };
        let mut overs = Vec::new();
        for channel in 0..channels as u32 {
            let t0 = rng.range(0.5, 3.0);
            contest(&mut rng, channel, t0, &mut overs, true);
        }
        let finals =
            |evs: &[(f64, Ev)]| evs.iter().filter(|x| matches!(x.1, Ev::Final(..))).count();
        let whole = scene(&overs, |_| 0.6, &BTreeMap::new());
        let before = finals(&whole);
        let mut evs = in_parts(&mut rng, whole);
        parts += finals(&evs) - before;
        let end = evs.last().unwrap().0;
        evs.extend((1..40).map(|i| (end + 0.5 * f64::from(i), Ev::Status)));
        check(&format!("scene {n} in parts"), &overs, &evs);
    }
    assert!(parts > 300, "{parts}");
}

/// A QSO of a contest: the first reading has another callsign for the caller, OK2AE; the final text of the report to it is out at 11.7 s.
fn contact() -> Vec<Over> {
    let cq = "CQ TEST DL1ABC DL1ABC TEST";
    vec![
        over(0, 1.0, cq, cq),
        over(0, 6.0, "OK2AE", "OK2AB"),
        over(0, 8.5, "OK2AE 5NN 15", "OK2AB 5NN 15"),
    ]
}

/// The events of `overs`, each final text 0.5 s after its transmission has ended, with what the operator does.
fn with(overs: &[Over], acts: &[(f64, Ev)]) -> Vec<(f64, Ev)> {
    let mut evs = scene(overs, |_| 0.5, &BTreeMap::new());
    for (t, act) in acts {
        evs.insert(until(&evs, *t), (*t, act.clone()));
    }
    evs
}

/// How many of `evs` come up to `t`.
fn until(evs: &[(f64, Ev)], t: f64) -> usize {
    evs.partition_point(|(x, _)| *x <= t)
}

/// The callsigns of the main card at `t`, the run station first; `-`: nobody.
fn on_card(evs: &[(f64, Ev)], t: f64) -> String {
    let a = Seen::program(&evs[..until(evs, t)], false)
        .cards
        .areas(None);
    let call = |c: Option<String>| c.unwrap_or("-".into());
    format!("{} {}", call(a.run.call), call(a.caller.call))
}

#[test]
fn the_first_reading_is_there_at_once_and_the_second_opinion_comes_in_its_place() {
    let evs = with(&contact(), &[]);
    assert_eq!(on_card(&evs, 11.0), "DL1ABC OK2AE");
    assert_eq!(on_card(&evs, 12.0), "DL1ABC OK2AB");
    let row = |t: f64| {
        let s = Seen::program(&evs[..until(&evs, t)], false);
        let rows = s.radar.rows(t, true);
        (rows[0].tail.clone(), rows[0].call.clone().unwrap().text)
    };
    assert!(row(11.0).0.ends_with(" OK2AB OK2AE 5NN 15"));
    assert!(row(12.0).0.ends_with(" OK2AB OK2AB 5NN 15"));
    assert_eq!(
        (row(11.0).1, row(12.0).1),
        ("DL1ABC".into(), "DL1ABC".into())
    );
    // the DX station works split, and the first reading of the callsign that it answers is another one
    let dx = [
        over(0, 1.0, "TU D4DX UP", "TU D4DX UP"),
        over(0, 4.5, "K1ABE 5NN", "K1ABC 5NN"),
        over(0, 8.0, "TU D4DX UP", "TU D4DX UP"),
    ];
    let evs = with(&dx, &[]);
    let worked = |t: f64| {
        let s = Seen::program(&evs[..until(&evs, t)], false);
        let worked = s.dx.view(t).worked;
        worked.into_iter().map(|w| w.call).collect::<Vec<_>>()
    };
    assert_eq!(worked(6.5), ["K1ABE"]);
    assert_eq!(worked(12.0), ["K1ABC"]);
}

#[test]
fn a_swap_of_the_roles_stays_when_the_text_is_judged() {
    // the operator wants the caller as the station that runs, for whatever reason
    let evs = with(&contact(), &[(11.0, Ev::Swap)]);
    assert_eq!(on_card(&evs, 11.3), "OK2AE DL1ABC");
    assert_eq!(on_card(&evs, 14.0), "OK2AB DL1ABC");
    // the first reading has the two stations the wrong way round, the operator puts them right, and the second opinion has them right by itself
    let mixed = [
        over(
            0,
            1.0,
            "CQ TEST OK2AB OK2AB TEST",
            "CQ TEST DL1ABC DL1ABC TEST",
        ),
        over(0, 6.0, "DL1ABC", "OK2AB"),
        over(0, 8.5, "DL1ABC 5NN 15", "OK2AB 5NN 15"),
    ];
    let mut evs = scene(&mixed, |_| 5.0, &BTreeMap::new());
    assert_eq!(on_card(&evs, 9.8), "OK2AB DL1ABC");
    assert_eq!(on_card(&evs, 17.0), "DL1ABC OK2AB");
    evs.insert(until(&evs, 9.8), (9.8, Ev::Swap));
    assert_eq!(on_card(&evs, 9.9), "DL1ABC OK2AB");
    assert_eq!(on_card(&evs, 17.0), "DL1ABC OK2AB", "not swapped again");
}

#[test]
fn a_card_closed_for_the_log_stays_closed_when_a_letter_of_its_callsign_changes() {
    let evs = with(&contact(), &[(11.0, Ev::Logged)]);
    assert_eq!(on_card(&evs, 11.3), "- -");
    assert_eq!(on_card(&evs, 14.0), "- -", "the same contact");
    let s = Seen::program(&evs, false);
    let list = s.cards.previous(9, None);
    assert_eq!(list.len(), 1);
    // the next contact is on the card again
    let mut overs = contact();
    overs.push(over(0, 13.0, "TU DL1ABC TEST", "TU DL1ABC TEST"));
    overs.push(over(0, 16.5, "G3ABE 5NN 15", "G3ABC 5NN 15"));
    let evs = with(&overs, &[(11.0, Ev::Logged)]);
    assert_eq!(on_card(&evs, 18.5), "DL1ABC G3ABE");
    assert_eq!(on_card(&evs, 21.0), "DL1ABC G3ABC");
}

/// A row of the Radar begins anew after a clear. It does not know what the one before has said; the card that the undo brings back goes on with the callsign at
/// its tone.
#[test]
fn the_callsign_at_the_tone_outlives_the_row_of_the_radar() {
    let same = |t0: f64, text: &str| over(0, t0, text, text);
    let clear = |undo: f64| vec![(20.0, Ev::Clear), (undo, Ev::Undo)];
    for (name, next, acts) in [
        ("nothing", 24.0, vec![]),
        ("a letter before the undo", 21.0, clear(26.0)),
        ("a letter after the undo", 25.0, clear(22.0)),
    ] {
        let overs = [
            same(1.0, "TU DL1ABC UP"),
            same(8.0, "DL1ABC UP"),
            same(14.0, "OK1ABC 5NN 14"),
            same(next, "E"),
        ];
        let evs = with(&overs, &acts);
        let run = |names: bool| {
            let s = Seen::program_with(&evs, true, names);
            s.cards.channel_cards(None)[0].areas.run.call.clone()
        };
        assert_eq!(run(true).as_deref(), Some("DL1ABC"), "{name}");
        assert_ne!(
            run(false).as_deref(),
            Some("DL1ABC"),
            "only the Radar has it"
        );
    }
}

#[test]
fn the_undo_of_a_clear_brings_the_card_back() {
    // the final text of what was sent before comes after the clear: it is for the old card
    let evs = with(&contact(), &[(11.0, Ev::Clear), (13.0, Ev::Undo)]);
    assert_eq!(on_card(&evs, 12.9), "- -");
    assert_eq!(on_card(&evs, 14.0), "DL1ABC OK2AB");
    // it comes after the undo
    let evs = with(&contact(), &[(11.0, Ev::Clear), (11.3, Ev::Undo)]);
    assert_eq!(on_card(&evs, 11.4), "DL1ABC OK2AE");
    assert_eq!(on_card(&evs, 14.0), "DL1ABC OK2AB");
}
