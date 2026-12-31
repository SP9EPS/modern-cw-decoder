#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The page with a second opinion (T67.16, SPEC §35 "Reszta programu"): the exchange card, the DX card and the Radar show the first reading at once and the
//! final text in its place when it is out, the list of callsigns, the notes and the spots wait for it. What the models make of the two readings is tested in
//! `cw-lang` (`tests/second_opinion.rs`), and the program does the same in `AppState::apply`; here is what the session of the page gives to whom.
//!
//! A scene is what an engine gives out, and there are three engines ([`Reads`]): one with a second opinion, one with the same first readings and no
//! second opinion, and one whose first reading already is the final text. With the second opinion the page shows what the second one shows until a
//! transmission is judged, and in the end what the third one shows.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_engine::engine::ChannelInfo;
use cw_engine::EngineEvent;
use cw_lang::revised::place;
use cw_lang::{CallTracker, TrackerConfig};
use cw_web::{parse_config, Assets, Second, Session};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Seconds per character.
const CHAR_S: f64 = 0.1;
/// The second opinion says what a transmission was so long after it, seconds.
const LATE_S: f64 = 2.0;

/// One transmission: its channel, when it begins, its first reading and its final text.
#[derive(Clone, Copy, Debug)]
struct Over {
    channel: u32,
    t0: f64,
    raw: &'static str,
    own: &'static str,
}

fn over(channel: u32, t0: f64, raw: &'static str, own: &'static str) -> Over {
    Over {
        channel,
        t0,
        raw,
        own,
    }
}

impl Over {
    /// When its last character is out.
    fn end(&self) -> f64 {
        self.t0 + CHAR_S * (encode(self.raw).unwrap().len() - 1) as f64
    }

    /// The first reading.
    fn first(&self) -> Vec<DecodedChar> {
        let of = |(i, token)| DecodedChar::new(token, self.t0 + CHAR_S * i as f64, 0.9);
        let tokens = encode(self.raw).unwrap();
        tokens.into_iter().enumerate().map(of).collect()
    }

    /// The final text: each character stands in the place of the first reading's, the transmission ends with a space.
    fn last(&self) -> Vec<DecodedChar> {
        let first = self.first();
        let (raw, own) = (encode(self.raw).unwrap(), encode(self.own).unwrap());
        let placed = place(&first, self.t0, self.end(), &raw, &own).unwrap();
        let of =
            |(token, p): (u8, cw_lang::revised::Placed)| DecodedChar::new(token, p.time_s, 1.0);
        let mut text: Vec<DecodedChar> = own.into_iter().zip(placed).map(of).collect();
        if let Some(t) = text.last().map(|c| c.time_s) {
            text.push(DecodedChar::new(SPACE, t, 1.0));
        }
        text
    }
}

/// What the engine of a scene reads.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reads {
    /// The first readings, and [`LATE_S`] after each transmission what the second opinion makes of it.
    Both,
    /// The first readings alone.
    First,
    /// The final text at once: there is nothing left to be judged.
    Last,
}

/// The tone of a channel; one that comes back has the number of the first one and 10 more.
fn hz(channel: u32) -> f64 {
    600.0 + 100.0 * f64::from(channel % 10)
}

/// The events of `overs`, each with the time at which it comes. A channel of `closes` closes at that time: what is not judged by then comes right before it.
fn scene(reads: Reads, overs: &[Over], closes: &[(u32, f64)]) -> Vec<(f64, EngineEvent)> {
    let tracker = || CallTracker::new(TrackerConfig::default(), None);
    let (mut calls, mut last_calls) = (tracker(), tracker());
    let closing = |channel: u32| closes.iter().find(|(c, _)| *c == channel).map(|x| x.1);
    let mut chars: Vec<(u32, DecodedChar)> = Vec::new();
    let mut evs: Vec<(f64, EngineEvent)> = Vec::new();
    let mut opened = Vec::new();
    for o in overs {
        let (channel, t) = (o.channel, o.t0 - 0.05);
        if !opened.contains(&channel) {
            opened.push(channel);
            let freq_hz = hz(channel);
            evs.push((
                t,
                EngineEvent::ChannelOpened {
                    channel,
                    freq_hz,
                    time_s: t,
                },
            ));
            if reads == Reads::Both {
                // the first one is empty: it says that there will be more
                evs.push((t, final_text(channel, t, vec![], vec![])));
            }
        }
        let text = if reads == Reads::Last {
            o.last()
        } else {
            o.first()
        };
        chars.extend(text.into_iter().map(|c| (channel, c)));
        if reads != Reads::Last {
            // the end of the last word is known a while later, or when the channel closes
            let t = closing(channel).map_or(o.end() + 1.0, |c| c.min(o.end() + 1.0));
            chars.push((channel, DecodedChar::new(SPACE, t, 1.0)));
        }
    }
    chars.sort_by(|a, b| a.1.time_s.total_cmp(&b.1.time_s));
    for (channel, ch) in chars {
        let call = calls.push(channel, hz(channel), &ch);
        let t = ch.time_s;
        evs.push((t, EngineEvent::Char { channel, ch }));
        evs.extend(call.map(|c| (t, EngineEvent::CallCandidate(c))));
    }
    let mut judged: Vec<(f64, &Over)> = overs
        .iter()
        .map(|o| {
            let t = o.end() + LATE_S;
            (closing(o.channel).map_or(t, |c| t.min(c)), o)
        })
        .collect();
    judged.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (t, o) in judged.into_iter().filter(|_| reads == Reads::Both) {
        if o.raw != o.own {
            evs.push((
                t,
                EngineEvent::Revision {
                    channel: o.channel,
                    t_start: o.t0,
                    t_end: o.end(),
                    raw: o.raw.into(),
                    ctx: o.own.into(),
                    alternatives: vec![],
                    raw_tokens: encode(o.raw).unwrap(),
                    ctx_tokens: encode(o.own).unwrap(),
                    ctx_times: vec![],
                    second: true,
                    apart: false,
                },
            ));
        }
        let text = o.last();
        let mut found = Vec::new();
        for ch in &text {
            found.extend(last_calls.push(o.channel, hz(o.channel), ch));
        }
        evs.push((t, final_text(o.channel, t.min(o.end() + 1.5), text, found)));
    }
    let of =
        |&(channel, time_s): &(u32, f64)| (time_s, EngineEvent::ChannelClosed { channel, time_s });
    evs.extend(closes.iter().map(of));
    evs.sort_by(|a, b| a.0.total_cmp(&b.0));
    evs
}

fn final_text(
    channel: u32,
    t: f64,
    chars: Vec<DecodedChar>,
    calls: Vec<cw_lang::CallCandidate>,
) -> EngineEvent {
    EngineEvent::FinalText {
        channel,
        t,
        chars,
        calls,
    }
}

/// The page over a scene: the session and what the page has from it.
struct Page {
    s: Session,
    evs: Vec<(f64, EngineEvent)>,
    /// Tenths of a second.
    now: u32,
    cards: Value,
    radar: Value,
    /// The events as the page gets them.
    out: Vec<Value>,
}

