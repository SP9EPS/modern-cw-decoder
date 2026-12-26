//! The dial of the radio, turned by hand, on sound (T39.36). A small band of stations whose tones move with the dial goes the way of the page: the
//! audio and the readings of the radio, each 250 ms in whole hertz and [`LAG_S`] late, into one [`Session`]. "Without the link" is the same audio and
//! no reading. The thresholds are the ones recorded before the code in `docs/QUESTIONS.md` (2026-12-23, the review of the dial); the tests fail beyond
//! any of them. The last results: `docs/results/t406-przesuniecie-torow.md`.
//!
//! With the numbers: `cargo test --release -p cw-web --test dial_sound -- --nocapture --test-threads 1`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_core::token::encode;
use cw_sim::keying::{key_text, Fist};
use cw_sim::tx::{envelope, TxParams};
use cw_web::{parse_config, Assets, Session};
use std::collections::BTreeMap;
use std::path::Path;

const RATE: f64 = 8000.0;
const BLOCK: usize = 400;
const BLOCK_S: f64 = BLOCK as f64 / RATE;
/// The tone that is listened to, and the pitch of the radio.
const TONE: f64 = 600.0;
/// How late a reading of the radio is, s.
const LAG_S: f64 = 0.2;

// ---------- the band ----------

/// A station that sends its text over and over.
struct Station {
    /// Its tone while the dial is at 0.
    tone: f64,
    wpm: f64,
    at_s: f64,
    pause_s: f64,
    text: String,
}

fn station(tone: f64, wpm: f64, at_s: f64, pause_s: f64, text: &str) -> Station {
    Station {
        tone,
        wpm,
        at_s,
        pause_s,
        text: text.into(),
    }
}

/// A station that calls CQ in a contest.
fn runs(call: &str, tone: f64, i: usize) -> Station {
    let text = format!("CQ TEST {call} {call} TEST");
    let (wpm, at_s) = (26.0 + (i % 5) as f64, 0.3 * (i % 7) as f64);
    station(tone, wpm, at_s, 1.0 + 0.2 * (i % 4) as f64, &text)
}

/// The sound of `seconds` with the dial at `dial(t)`, 20 dB in 2500 Hz each; the radio passes 250 to 3400 Hz.
fn sound(stations: &[Station], seconds: f64, dial: &dyn Fn(f64) -> f64) -> Vec<f32> {
    let n = (seconds * RATE) as usize;
    let mut rng = Rng::from_seed(7);
    let sigma = 0.02;
    let mut out: Vec<f64> = (0..n).map(|_| sigma * rng.normal()).collect();
    let amp = (2.0 * sigma * sigma * (2500.0 / 4000.0) * 100.0f64).sqrt();
    for s in stations {
        let tokens = encode(&s.text).unwrap();
        let key = key_text(&tokens, &Fist::machine(s.wpm), &mut rng);
        let len_s = key.marks.last().unwrap().t_off + s.pause_s;
        let env = envelope(&key, &TxParams::clean(TONE), 0.0, (len_s * RATE) as usize);
        let from = (s.at_s * RATE) as usize;
        let mut phase = 0.0f64;
        for (i, o) in out.iter_mut().enumerate() {
            let hz = s.tone - dial(i as f64 / RATE);
            phase = (phase + hz / RATE).fract();
            if i >= from && (250.0..3400.0).contains(&hz) {
                let e = f64::from(env[(i - from) % env.len()]);
                *o += amp * e * (std::f64::consts::TAU * phase).sin();
            }
        }
    }
    out.into_iter().map(|x| x as f32).collect()
}

// ---------- the session ----------

#[derive(Clone, Copy, PartialEq)]
enum Decoder {
    Classic,
    Neural,
}

/// What is asked of a run: many signals or the one at [`TONE`], the decoder, and until when a reading comes from the radio (`linked`).
struct Setup<'a> {
    many: bool,
    decoder: Decoder,
    linked: &'a dyn Fn(f64) -> bool,
}