impl Page {
    /// `view`: more of the configuration, `"workspace":"contest"`.
    fn new(view: &str, evs: Vec<(f64, EngineEvent)>) -> Self {
        let config = format!(
            r#"{{"mode":"multi","decoder":"classic","exchange":"RstZone","my_call":"SP9XYZ","collect_channels":true,{view}}}"#
        );
        Page {
            s: Session::new(&parse_config(&config).unwrap(), &Assets::default()).unwrap(),
            evs,
            now: 0,
            cards: Value::Null,
            radar: Value::Null,
            out: Vec::new(),
        }
    }

    /// Everything up to `t`, in portions of a tenth of a second.
    fn until(&mut self, t: f64) -> &mut Self {
        while f64::from(self.now) < 10.0 * t - 1e-6 {
            self.now += 1;
            let now_s = 0.1 * f64::from(self.now);
            let n = self.evs.partition_point(|(at, _)| *at <= now_s + 1e-6);
            let mut evs: Vec<EngineEvent> = self.evs.drain(..n).map(|(_, e)| e).collect();
            // the engine reads the callsigns of the first reading when all else of a portion is out: after the final text and the end of a channel
            evs.sort_by_key(|e| matches!(e, EngineEvent::CallCandidate(_)));
            if self.now.is_multiple_of(5) {
                evs.push(status(now_s));
            }
            let json = self.s.push_events(evs, now_s);
            let events: Vec<Value> = serde_json::from_str(&json).unwrap();
            self.out.extend(events);
            self.look();
        }
        self
    }

    fn look(&mut self) {
        if let Some(json) = self.s.take_cards() {
            self.cards = serde_json::from_str(&json).unwrap();
        }
        if let Some(json) = self.s.take_radar() {
            self.radar = serde_json::from_str(&json).unwrap();
        }
    }

    /// The callsigns of the list, the newest first.
    fn list(&self) -> Vec<&str> {
        let chips = self.cards["calls"].as_array().unwrap();
        chips.iter().map(|c| c["call"].as_str().unwrap()).collect()
    }

    /// Whether the list of callsigns waits for the second opinion.
    fn waits(&self) -> bool {
        self.cards.get("calls_wait").is_some_and(|w| *w == true)
    }

    /// The callsigns of the two areas of a card.
    fn stations(card: &Value) -> [&str; 2] {
        ["run", "caller"].map(|area| card[area]["call"].as_str().unwrap_or("-"))
    }

    /// The callsigns of the exchange card.
    fn card(&self) -> [&str; 2] {
        Self::stations(&self.cards["exchange"])
    }

    /// The callsigns on the Radar with their channels.
    fn rows(&self) -> Vec<(u64, &str)> {
        let rows = self.radar["rows"].as_array().unwrap().iter();
        rows.map(|r| {
            let call = r["call"]["text"].as_str().unwrap_or("-");
            (r["channel"].as_u64().unwrap(), call)
        })
        .collect()
    }

    /// The value of a field of the notes.
    fn note(&self, id: &str) -> &str {
        let fields = self.cards["notes"]["fields"].as_array().unwrap();
        let field = fields.iter().find(|f| f["id"] == id).unwrap();
        field["value"].as_str().unwrap()
    }
}

/// What the worker says of the channels every half second.
fn status(t: f64) -> EngineEvent {
    let info = |channel: u32| ChannelInfo {
        channel,
        freq_hz: hz(channel),
        wpm: Some(25.0),
        key_silence_s: None,
        snr_db: Some(12.0),
    };
    EngineEvent::Status {
        stream_time_s: t,
        channels: [0, 1].map(info).to_vec(),
        recording_s: None,
        input_peak_dbfs: -30.0,
    }
}

/// DL1ABC works OK1ABC in a contest at 600 Hz, and a second station calls CQ at 700 Hz; the first reading has a letter wrong in the caller, in the zone that
/// DL1ABC sends and in the other station. The last transmission of channel 0 ends at 9.7 s and is judged at 11.7 s.
const CONTEST: [Over; 5] = [
    Over {
        channel: 0,
        t0: 1.0,
        raw: "CQ TEST DL1ABC DL1ABC TEST",
        own: "CQ TEST DL1ABC DL1ABC TEST",
    },
    Over {
        channel: 1,
        t0: 2.0,
        raw: "CQ TEST S52AE S52AE",
        own: "CQ TEST S52AB S52AB",
    },
    Over {
        channel: 0,
        t0: 6.0,
        raw: "OK1ABE",
        own: "OK1ABC",
    },
    Over {
        channel: 0,
        t0: 8.5,
        raw: "OK1ABE 5NN 14",
        own: "OK1ABC 5NN 15",
    },
    Over {
        channel: 1,
        t0: 12.0,
        raw: "TU S52AB TEST",
        own: "TU S52AB TEST",
    },
];

/// A contact of two operators who take their time.
const RAGCHEW: [Over; 2] = [
    Over {
        channel: 0,
        t0: 1.0,
        raw: "SP9XYZ DE DL1ABE GM UR RST 559 559 NAME HANT HANT QTH BERLIE BERLIE HW? SP9XYZ DE DL1ABE KN",
        own: "SP9XYZ DE DL1ABC GM UR RST 579 579 NAME HANS HANS QTH BERLIN BERLIN HW? SP9XYZ DE DL1ABC KN",
    },
    Over {
        channel: 0,
        t0: 14.0,
        raw: "SP9XYZ DE DL1ABC RIG IC7300 PWR 100W ANT DIPOLE SP9XYZ DE DL1ABC K",
        own: "SP9XYZ DE DL1ABC RIG IC7300 PWR 100W ANT DIPOLE SP9XYZ DE DL1ABC K",
    },
];

/// A DX station that works split.
const DX: [Over; 5] = [
    Over {
        channel: 0,
        t0: 1.0,
        raw: "TU ZL7DX UP",
        own: "TU ZL7DX UP",
    },
    Over {
        channel: 0,
        t0: 5.0,
        raw: "DL1ABE 5NN",
        own: "DL1ABC 5NN",
    },
    Over {
        channel: 0,
        t0: 9.0,
        raw: "TU ZL7DX UP",
        own: "TU ZL7DX UP",
    },
    Over {
        channel: 0,
        t0: 13.0,
        raw: "K1ABE 5NN",
        own: "K1ABC 5NN",
    },
    Over {
        channel: 0,
        t0: 17.0,
        raw: "TU ZL7DX UP",
        own: "TU ZL7DX UP",
    },
];

/// The work areas with the scene that is heard in each.
const AREAS: [(&str, &[Over]); 5] = [
    (r#""workspace":"contest""#, &CONTEST),
    (r#""workspace":"contest","per_channel":true"#, &CONTEST),
    (r#""workspace":"dx","dx_call":"ZL7DX""#, &DX),
    (r#""workspace":"ragchew""#, &RAGCHEW),
    (r#""workspace":"contest""#, &DX),
];

/// `cards` without the chips and the notes, which wait, and without the marks.
fn at_once(cards: &Value) -> Value {
    let mut v = cards.clone();
    for waits in ["calls", "notes"] {
        v[waits] = Value::Null;
    }
    without_marks(&mut v);
    v
}

/// Without what the page says of the two readings.
fn without_marks(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for mark in ["first", "unjudged", "calls_wait", "first_call"] {
                o.remove(mark);
            }
            o.values_mut().for_each(without_marks);
        }
        Value::Array(a) => a.iter_mut().for_each(without_marks),
        _ => {}
    }
}

#[test]
fn the_first_reading_is_on_the_cards_at_once_and_the_list_waits() {
    for (view, overs) in AREAS {
        let mut page = Page::new(view, scene(Reads::Both, overs, &[]));
        let mut first = Page::new(view, scene(Reads::First, overs, &[]));
        // the first transmission is judged after it has ended
        let judged = overs[0].end() + LATE_S;
        while page.now < (10.0 * judged) as u32 - 1 {
            let t = 0.1 * f64::from(page.now + 1);
            page.until(t);
            first.until(t);
            assert_eq!(at_once(&page.cards), at_once(&first.cards), "{view}, {t} s");
            let mut radar = page.radar.clone();
            without_marks(&mut radar);
            assert_eq!(radar, first.radar, "{view}, {t} s");
            assert_eq!(page.list(), [""; 0], "{view}, {t} s");
            // and the page says so when it has read a callsign
            assert_eq!(page.waits(), !first.list().is_empty(), "{view}, {t} s");
        }
        assert!(!first.list().is_empty() && !first.waits(), "{view}");
        page.until(judged + 0.1);
        assert!(!page.list().is_empty(), "{view}: its text is out");
    }
}

#[test]
fn in_the_end_the_page_shows_what_the_final_text_says() {
    for (view, overs) in AREAS {
        let end = overs[overs.len() - 1].end() + LATE_S + 1.0;
        let run = |reads| {
            let mut page = Page::new(view, scene(reads, overs, &[]));
            page.until(end);
            // two trackers number the callsigns of two channels each in its own order
            let mut cards = page.cards.clone();
            assert!(!page.waits() && !cards.to_string().contains("unjudged"));
            without_marks(&mut cards);
            let chips = cards["calls"].as_array_mut().unwrap();
            for c in chips.iter_mut() {
                c["id"] = Value::Null;
            }
            chips.sort_by_key(|c| c["call"].as_str().unwrap().to_string());
            (cards, page.radar.clone())
        };
        let (cards, radar) = run(Reads::Both);
        let (last_cards, last_radar) = run(Reads::Last);
        assert_eq!(cards, last_cards, "{view}");
        assert_eq!(radar, last_radar, "{view}");
        // the first reading alone says something else, or the scene proves nothing
        assert_ne!(cards, run(Reads::First).0, "{view}");
    }
}

#[test]
fn the_second_opinion_corrects_the_card_the_radar_the_list_and_the_notes() {
    let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST, &[]));
    p.until(5.0);
    assert_eq!(p.card(), ["DL1ABC", "-"]);
    assert_eq!(p.rows(), [(0, "DL1ABC"), (1, "S52AE")]);
    p.until(6.1);
    assert_eq!(p.rows(), [(0, "DL1ABC"), (1, "S52AB")]);
    assert_eq!(p.list(), ["S52AB", "DL1ABC"]);
    p.until(11.5);
    assert_eq!(p.card(), ["DL1ABC", "OK1ABE"]);
    // it is DL1ABC that sends `<callsign> 5NN 15`
    assert_eq!(p.cards["exchange"]["run"]["field"], "14");
    assert_eq!(
        p.list(),
        ["OK1ABC", "S52AB", "DL1ABC"],
        "its first call is judged"
    );
    p.until(12.5);
    assert_eq!(p.card(), ["DL1ABC", "OK1ABC"]);
    assert_eq!(p.cards["exchange"]["run"]["field"], "15");
    p.until(16.0);
    assert_eq!(p.list(), ["S52AB", "OK1ABC", "DL1ABC"]);
    // the stations that the DX station works
    let mut p = Page::new(AREAS[2].0, scene(Reads::Both, &DX, &[]));
    let worked = |p: &Page| -> Vec<String> {
        let all = p.cards["dx"]["worked"].as_array().unwrap().iter();
        all.map(|w| w["call"].as_str().unwrap().to_string())
            .collect()
    };
    p.until(7.5);
    assert_eq!(worked(&p), ["DL1ABE"]);
    p.until(8.5);
    assert_eq!(worked(&p), ["DL1ABC"]);
    // the notes have nothing until the text is out
    let mut p = Page::new(AREAS[3].0, scene(Reads::Both, &RAGCHEW, &[]));
    let notes =
        |p: &Page| ["their_call", "name", "qth", "rst_for_me"].map(|f| p.note(f).to_string());
    p.until(RAGCHEW[0].end() + 1.5);
    assert_eq!(notes(&p), [""; 4]);
    p.until(RAGCHEW[0].end() + LATE_S + 0.6);
    assert_eq!(notes(&p), ["DL1ABC", "HANS", "BERLIN", "579"]);
}

/// The engine sends a callsign of the first reading when its word has ended: that may be after the final text of the transmission.
#[test]
fn a_callsign_of_the_first_reading_that_comes_after_the_final_text_does_not_count() {
    let mut evs = scene(Reads::Both, &CONTEST[..4], &[]);
    let late = 0.3 + LATE_S - 1.0;
    let mut moved = 0;
    for (t, e) in &mut evs {
        let EngineEvent::CallCandidate(c) = e else {
            continue;
        };
        // the last word of a transmission
        if *t > c.t_last + 0.5 {
            *t += late;
            moved += 1;
        }
    }
    evs.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(moved >= 2, "{moved}");
    for view in [AREAS[0].0, AREAS[1].0] {
        let mut usual = Page::new(view, scene(Reads::Both, &CONTEST[..4], &[]));
        let mut page = Page::new(view, evs.clone());
        page.until(14.0);
        usual.until(14.0);
        assert_eq!(page.cards, usual.cards, "{view}");
        assert_eq!(page.radar, usual.radar, "{view}");
    }
}

#[test]
fn what_was_sent_before_a_clear_is_for_the_undo() {
    // 11.0 s: the list has nothing of the last transmission yet, and the card has its first reading
    let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST[..4], &[]));
    p.until(11.0);
    let before = p.cards["exchange"].clone();
    p.s.clear_cards();
    p.until(13.5);
    assert_eq!(p.list(), [""; 0]);
    assert_eq!(p.card(), ["-", "-"]);
    assert!(p.s.undo_clear_cards());
    p.look();
    let mut whole = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST[..4], &[]));
    whole.until(13.5);
    assert_eq!(p.cards["calls"], whole.cards["calls"]);
    // the card comes back as it was, and reads what was judged while it was away with the next tick
    let mut now = p.cards["exchange"].clone();
    without_marks(&mut now);
    let mut then = before;
    without_marks(&mut then);
    assert_eq!(now, then);
    p.until(15.0);
    whole.until(15.0);
    assert_eq!(p.cards, whole.cards);
    assert_eq!(p.card(), ["DL1ABC", "OK1ABC"]);
    // back before the text is judged: as if nothing had been
    let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST[..4], &[]));
    p.until(10.5);
    p.s.clear_cards();
    p.until(11.0);
    assert!(p.s.undo_clear_cards());
    p.until(15.0);
    assert_eq!(p.cards, whole.cards);
    assert_eq!(p.card(), ["DL1ABC", "OK1ABC"]);
    // the notes of a contact: the clear comes when it was sent and not judged
    let mut p = Page::new(AREAS[3].0, scene(Reads::Both, &RAGCHEW[..1], &[]));
    let judged = RAGCHEW[0].end() + LATE_S;
    p.until(judged - 0.5);
    p.s.clear_cards();
    p.until(judged + 1.0);
    assert_eq!((p.list(), p.note("name")), (vec![], ""));
    assert!(p.s.undo_clear_cards());
    p.look();
    let mut whole = Page::new(AREAS[3].0, scene(Reads::Both, &RAGCHEW[..1], &[]));
    whole.until(judged + 1.0);
    assert_eq!(p.cards, whole.cards);
    assert_eq!(
        (p.list(), p.note("name")),
        (vec!["DL1ABC", "SP9XYZ"], "HANS")
    );
}