/// A channel of the session.
#[derive(Default)]
struct Channel {
    opened_s: f64,
    closed_s: Option<f64>,
    /// The text and when each character came, s.
    text: Vec<(f64, String)>,
}

impl Channel {
    fn text(&self) -> String {
        self.text.iter().map(|x| x.1.as_str()).collect()
    }
}

/// The open channels after a block: id, tone, the callsign of its label.
struct Frame {
    t: f64,
    open: Vec<(u64, f64, Option<String>)>,
}

#[derive(Default)]
struct Run {
    channels: BTreeMap<u64, Channel>,
    frames: Vec<Frame>,
    /// The newest cards.
    cards: serde_json::Value,
}

impl Run {
    fn events(&mut self, t: f64, json: &str) {
        let list: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        for e in &list {
            let Some(id) = e["channel"].as_u64() else {
                continue;
            };
            let c = self.channels.entry(id).or_default();
            match e["type"].as_str().unwrap() {
                "opened" => c.opened_s = t,
                "closed" => c.closed_s = Some(t),
                "char" => c.text.push((t, e["text"].as_str().unwrap().into())),
                _ => {}
            }
        }
    }

    /// The words of every channel.
    fn has_word(&self, word: &str) -> bool {
        self.channels
            .values()
            .any(|c| c.text().split_whitespace().any(|w| w == word))
    }
}

fn assets(decoder: Decoder) -> Assets {
    let mut assets = Assets::default();
    if decoder == Decoder::Neural {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/cw-v1-s-v7");
        assets.model_meta = std::fs::read_to_string(dir.join("model.json")).unwrap();
        assets.model_stream = std::fs::read(dir.join("model-stream.onnx")).unwrap();
    }
    assets
}

/// The session over the sound, with a reading of the radio each 250 ms.
fn run(stations: &[Station], seconds: f64, dial: &dyn Fn(f64) -> f64, setup: &Setup) -> Run {
    let config = format!(
        r#"{{"sample_rate":8000,"mode":"{}","freq_hz":{TONE},"decoder":"{}","workspace":"contest","per_channel":true,"collect_channels":true}}"#,
        if setup.many { "multi" } else { "single" },
        if setup.decoder == Decoder::Neural {
            "neural"
        } else {
            "classic"
        }
    );
    let mut s = Session::new(&parse_config(&config).unwrap(), &assets(setup.decoder)).unwrap();
    let mut run = Run::default();
    let readings = |t: f64| (t / 0.25).floor();
    for (i, block) in sound(stations, seconds, dial).chunks(BLOCK).enumerate() {
        let t = (i + 1) as f64 * BLOCK_S;
        let json = s.push_audio(block);
        run.events(t, &json);
        if readings(t) > readings(t - BLOCK_S) && (setup.linked)(t) {
            let hz = 7_030_000.0 + dial((t - LAG_S).max(0.0)).round();
            let radio = format!(
                r#"{{"freq_hz":{hz},"mode":"cw","ptt":false,"display":"signal","pitch_hz":{TONE}}}"#
            );
            let json = s.read_dial(&radio, t).unwrap();
            run.events(t, &json);
        }
        if let Some(json) = s.take_cards() {
            run.cards = serde_json::from_str(&json).unwrap();
        }
        let list: Vec<serde_json::Value> = serde_json::from_str(&s.channels_json()).unwrap();
        let calls = run.cards["channel_calls"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let open = list.iter().map(|c| {
            let label = calls.iter().find(|x| x["channel"] == c["channel"]);
            let label = label.map(|x| x["call"].as_str().unwrap().replace("CQ ", ""));
            (
                c["channel"].as_u64().unwrap(),
                c["freq_hz"].as_f64().unwrap(),
                label,
            )
        });
        run.frames.push(Frame {
            t,
            open: open.collect(),
        });
    }
    run
}

/// Works the cases out four at a time, in their order.
fn each<C: Sync, R: Send>(cases: &[C], row: impl Fn(&C) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(c) = cases.get(i) else { break };
                let r = row(c);
                done.lock().unwrap().push((i, r));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|x| x.0);
    done.into_iter().map(|x| x.1).collect()
}