#[test]
fn a_clear_leaves_the_next_transmission_alone() {
    for (view, overs) in [(AREAS[0].0, &CONTEST[..4]), (AREAS[3].0, &RAGCHEW[..])] {
        let last = overs[overs.len() - 1];
        let mut p = Page::new(view, scene(Reads::Both, overs, &[]));
        // the one before the last is judged, the last one has not begun
        p.until(last.t0 - 0.2);
        p.s.clear_cards();
        p.until(last.end() + LATE_S + 1.0);
        // a page that began then
        let mut fresh = Page::new(view, scene(Reads::Both, &[last], &[]));
        fresh.until(last.end() + LATE_S + 1.0);
        assert_eq!(p.list(), fresh.list(), "{view}");
        // (the contact before the clear is in the history of the notes)
        assert_eq!(
            p.cards["notes"]["fields"], fresh.cards["notes"]["fields"],
            "{view}"
        );
        assert!(!p.list().is_empty(), "{view}");
    }
}

/// T40.9: what the operator sends is in the text and nowhere else, in both readings.
#[test]
fn the_own_transmission_is_in_neither_reading() {
    let overs = [
        CONTEST[0],
        over(0, 6.0, "DL1ABC DE SP9XYE", "DL1ABC DE SP9XYZ/P"),
        over(0, 10.0, "OK1ABE 5NN 14", "OK1ABC 5NN 15"),
    ];
    let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &overs, &[]));
    p.until(5.9).s.set_transmitting(true);
    p.until(8.0).s.set_transmitting(false);
    p.until(14.0);
    let mut without = Page::new(AREAS[0].0, scene(Reads::Both, &[overs[0], overs[2]], &[]));
    without.until(14.0);
    assert_eq!(p.list(), ["OK1ABC", "DL1ABC"]);
    assert_eq!(p.cards["exchange"], without.cards["exchange"]);
    // the same in the first reading
    p = Page::new(AREAS[0].0, scene(Reads::Both, &overs, &[]));
    p.until(5.9).s.set_transmitting(true);
    p.until(8.0).s.set_transmitting(false);
    p.until(9.5);
    assert_eq!(p.card(), ["DL1ABC", "-"]);
}

/// The rest of the text comes right before the end of a channel, and the station comes back on a new channel at the same tone.
#[test]
fn a_channel_that_closes_is_judged_and_the_next_one_begins_anew() {
    let overs = [
        CONTEST[0],
        over(0, 6.0, "OK1ABE 5NN 14", "OK1ABC 5NN 15"),
        over(10, 9.0, "TU DL1ABE TEST", "TU DL1ABC TEST"),
        over(10, 13.0, "SP5XYE", "SP5XYZ"),
    ];
    let closes = [(0, 7.5)];
    for view in [AREAS[0].0, AREAS[1].0] {
        let run = |reads, t| {
            let mut p = Page::new(view, scene(reads, &overs, &closes));
            p.until(t);
            p
        };
        let p = run(Reads::Both, 7.4);
        assert_eq!(p.card(), ["DL1ABC", "OK1ABE"], "{view}");
        assert_eq!(p.list(), ["DL1ABC"], "{view}");
        let p = run(Reads::Both, 8.1);
        assert_eq!(p.card(), ["DL1ABC", "OK1ABC"], "{view}");
        assert_eq!(p.list(), ["OK1ABC", "DL1ABC"], "{view}");
        // the first reading of the new channel, then its final text
        let p = run(Reads::Both, 12.0);
        assert_eq!(p.list(), ["OK1ABC", "DL1ABC"], "{view}: DL1ABE waits");
        let (mut both, mut last) = (run(Reads::Both, 17.0), run(Reads::Last, 17.0));
        without_marks(&mut both.cards);
        without_marks(&mut last.cards);
        assert_eq!(both.cards, last.cards, "{view}");
        assert_eq!(both.radar, last.radar, "{view}");
        assert_eq!(both.list(), ["SP5XYZ", "DL1ABC", "OK1ABC"], "{view}");
    }
}

/// The callsign that the first reading has in the last word of a channel comes after the end of the channel, and the final text has said by then who it was.
#[test]
fn a_callsign_of_the_first_reading_that_comes_after_the_end_of_the_channel_does_not_count() {
    let run = |view, reads| {
        let mut evs = scene(
            reads,
            &[over(0, 6.0, "TU SP5XYE", "TU SP5XYZ")],
            &[(0, 7.2)],
        );
        // the channel comes back with the same number, and without a second opinion
        evs.extend(scene(Reads::First, &[over(0, 12.0, "CQ DL1ABC", "")], &[]));
        let mut p = Page::new(view, evs);
        p.until(8.0);
        p
    };
    for view in [AREAS[0].0, AREAS[1].0] {
        let (mut both, last) = (run(view, Reads::Both), run(view, Reads::Last));
        assert_eq!(both.list(), ["SP5XYZ"], "{view}");
        assert_eq!(both.rows()[0], (0, "SP5XYZ"), "{view}");
        assert_eq!(both.cards, last.cards, "{view}");
        assert_eq!(both.radar, last.radar, "{view}");
        assert_eq!(both.until(14.0).list()[0], "DL1ABC", "{view}");
    }
}

/// The radio says that the operator transmits when the end of the station's text is on the card already: that has its final text too.
#[test]
fn an_own_transmission_takes_nothing_off_the_card_that_was_there_before() {
    let overs = [CONTEST[0], over(0, 6.0, "OK1ABE 5NN 14", "OK1ABC 5NN 15")];
    let run = |own: bool| {
        let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &overs, &[]));
        // (what comes up to half a second before a transmission counts as its beginning)
        p.until(overs[1].end() + 0.2).s.set_transmitting(own);
        assert_eq!(p.card(), ["DL1ABC", "OK1ABE"]);
        p.until(9.0).s.set_transmitting(false);
        p.until(11.0);
        p
    };
    let (mut p, mut without) = (run(true), run(false));
    assert_eq!(p.list(), ["OK1ABC", "DL1ABC"]);
    assert_eq!(p.cards, without.cards);
    assert_eq!(p.cards["exchange"]["run"]["field"], "15");
    assert_eq!(p.radar, without.radar);
    // and what is sent later is heard as ever
    for p in [&mut p, &mut without] {
        p.evs = scene(Reads::First, &[over(0, 12.0, "TU DL1ABC TEST", "")], &[]);
        p.until(15.0);
    }
    assert_eq!(p.cards, without.cards);
}

#[test]
fn a_swap_of_the_roles_stays_when_the_text_is_judged() {
    let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST[..4], &[]));
    p.until(11.0);
    p.s.swap_exchange_roles(None);
    p.until(11.1);
    assert_eq!(p.card(), ["OK1ABE", "DL1ABC"]);
    p.until(14.0);
    assert_eq!(p.card(), ["OK1ABC", "DL1ABC"]);
    assert_eq!(p.cards["exchange"]["swapped"], true);
}

/// The Radar is fed in the Contest area only: one that is switched on in the middle of a scene has what comes from then on, in both readings.
#[test]
fn a_radar_that_is_switched_on_later_has_no_text_from_before() {
    let mut p = Page::new(AREAS[2].0, scene(Reads::Both, &CONTEST, &[]));
    p.until(5.0);
    p.s.set_view(r#"{"workspace":"contest","exchange":"RstZone","collect_channels":true}"#)
        .unwrap();
    // the final text of 7.3 s is that of a transmission the Radar did not hear
    p.until(8.0);
    assert_eq!(p.rows(), [(0, "-"), (1, "-")]);
    p.until(17.0);
    assert_eq!(p.rows(), [(0, "-"), (1, "S52AB")]);
    assert_eq!(
        p.card(),
        ["DL1ABC", "OK1ABC"],
        "the card was fed all the time"
    );
}

/// The operator looks at another area for a moment, and what a row of the Radar has heard is judged then: the row has it when he comes back.
#[test]
fn a_look_at_another_area_takes_nothing_off_the_radar() {
    let run = |away: bool| {
        let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST, &[]));
        // the last transmission of channel 0 has ended, and is judged at 11.7 s
        for (area, until) in [("contest", 10.5), ("ragchew", 11.8), ("contest", 17.0)] {
            if away {
                let view =
                    json!({"workspace": area, "exchange": "RstZone", "collect_channels": true});
                p.s.set_view(&view.to_string()).unwrap();
            }
            p.until(until);
        }
        p.radar
    };
    assert_eq!(run(true), run(false));
}