/// Letters that have to be put in, taken out or changed to make `b` of `a`.
fn edits(a: &str, b: &str) -> usize {
    let letters = |x: &str| x.chars().filter(|c| !c.is_whitespace()).collect::<Vec<_>>();
    let (a, b) = (letters(a), letters(b));
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let new = (last + usize::from(x != y))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            last = std::mem::replace(&mut row[j + 1], new);
        }
    }
    row[b.len()]
}

const ALWAYS: &dyn Fn(f64) -> bool = &|_| true;
const NEVER: &dyn Fn(f64) -> bool = &|_| false;

const CALLS: [&str; 20] = [
    "DL5QSL", "G4QRN", "OK1ABC", "SP5XYZ", "K1ABC", "ON4UN", "F6XYZ", "HA3NU", "LZ2BE", "YU7AV",
    "OH2BH", "SM5AJV", "LA8OM", "OZ1AA", "PA3EWP", "I2VXJ", "EA5RS", "CT1BOH", "S52AW", "9A3B",
];

/// Stations each 350 Hz up the band, the first one 250 Hz above the tone.
fn a_band(n: usize) -> Vec<Station> {
    (0..n)
        .map(|i| runs(CALLS[i % CALLS.len()], TONE + 250.0 + 350.0 * i as f64, i))
        .collect()
}

// ---------- the scenes ----------

/// The one signal while the dial goes slowly up the band: of the stations that went past the tone, how many were read whole, and the channels opened.
#[test]
fn a_slow_turn_reads_as_many_stations_as_without_the_link() {
    println!("Hz/s | decoder | link | stations past the tone | read whole | channels opened");
    let mut cases = Vec::new();
    for (speed, seconds) in [(5.0, 360.0), (10.0, 230.0), (20.0, 160.0)] {
        for decoder in [Decoder::Classic, Decoder::Neural] {
            cases.push((speed, seconds, decoder, false));
            cases.push((speed, seconds, decoder, true));
        }
    }
    let rows = each(&cases, |&(speed, seconds, decoder, link)| {
        let band = a_band((speed * seconds / 350.0) as usize + 8);
        let dial = move |t: f64| (t - 5.0).max(0.0) * speed;
        let linked = if link { ALWAYS } else { NEVER };
        let r = run(
            &band,
            seconds,
            &dial,
            &Setup {
                many: false,
                decoder,
                linked,
            },
        );
        let past = band
            .iter()
            .filter(|s| s.tone - dial(seconds) < TONE - 100.0);
        let past: Vec<&str> = past.map(|s| s.text.split(' ').nth(2).unwrap()).collect();
        let read = past.iter().filter(|c| r.has_word(c)).count();
        (past.len(), read, r.channels.len())
    });
    let mut sums = [(0, 0, 0); 2];
    for (c, r) in cases.iter().zip(&rows) {
        let decoder = if c.2 == Decoder::Neural {
            "neural"
        } else {
            "classic"
        };
        println!(
            "{} | {decoder} | {} | {} | {} | {}",
            c.0, c.3, r.0, r.1, r.2
        );
        let sum = &mut sums[usize::from(c.3)];
        *sum = (sum.0 + r.0, sum.1 + r.1, sum.2 + r.2);
    }
    println!(
        "all without the link: {:?}, with it: {:?}",
        sums[0], sums[1]
    );
    let [without, with] = sums;
    assert!(with.1 >= without.1, "read: {with:?} < {without:?}");
    assert!(
        with.2 <= without.2 + without.0,
        "opened: {with:?}, {without:?}"
    );
}