/// SPEC §35: the card says which values only the first reading has, and a value that the second opinion put in the place of another has that one beside it.
#[test]
fn a_value_of_the_first_reading_says_so_and_one_that_was_put_in_its_place_has_it_beside_it() {
    let mark = |text: &str| json!({"text": text, "second": true});
    let mut p = Page::new(AREAS[1].0, scene(Reads::Both, &CONTEST[..4], &[]));
    p.until(11.5);
    let x = &p.cards["exchange"];
    assert_eq!(Page::stations(x), ["DL1ABC", "OK1ABE"]);
    assert!(x["run"].get("first").is_none() && x["caller"].get("first").is_none());
    // its CQ is judged, and the transmission with the exchange is not
    for card in [x, &x["channels"][0]] {
        assert_eq!(card["run"]["unjudged"], json!(["report", "field"]));
        assert_eq!(card["caller"]["unjudged"], json!(["call"]));
    }
    assert!(x["channels"][1]["run"].get("unjudged").is_none());
    p.until(12.5);
    let x = p.cards["exchange"].clone();
    assert_eq!(Page::stations(&x), ["DL1ABC", "OK1ABC"]);
    assert!(!x.to_string().contains("unjudged"), "{x}");
    // DL1ABC was read right, and so was its report
    let of_run = json!({"field": mark("14")});
    let of_caller = json!({"call": mark("OK1ABE")});
    assert_eq!(
        (&x["run"]["first"], &x["caller"]["first"]),
        (&of_run, &of_caller)
    );
    // the same on the card of its channel; the other card has the mark of its own station
    let channels = x["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 2);
    assert_eq!(channels[0]["run"]["first"], of_run);
    assert_eq!(channels[0]["caller"]["first"], of_caller);
    assert_eq!(channels[1]["run"]["call"], "S52AB");
    assert_eq!(channels[1]["run"]["first"], json!({"call": mark("S52AE")}));
    // a clear and its undo leave the marks
    p.s.clear_cards();
    p.look();
    assert!(!p.cards.to_string().contains("\"first\""));
    p.s.undo_clear_cards();
    p.look();
    assert_eq!(p.cards["exchange"], x);
    // the first reading has the callsign now, and the card keeps saying what it was: until the next contact there
    let next = over(1, 17.0, "K1ABC 5NN 15", "K1ABC 5NN 15");
    let overs = [&CONTEST[..], &[next]].concat();
    let mut p = Page::new(AREAS[1].0, scene(Reads::Both, &overs, &[]));
    let of_the_other = |p: &Page| p.cards["exchange"]["channels"][1]["run"]["first"].clone();
    for t in [13.5, 16.5] {
        p.until(t);
        assert_eq!(of_the_other(&p), json!({"call": mark("S52AE")}), "{t} s");
        assert_eq!(
            p.cards["exchange"]["channels"][0]["caller"]["first"],
            of_caller
        );
    }
    p.until(19.5);
    assert_eq!(
        p.cards["exchange"]["channels"][1]["caller"]["call"],
        "K1ABC"
    );
    assert_eq!(of_the_other(&p), Value::Null);
    // without a second opinion the page says nothing of the two readings
    for reads in [Reads::First, Reads::Last] {
        let mut p = Page::new(AREAS[1].0, scene(reads, &CONTEST, &[]));
        while p.now < 160 {
            p.until(0.1 * f64::from(p.now + 1));
            let json = p.cards.to_string();
            for of_two in ["\"first\"", "unjudged", "calls_wait"] {
                assert!(!json.contains(of_two), "{reads:?}: {json}");
            }
        }
    }
}

/// The alarm for the own callsign comes at the first reading as ever, and once more when only the second opinion has the callsign.
#[test]
fn the_alarm_comes_again_for_a_callsign_that_only_the_second_opinion_has() {
    let overs = [
        over(0, 1.0, "SP9XYG DE DL1ABC K", "SP9XYZ DE DL1ABC K"),
        over(0, 20.0, "SP9XYZ 5NN 14", "SP9XYZ 5NN 15"),
        // the operator's own CQ, and one that he sends while the page knows it
        over(0, 40.0, "CQ TEST SP9XYG", "CQ TEST SP9XYZ"),
        over(0, 60.0, "SP9XYG DE OK1ABC", "SP9XYZ DE OK1ABC"),
    ];
    let alarms = |reads| {
        let mut p = Page::new(AREAS[0].0, scene(reads, &overs, &[]));
        let mut all = Vec::new();
        for i in 1..800 {
            if i == 595 || i == 625 {
                p.s.set_transmitting(i == 595);
            }
            p.until(0.1 * f64::from(i));
            for e in p.out.drain(..).filter(|e| e["type"] == "mycall") {
                all.push((i, e));
            }
        }
        all
    };
    let kinds = |all: &[(u32, Value)]| -> Vec<(String, String, bool)> {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let of = |(_, e): &(u32, Value)| {
            (
                text(&e["kind"]),
                text(&e["heard"]),
                e.get("second").is_some(),
            )
        };
        all.iter().map(of).collect()
    };
    let row = |kind: &str, heard: &str, second| (kind.to_string(), heard.to_string(), second);
    let (both, first) = (alarms(Reads::Both), alarms(Reads::First));
    let of_first = [row("near", "SP9XYG", false), row("exact", "SP9XYZ", false)];
    assert_eq!(kinds(&first), of_first);
    let again = row("exact", "SP9XYZ", true);
    assert_eq!(
        kinds(&both),
        [&of_first[..1], &[again], &of_first[1..]].concat()
    );
    // it comes with the text, and belongs to the same transmission; the others are the same, at the same moment
    let (at, e) = &both[1];
    assert_eq!(*at, (10.0 * (overs[0].end() + LATE_S)).ceil() as u32);
    assert_eq!(
        (&e["second"], &e["t_para"]),
        (&json!(true), &both[0].1["t_para"])
    );
    assert_eq!([&both[..1], &both[2..]].concat(), first);
}

/// A similar callsign of the first reading that is out only after the exact one of the final text comes as what it is, so the page beeps for it as ever.
#[test]
fn a_similar_callsign_that_is_late_comes_as_itself() {
    let o = over(0, 1.0, "TEST SP9XYG", "TEST SP9XYZ");
    let mut evs = scene(Reads::Both, &[o], &[]);
    // the final text is out before the end of the last word of the first reading is known
    for (t, e) in &mut evs {
        if *t > o.end() + 1.5 {
            *t = o.end() + 0.5;
            if let EngineEvent::FinalText { t: up_to, .. } = e {
                *up_to = *t;
            }
        }
    }
    evs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut p = Page::new(AREAS[0].0, evs);
    p.until(10.0);
    let alarm = |e: &Value| [&e["kind"], &e["heard"], &e["second"]].map(Value::clone);
    let alarms = p.out.iter().filter(|e| e["type"] == "mycall").map(alarm);
    assert_eq!(
        alarms.collect::<Vec<_>>(),
        [
            [json!("exact"), json!("SP9XYZ"), json!(true)],
            [json!("near"), json!("SP9XYG"), Value::Null]
        ]
    );
}

/// The final text itself is nothing the page is told, and it changes nothing of the text, its words, the senders and the letters.
#[test]
fn the_text_of_the_page_does_not_know_of_the_final_text() {
    let mut p = Page::new(AREAS[0].0, scene(Reads::Both, &CONTEST, &[]));
    let mut without = scene(Reads::Both, &CONTEST, &[]);
    without.retain(|(_, e)| !matches!(e, EngineEvent::FinalText { .. }));
    let mut w = Page::new(AREAS[0].0, without);
    p.until(17.0);
    w.until(17.0);
    assert_eq!(p.out, w.out);
    assert!(p.out.len() > 50);
    // the events of a portion that has nothing else
    let text = CONTEST[4].last();
    let json =
        p.s.push_events(vec![final_text(1, 18.0, text, vec![])], 17.0);
    assert_eq!(json, "[]");
}

/// M41: the spots are made of the final text.
#[test]
fn the_spots_wait_for_the_second_opinion() {
    let overs = [
        over(0, 1.0, "CQ TEST SP9ABE SP9ABE", "CQ TEST SP9ABC SP9ABC"),
        over(1, 12.0, "CQ TEST SP9ABE SP9ABE", "CQ TEST SP9ABC SP9ABC"),
    ];
    let spots = |reads| -> Vec<(u32, String)> {
        let mut p = Page::new(AREAS[0].0, scene(reads, &overs, &[]));
        p.s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#)
            .unwrap();
        p.s.set_spots_radio(r#"{"freq_hz":7010000,"mode":"cw","display":"signal","pitch_hz":600}"#)
            .unwrap();
        let mut all = Vec::new();
        for i in 1..400 {
            p.until(0.1 * f64::from(i));
            if let Some(json) = p.s.take_spots() {
                let new: Vec<Value> = serde_json::from_str(&json).unwrap();
                all.extend(
                    new.iter()
                        .map(|x| (i, x["call"].as_str().unwrap().to_string())),
                );
            }
        }
        all
    };
    let (both, first) = (spots(Reads::Both), spots(Reads::First));
    assert!(
        !first.is_empty() && first.iter().all(|(_, call)| call == "SP9ABE"),
        "{first:?}"
    );
    assert!(
        !both.is_empty() && both.iter().all(|(_, call)| call == "SP9ABC"),
        "{both:?}"
    );
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The files of the page for a context with the second opinion.
fn real_assets() -> Assets {
    let d = root().join("models/cw-v1-s-v7");
    let text = |file: &str| std::fs::read_to_string(root().join(file)).unwrap();
    Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        lm_json: Some(text("models/lm-ragchew-open-v2.json")),
        second_lm_json: Some(text("models/lm-v1.json")),
        scp: Some(b"DL1XYZ\nSP9ABC\n".to_vec()),
        words: Some(text("databases/scowl-60.txt")),
        abbrev: Some(text("databases/cw-abbrev.txt")),
        ..Assets::default()
    }
}

/// T67.32: several channels at one desk. With answers that come in time each has the same revisions as with readings made in place. When nobody answers, the
/// session makes none itself while the stations send: the readings are left out, and every character still gets its final text.
#[test]
fn many_channels_share_the_other_worker_and_none_of_them_waits_for_it() {
    let text = "CQ TEST SP9ABC SP9ABC TEST = CQ TEST SP9ABC SP9ABC TEST";
    let mut audio = vec![0.0f32; 0];
    for (i, hz) in [500.0, 1200.0, 1900.0].into_iter().enumerate() {
        let own = sent(text, 11 + i as u64, hz, -4.2, vec![]);
        audio.resize(audio.len().max(own.len()), 0.0);
        audio.iter_mut().zip(own).for_each(|(a, x)| *a += x / 3.0);
    }
    let json =
        r#"{"mode":"multi","sample_rate":8000,"context":{"second":true,"profile":"General"}}"#;
    let config = parse_config(json).unwrap();
    // the answer to an order comes `late` blocks after it (`None`: the desk is closed)
    let run = |late: Option<usize>| {
        let assets = real_assets();
        let there = Second::new(&config, &real_assets()).unwrap();
        assets.desk.set_open(late.is_some());
        let mut s = Session::new(&config, &assets).unwrap();
        let mut got: Vec<Value> = Vec::new();
        let mut take = |json: String| {
            got.extend(serde_json::from_str::<Vec<Value>>(&json).unwrap());
        };
        let mut open: Vec<(usize, Vec<u8>)> = Vec::new();
        for (i, block) in audio.chunks(341).enumerate() {
            take(s.push_audio(block));
            open.extend(assets.desk.take().map(|order| (i, order)));
            let late = late.unwrap_or_default();
            while open.first().is_some_and(|x| i >= x.0 + late) {
                assets.desk.answer(there.read(&open.remove(0).1));
            }
        }
        let left_out = assets.desk.left_out();
        take(s.finish());
        assert_eq!(assets.desk.waiting(), 0);
        // the characters and the revisions of each channel
        let mut own: BTreeMap<u64, [Vec<String>; 2]> = BTreeMap::new();
        let mut seconds = 0;
        for e in &got {
            let kind = ["char", "revision"].iter().position(|k| e["type"] == *k);
            if let (Some(kind), Some(channel)) = (kind, e["channel"].as_u64()) {
                own.entry(channel).or_default()[kind].push(e.to_string());
                seconds += usize::from(e["second"] == true);
            }
        }
        (own, seconds, left_out)
    };
    let (here, all, _) = run(None);
    assert!(here.len() == 3 && all >= 6, "{} {all}", here.len());
    for late in [0, 20] {
        let (there, _, left_out) = run(Some(late));
        assert!(there == here && left_out == 0, "{late}: {left_out}");
    }
    let (silent, seconds, left_out) = run(Some(usize::MAX / 2));
    assert!(left_out >= 3 && seconds < all, "{left_out} {seconds} {all}");
    for (channel, [chars, _]) in &here {
        assert_eq!(&silent[channel][0], chars, "channel {channel}");
    }
}

/// T74.1b: "wait longer, correct better" reaches the engine: a long conversation is cut at other places, and the first reading stays the same. In the mode for
/// many signals it changes nothing.
#[test]
fn a_conversation_waits_for_later_sound_only_when_the_page_says_so() {
    let text = "GM DR OM TNX FER CALL UR RST 579 579 NAME IS PIOTR PIOTR QTH KRAKOW KRAKOW WX RAIN TEMP 8 C RIG 100 W ANT DIPOLE HW CPY";
    let audio = weak(text, 3);
    let run = |mode: &str, later: bool| {
        let json = format!(
            r#"{{"mode":"{mode}","sample_rate":8000,"context":{{"second":true,"rolling":true,"rolling_preset":true,"later_sound":{later},"profile":"General"}}}}"#
        );
        let config = parse_config(&json).unwrap();
        let mut s = Session::new(&config, &real_assets()).unwrap();
        let mut events: Vec<Value> = Vec::new();
        for block in audio.chunks(341) {
            events.extend(serde_json::from_str::<Vec<Value>>(&s.push_audio(block)).unwrap());
        }
        events.extend(serde_json::from_str::<Vec<Value>>(&s.finish()).unwrap());
        let of = |kind: &str| -> Vec<Value> {
            events
                .iter()
                .filter(|e| e["type"] == kind)
                .cloned()
                .collect()
        };
        (of("char"), of("revision"))
    };
    let (off, on) = (run("fixed", false), run("fixed", true));
    assert!(!off.0.is_empty() && off.0 == on.0);
    assert!(off.1.len() >= 2);
    assert_ne!(off.1, on.1);
    assert_eq!(run("multi", false), run("multi", true));
}

/// T67.27: with the readings made by the reader of another worker, whenever the answers come, the page gets the same revisions bit for bit, and the text of
/// none is lost when that worker answers no more. An answer that comes too late for its text is left out.
#[test]
fn the_page_gets_the_same_revisions_when_another_worker_makes_the_readings() {
    let text = "CQ TEST SP9ABC SP9ABC TEST";
    let audio: Vec<f32> = (2..5).flat_map(|seed| weak(text, seed)).collect();
    let rolling = r#"{"mode":"fixed","sample_rate":8000,"context":{"second":true,"rolling":true,"rolling_preset":true,"profile":"General"}}"#;
    let plain =
        r#"{"mode":"fixed","sample_rate":8000,"context":{"second":true,"profile":"General"}}"#;
    for json in [rolling, plain] {
        let config = parse_config(json).unwrap();
        // the answer to an order comes `late` blocks after it; from the block `shut` on nobody answers
        let run = |late: Option<usize>, shut: usize| {
            let assets = real_assets();
            // (it has assets of its own, as in a worker)
            let there = Second::new(&config, &real_assets()).unwrap();
            assets.desk.set_open(late.is_some());
            let mut s = Session::new(&config, &assets).unwrap();
            let (mut revisions, mut made) = (Vec::new(), 0);
            let mut take = |json: String| {
                let events: Vec<Value> = serde_json::from_str(&json).unwrap();
                let one = |e: Value| (e["type"] == "revision").then(|| e.to_string());
                revisions.extend(events.into_iter().filter_map(one));
            };
            let mut open: Vec<(usize, Vec<u8>)> = Vec::new();
            for (i, block) in audio.chunks(341).enumerate() {
                take(s.push_audio(block));
                if i == shut {
                    assets.desk.set_open(false);
                    open.clear();
                }
                open.extend(assets.desk.take().map(|order| (i, order)));
                while open
                    .first()
                    .is_some_and(|x| i >= x.0 + late.unwrap_or_default())
                {
                    assets.desk.answer(there.read(&open.remove(0).1));
                    made += 1;
                }
            }
            take(s.finish());
            assert_eq!(assets.desk.waiting(), 0);
            (revisions, made)
        };
        let (here, made) = run(None, usize::MAX);
        assert!(here.len() >= 3 && made == 0, "{here:?}");
        // (20 blocks are 0.85 s: an answer that comes after more than 1.0 s belongs to a slow computer, on which no word waits for the next
        // stretch, so the revisions would differ, T67.79)
        for late in [0, 20] {
            let (there, made) = run(Some(late), usize::MAX);
            assert_eq!(there, here);
            // (without segments the last one may still be open at the end)
            assert!(made >= 2, "{made}");
        }
        // it stops answering
        let half = audio.len() / 341 / 2;
        assert_eq!(run(Some(20), half).0, here);
        // ... and never answered in time before (T67.33e): the first reading stays where it was too late, and everything after the stop is the same
        let (there, made) = run(Some(400), half);
        assert!(made <= 1, "{made}");
        let value = |r: &String| serde_json::from_str::<Value>(r).unwrap();
        let (there_v, here_v): (Vec<Value>, Vec<Value>) = (
            there.iter().map(value).collect(),
            here.iter().map(value).collect(),
        );
        let left: Vec<&Value> = here_v.iter().filter(|h| !there_v.contains(h)).collect();
        let shut_s = (half * 341) as f64 / 8000.0;
        assert!(!left.is_empty());
        for h in &left {
            assert!(h["t_end"].as_f64().unwrap() < shut_s - 1.0, "{h}");
        }
        // what comes in their place is the same part with the text of the context
        for t in there_v.iter().filter(|t| !here_v.contains(t)) {
            assert!(t["second"].is_null(), "{t}");
            let same = |h: &&&Value| {
                if ["t_start", "t_end", "raw"].iter().all(|k| h[k] == t[k]) {
                    return true;
                }
                // a word that waited (T67.79): the read revision ends before it, the unread one still has the letters up to the border, and the
                // revision after the read one begins with them
                let [raw, had] = [t, **h].map(|v| v["raw"].as_str().unwrap());
                let next = here_v.iter().skip_while(|v| *v != **h).nth(1);
                json == rolling
                    && h["t_start"] == t["t_start"]
                    && h["t_end"].as_f64() < t["t_end"].as_f64()
                    && raw.strip_prefix(had).zip(next).is_some_and(|(rest, n)| {
                        !rest.is_empty() && n["raw"].as_str().unwrap().starts_with(rest)
                    })
            };
            assert_eq!(left.iter().filter(same).count(), 1, "{t}");
        }
    }
}

#[test]
fn a_worker_for_the_second_opinion_needs_a_configuration_with_one() {
    let assets = real_assets();
    for json in [
        "{}",
        r#"{"decoder":"classic"}"#,
        r#"{"context":{"profile":"General"}}"#,
    ] {
        assert!(Second::new(&parse_config(json).unwrap(), &assets).is_err());
    }
    let config = parse_config(r#"{"context":{"second":true,"profile":"General"}}"#).unwrap();
    assert!(Second::new(&config, &Assets::default()).is_err());
    // what is no order is refused
    let second = Second::new(&config, &assets).unwrap();
    assert_eq!(second.read(&[1, 0, 0, 0, 0, 0, 0, 0, 5]).last(), Some(&0));
}

/// The real decoder, on a transmission that the network hears badly: the list and the card have the callsign of the text that stands on the page in the end.
#[test]
fn the_list_and_the_card_have_the_text_that_the_page_shows_in_the_end() {
    let d = root().join("models/cw-v1-s-v7");
    let lm = std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap();
    let assets = Assets {
        model_meta: std::fs::read_to_string(d.join("model.json")).unwrap(),
        model_stream: std::fs::read(d.join("model-stream.onnx")).unwrap(),
        lm_json: Some(lm.clone()),
        second_lm_json: Some(lm),
        ..Assets::default()
    };
    let audio = weak("CQ TEST SP9ABC SP9ABC TEST", 2);
    let run = |second: bool| {
        let config = format!(
            r#"{{"mode":"fixed","sample_rate":8000,"workspace":"contest","exchange":"RstZone","context":{{"second":{second},"profile":"General"}}}}"#
        );
        let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
        // every callsign that was on the list, the stations of the card in the order in which they came, and the text on the page: the characters
        // with the revisions in their places
        let (mut listed, mut card) = (Vec::new(), Vec::new());
        let (mut shown, mut read): (Vec<(f64, String)>, usize) = (Vec::new(), 0);
        let mut take = |s: &mut Session, json: String| {
            for e in serde_json::from_str::<Vec<Value>>(&json).unwrap() {
                let time = |name: &str| e[name].as_f64().unwrap();
                if e["type"] == "char" {
                    shown.push((time("time_s"), e["text"].as_str().unwrap().into()));
                }
                if e["type"] == "revision" {
                    read += usize::from(e["second"] == true);
                    let (from, to) = (time("t_start"), time("t_end"));
                    shown.retain(|c| !(from..=to).contains(&c.0));
                    let at = shown.partition_point(|c| c.0 < from);
                    shown.insert(at, (from, e["ctx"].as_str().unwrap().into()));
                }
            }
            let Some(json) = s.take_cards() else { return };
            let cards: Value = serde_json::from_str(&json).unwrap();
            let chips = cards["calls"].as_array().unwrap().iter();
            let mut new = chips
                .map(|c| c["call"].as_str().unwrap().to_string())
                .collect();
            listed.append(&mut new);
            let run = &cards["exchange"]["run"]["call"];
            if run.is_string() && card.last() != Some(run) {
                card.push(run.clone());
            }
        };
        for block in audio.chunks(2048) {
            let json = s.push_audio(block);
            take(&mut s, json);
        }
        let json = s.finish();
        take(&mut s, json);
        listed.sort();
        listed.dedup();
        let text: String = shown.into_iter().map(|c| c.1).collect();
        (listed, card, text, read)
    };
    let (listed, card, text, read) = run(true);
    assert_eq!(text, "CQ TEST SP9ABC SP9ABC TEST");
    assert!(read > 1, "it is read in parts: {read}");
    assert_eq!(listed, ["SP9ABC"], "the list waited for it");
    assert_eq!(card, ["SP9ATBC", "SP9ABC"], "the card did not wait");
    // without the second opinion the first reading stays
    let (listed, card, text, read) = run(false);
    assert_eq!((card, read), (vec![json!("SP9ATBC")], 0));
    assert!(text.contains("SP9ATBC"), "{text}");
    assert_eq!(listed, ["SP9ABC", "SP9ATBC"]);
}

/// T67.40, T67.56: the page listens to one station, so another one that sends 20 Hz beside it is taken out of the sound before the second reading, and
/// where it is not clear enough for that the first reading stays.
#[test]
fn the_first_reading_stays_where_another_station_sends_beside_ours() {
    use cw_sim::scenario::{QrmStation, Station};
    use cw_sim::{fading::Fading, keying::Fist, tx::TxParams};
    let text = "CQ TEST SP9ABC SP9ABC TEST";
    let other = |drift_hz_per_s: f64| QrmStation {
        start_s: 0.0,
        rel_db: 0.0,
        station: Station {
            text: "UR RST 5NN QTH LONDON NAME JOHN JOHN".into(),
            fist: Fist::machine(25.0),
            tx: TxParams {
                drift_hz_per_s,
                ..TxParams::clean(620.0)
            },
            fading: Fading::None,
        },
    };
    let json = r#"{"mode":"fixed","sample_rate":8000,"context":{"second":true,"rolling":true,"rolling_preset":true,"profile":"General"}}"#;
    let read = |snr_db: f64, qrm: Vec<QrmStation>| {
        let mut s = Session::new(&parse_config(json).unwrap(), &real_assets()).unwrap();
        let mut out = s.push_audio(&sent(text, 2, 600.0, snr_db, qrm));
        out.push_str(&s.finish());
        let texts = out.split(r#""ctx":""#).skip(1);
        let texts = texts.filter(|x| x.split('}').next().unwrap().contains(r#""second":true"#));
        let texts: Vec<&str> = texts.map(|x| x.split('"').next().unwrap()).collect();
        (texts.len(), texts.concat())
    };
    assert!(read(-11.0, vec![]).0 > 0);
    assert_eq!(read(6.0, vec![other(-4.0)]).0, 0);
    let (twice, texts) = read(6.0, vec![other(0.0)]);
    assert!(twice > 0);
    assert_eq!(texts, text);
}

/// `text` at 20 WPM, 11 dB under the noise of 2500 Hz.
fn weak(text: &str, seed: u64) -> Vec<f32> {
    sent(text, seed, 600.0, -11.0, vec![])
}

/// `text` at 20 WPM at the tone `hz`, with other stations.
fn sent(
    text: &str,
    seed: u64,
    hz: f64,
    snr_db: f64,
    qrm: Vec<cw_sim::scenario::QrmStation>,
) -> Vec<f32> {
    use cw_sim::scenario::{Scenario, Station};
    use cw_sim::{fading::Fading, keying::Fist, render::render, rx::RxParams, tx::TxParams};
    let (audio, _) = render(&Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 3.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(20.0),
            tx: TxParams::clean(hz),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db,
        qrm,
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    });
    audio
}