/// The one signal while the dial goes fast up the band: how many channels are opened for the stations that came within 100 Hz of the tone.
#[test]
fn a_fast_turn_opens_no_more_than_two_channels_for_a_station() {
    println!("Hz/s | link | stations that came to the tone | channels opened");
    let mut cases = Vec::new();
    for speed in [50.0, 100.0, 200.0] {
        cases.extend([(speed, false), (speed, true)]);
    }
    let rows = each(&cases, |&(speed, link)| {
        let band = a_band((speed * 60.0 / 350.0) as usize + 8);
        let dial = move |t: f64| (t - 5.0).max(0.0) * speed;
        let setup = Setup {
            many: false,
            decoder: Decoder::Classic,
            linked: if link { ALWAYS } else { NEVER },
        };
        let r = run(&band, 60.0, &dial, &setup);
        let came = band.iter().filter(|s| s.tone - dial(60.0) < TONE + 100.0);
        (came.count(), r.channels.len())
    });
    let mut worst = 0.0f64;
    for (c, r) in cases.iter().zip(&rows) {
        println!("{} | {} | {} | {}", c.0, c.1, r.0, r.1);
        if c.1 {
            worst = worst.max((r.1 as f64 - 1.0) / r.0 as f64);
        }
    }
    assert!(worst <= 2.0, "{worst:.1} channels for a station");
}

/// A station near the tone is brought to it in two seconds, in the middle of its transmission: the channels closed from then on, and the letters of
/// the transmission that are wrong, against the same without a turn.
#[test]
fn a_station_brought_to_the_tone_goes_on_in_its_channel() {
    println!("Hz away | decoder | turn | link | channels closed | wrong letters | tone at the end");
    let text = "R R TNX FER CALL DR OM UR RST 579 579 5NN NAME IS JAN JAN QTH WARSAW WARSAW RIG IS FT817 PWR 5W ANT DIPOLE WX SUNNY TEMP 21C HW CPY OM K";
    let mut cases = Vec::new();
    for away in [80.0, -80.0, 30.0] {
        for decoder in [Decoder::Classic, Decoder::Neural] {
            for (turn, link) in [(false, true), (true, false), (true, true)] {
                cases.push((away, decoder, turn, link));
            }
        }
    }
    let rows = each(&cases, |&(away, decoder, turn, link)| {
        let band = [station(TONE + away, 22.0, 1.0, 60.0, text)];
        let dial = move |t: f64| {
            if turn {
                away * ((t - 20.0) / 2.0).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let setup = Setup {
            many: false,
            decoder,
            linked: if link { ALWAYS } else { NEVER },
        };
        let r = run(&band, 72.0, &dial, &setup);
        let closed = r.channels.values().filter_map(|c| c.closed_s);
        let closed = closed.filter(|t| *t > 20.0).count();
        let read: String = r.channels.values().map(|c| c.text() + " ").collect();
        let tone = r.frames.last().unwrap().open[0].1;
        (closed, edits(text, &read), tone)
    });
    for (c, r) in cases.iter().zip(&rows) {
        let decoder = if c.1 == Decoder::Neural {
            "neural"
        } else {
            "classic"
        };
        println!(
            "{:+} | {decoder} | {} | {} | {} | {} | {:.0}",
            c.0, c.2, c.3, r.0, r.1, r.2
        );
    }
    for (c, r) in cases.chunks(3).zip(rows.chunks(3)) {
        let ([_, _, linked], [still, _, turned]) = (c, r) else {
            panic!("three of each")
        };
        assert!(linked.2 && linked.3);
        assert_eq!(turned.0, 0, "{:+} Hz: closed", linked.0);
        assert!(
            turned.1 <= still.1 + 3,
            "{:+} Hz: {} wrong letters, {} without a turn",
            linked.0,
            turned.1,
            still.1
        );
        assert!((turned.2 - TONE).abs() <= 5.0, "{:+} Hz: tone", linked.0);
    }
}

/// The same in the middle of an exchange: what the card knew before the turn is on it after the turn, with what came after.
#[test]
fn a_station_brought_to_the_tone_keeps_its_exchange() {
    let cases = [80.0, -80.0, 30.0];
    let rows = each(&cases, |&away| {
        let call = "CQ TEST SP5XYZ SP5XYZ TEST";
        let answer = "DL1ABC 5NN 14 TU SP5XYZ TEST";
        let band = [
            station(TONE + away, 26.0, 1.0, 60.0, call),
            station(TONE + away, 26.0, 14.0, 60.0, answer),
        ];
        let dial = move |t: f64| away * ((t - 19.0) / 1.5).clamp(0.0, 1.0);
        let setup = Setup {
            many: false,
            decoder: Decoder::Neural,
            linked: ALWAYS,
        };
        run(&band, 36.0, &dial, &setup)
    });
    let card = |r: &Run| {
        let (caller, run) = (&r.cards["exchange"]["caller"], &r.cards["exchange"]["run"]);
        [&caller["call"], &run["report"], &run["field"]]
            .map(|x| x.as_str().unwrap_or("").to_owned())
    };
    for (away, r) in cases.iter().zip(&rows) {
        let text: Vec<String> = r.channels.values().map(Channel::text).collect();
        println!("{away:+} Hz: {:?}, text {text:?}", card(r));
    }
    for (away, r) in cases.iter().zip(&rows) {
        assert_eq!(card(r), ["DL1ABC", "5NN", "14"], "{away:+} Hz");
    }
}

/// The dial jumps while no reading comes: how long the label of a channel names another station than the one at its tone, in the half minute after
/// the jump. The same with many signals and with one.
#[test]
fn a_turn_nobody_saw_gives_no_station_the_callsign_of_another() {
    println!("mode | no reading for s | seconds with a callsign of another station, of 7 jumps");
    let gaps = [
        0.0,
        1.0,
        2.0,
        3.0,
        5.0,
        8.0,
        12.0,
        20.0,
        30.0,
        f64::INFINITY,
    ];
    let jumps = [-700.0, -400.0, -300.0, 300.0, 400.0, 600.0, 700.0];
    let mut cases = Vec::new();
    for many in [true, false] {
        for gap in gaps {
            cases.extend(jumps.map(|hz| (many, gap, hz)));
        }
    }
    let rows = each(&cases, |&(many, gap, jump)| {
        let band: Vec<Station> = [900.0, 1300.0, 1900.0, 2600.0]
            .iter()
            .enumerate()
            .map(|(i, f)| {
                // the one signal is the second station
                let tone = f - if many { 0.0 } else { 700.0 };
                runs(CALLS[i], tone, i)
            })
            .collect();
        let dial = move |t: f64| if t < 20.0 { 0.0 } else { jump };
        let linked = move |t: f64| t < 19.9 || t >= 19.9 + gap;
        let setup = Setup {
            many,
            decoder: Decoder::Classic,
            linked: &linked,
        };
        let r = run(&band, 50.0, &dial, &setup);
        let mut wrong = 0.0;
        for f in r.frames.iter().filter(|f| f.t > 20.0) {
            for (_, hz, label) in &f.open {
                let Some(label) = label else { continue };
                let here = band
                    .iter()
                    .position(|s| (s.tone - dial(f.t) - hz).abs() <= 15.0);
                // a callsign that is cut is not one of another station
                let named = CALLS.iter().position(|c| c == &label.as_str());
                if here.is_some() && named.is_some() && here != named {
                    wrong += BLOCK_S;
                }
            }
        }
        wrong
    });
    let sums: Vec<f64> = rows.chunks(jumps.len()).map(|x| x.iter().sum()).collect();
    let modes = ["many", "one"].into_iter().zip(sums.chunks(gaps.len()));
    let modes: Vec<(&str, &[f64])> = modes.collect();
    for (mode, sums) in &modes {
        for (gap, s) in gaps.iter().zip(*sums) {
            println!("{mode} | {gap} | {s:.1}");
        }
    }
    for (mode, sums) in modes {
        let without = sums[gaps.len() - 1];
        for (gap, s) in gaps.iter().zip(sums) {
            assert!(
                *s <= without + 1.0,
                "{mode}, {gap} s: {s:.1} > {without:.1}"
            );
            assert!(*gap > 2.0 || *s <= 15.0, "{mode}, {gap} s: {s:.1}");
        }
    }
}

/// Another band: nothing of the old one is read there, and the first station of the new one has its channel soon.
#[test]
fn on_another_band_nothing_of_the_old_one_is_read() {
    println!("mode | channels at the tones of the old band | letters of them | the new band's first channel after s");
    let at = 25.0;
    let mut rows = Vec::new();
    for many in [true, false] {
        let band = [
            runs("DL5QSL", TONE + 40.0, 0),
            runs("G4QRN", 1100.0, 1),
            runs("OK1ABC", 1700.0, 2),
            // the new one
            runs("K1ABC", 100_000.0 + TONE - 30.0, 3),
            runs("W2XYZ", 100_000.0 + 1400.0, 4),
        ];
        let dial = move |t: f64| if t < at { 0.0 } else { 100_000.0 };
        let setup = Setup {
            many,
            decoder: Decoder::Classic,
            linked: ALWAYS,
        };
        let r = run(&band, 50.0, &dial, &setup);
        // read from the second reading on, which says that the radio is elsewhere
        let told = at + 0.75;
        let new: Vec<(&u64, &Channel)> = r
            .channels
            .iter()
            .filter(|(_, c)| c.opened_s >= at)
            .collect();
        let place = |id: u64| {
            let mut tones = r.frames.iter().flat_map(|f| &f.open);
            tones.find(|c| c.0 == id).map(|c| c.1).unwrap_or(f64::NAN)
        };
        let old = |hz: f64| {
            band[..3].iter().any(|s| (s.tone - hz).abs() <= 25.0)
                && !band[3..]
                    .iter()
                    .any(|s| (s.tone - 100_000.0 - hz).abs() <= 25.0)
        };
        let ghosts: Vec<_> = new
            .iter()
            .filter(|(id, _)| old(place(**id)) && place(**id) != TONE)
            .collect();
        let letters: usize = ghosts
            .iter()
            .map(|(_, c)| c.text().split_whitespace().map(str::len).sum::<usize>())
            .sum();
        let first = r.frames.iter().find(|f| {
            f.t > told
                && f.open
                    .iter()
                    .any(|c| (c.1 - TONE + 30.0).abs() <= 10.0 && c.0 > 0)
        });
        let first = first.map_or(f64::INFINITY, |f| f.t - at);
        let mode = if many { "many" } else { "one" };
        println!("{mode} | {} | {letters} | {first:.1}", ghosts.len());
        let text: Vec<String> = new.iter().map(|(_, c)| c.text()).collect();
        println!("    {text:?}");
        rows.push((mode, ghosts.len(), letters, first, r.has_word("K1ABC")));
    }
    for (mode, ghosts, letters, first, read) in rows {
        assert!(ghosts == 0 && letters == 0, "{mode}");
        assert!(first <= 3.0, "{mode}: {first:.1} s");
        assert!(read, "{mode}");
    }
}

/// The one signal: a look at another station and back. The callsign is at the tone at once, and the other station never has it.
#[test]
fn after_a_look_at_another_station_the_callsign_is_there_again() {
    let band = [runs("DL5QSL", TONE, 0), runs("G4QRN", 1100.0, 1)];
    let dial = |t: f64| 500.0 * (((t - 20.0) / 1.5).clamp(0.0, 1.0) - (t - 40.0).clamp(0.0, 1.0));
    let setup = Setup {
        many: false,
        decoder: Decoder::Classic,
        linked: ALWAYS,
    };
    let r = run(&band, 55.0, &dial, &setup);
    let label = |t: f64| {
        let f = r.frames.iter().find(|f| f.t >= t).unwrap();
        f.open[0].2.clone().unwrap_or_default()
    };
    let shown: Vec<String> = [19.5, 22.5, 39.5, 42.0, 54.0].map(label).to_vec();
    println!("{shown:?}");
    assert_eq!(shown[0], "DL5QSL");
    assert_eq!(shown[1], "", "nobody was heard there yet");
    assert_eq!(shown[2], "G4QRN");
    assert_eq!(shown[3], "DL5QSL", "back, before its next callsign");
    assert_eq!(shown[4], "DL5QSL");
}
