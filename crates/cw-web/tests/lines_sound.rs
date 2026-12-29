//! The words of the vertical waterfall on sound (FUNC6.4). The scenes of the accepted mock-up (`docs/design/func6-makieta/band.py`), made by the
//! simulator, go the way of the program: the decoder, the heard signals, the lines of words (`cw_web::letters` over `cw_lang::wf_letters`), the rows
//! of the picture, and in every frame the lines that stand on it. The thresholds are the ones recorded before the code in `docs/QUESTIONS.md`
//! (2026-12-23, FUNC6.4); the test fails beyond any of them. The last results: `docs/results/func6-widok-pionowy.md`.
//!
//! The picture is that of the page in a window of 1280 by 800: 1280 points wide, 256 rows, 16 rows a second. The labels of the stations are not
//! drawn: a word comes in at the top, and they stand at the bottom. Of the words that the decoder finished:
//!
//! - **shown**: the ones that stood on the picture in some frame, callsigns and other words apart;
//! - **gave way**: the ones of these that went out before they had left the picture, for a callsign of their station that had no other place;
//! - **late**: from the end of the last letter that was keyed to the first of these frames;
//! - **at the signal**: how far the first word of a line stands from the middle of what was keyed.
//!
//! In every frame a line whose place is on the picture must be drawn, and drawn where it was; no two may stand over each other by more than a row of
//! the picture. That is checked on a second picture of each scene too, on which the operator chooses another station every five seconds.
//!
//! With its numbers: `cargo test --release -p cw-web --test lines_sound -- --nocapture`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_engine::waterfall::{TrackFinder, ROWS};
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_lang::wf_letters::{
    line_places, ColumnTimes, LetterKind, LineLetter, LineWord, PictureLine, Stamp,
};
use cw_sim::keying::Fist;
use cw_sim::textgen::nominal_duration_s;
use cw_web::letters::Letters;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod sound;
use sound::{render, root, Over, Sent};

const RATE: u32 = 8000;
/// Samples pushed at once: 40 ms, about a block of the page. A frame is drawn after each.
const BLOCK: usize = 320;
/// Seconds of one spectrum row, and rows of the picture a second.
const ROW_S: f64 = 0.032;
const SPEED: u64 = 16;
const WIDTH: f64 = 1280.0;
const LETTER: f64 = 7.2;
/// Columns the test keeps: more than any scene has.
const COLUMNS: usize = 20_000;
/// The part of a trace on each side of its tone that no word may touch, Hz.
const TRACE_HZ: f64 = 10.0;

// ---------- the scenes ----------

/// A station: tone, WPM, dB in 2500 Hz, the start of its first over, the pause between the overs, the overs in turn.
type Plan = (f64, f64, f64, f64, f64, &'static [&'static str]);

const CONTEST: &[Plan] = &[
    (
        460.0,
        28.0,
        17.0,
        0.3,
        2.6,
        &[
            "CQ TEST SP5QTH SP5QTH TEST",
            "DL5QSL 5NN 14",
            "TU SP5QTH TEST",
            "OK1QRV 5NN 14",
            "TU SP5QTH TEST",
        ],
    ),
    (
        640.0,
        32.0,
        12.0,
        1.2,
        2.2,
        &[
            "CQ TEST OH2QTH OH2QTH",
            "I2QSB 5NN 15",
            "TU OH2QTH",
            "CQ TEST OH2QTH OH2QTH",
        ],
    ),
    (
        820.0,
        24.0,
        4.0,
        0.8,
        3.0,
        &["TEST F6QTH F6QTH TEST", "G4QRN 5NN 14", "TU F6QTH TEST"],
    ),
    (
        1000.0,
        34.0,
        19.0,
        2.0,
        2.4,
        &[
            "CQ WW K1QRZ K1QRZ",
            "SP9QSO 5NN 5",
            "TU K1QRZ",
            "CQ WW K1QRZ K1QRZ",
            "ON6QSD 5NN 5",
            "TU K1QRZ",
        ],
    ),
    (
        1130.0,
        26.0,
        9.0,
        0.5,
        2.8,
        &["TEST LZ3QRP LZ3QRP", "YO5QTR 5NN 20", "TU LZ3QRP TEST"],
    ),
];
const DX: &[Plan] = &[
    (
        600.0,
        30.0,
        17.0,
        1.0,
        5.5,
        &[
            "CQ CQ DX ZL7DX ZL7DX UP",
            "SP9QSO 5NN",
            "TU ZL7DX UP",
            "DL5QSL 5NN",
            "TU ZL7DX UP",
        ],
    ),
    (
        1390.0,
        28.0,
        7.0,
        11.5,
        5.0,
        &["SP9QSO SP9QSO", "R 5NN TU", "SP9QSO"],
    ),
    (1450.0, 32.0, 10.0, 11.8, 5.5, &["DL5QSL", "DL5QSL DL5QSL"]),
    (1500.0, 25.0, 5.0, 12.4, 4.8, &["OK1QRV OK1QRV"]),
    (1580.0, 30.0, 12.0, 11.2, 6.1, &["F6QTH", "F6QTH F6QTH"]),
    (1640.0, 34.0, 7.0, 12.0, 4.4, &["I2QSB I2QSB"]),
    (1720.0, 27.0, 11.0, 11.6, 5.2, &["G4QRN", "G4QRN G4QRN"]),
    (1800.0, 31.0, 9.0, 12.9, 4.9, &["OH2QTH OH2QTH", "OH2QTH"]),
];
const RAGCHEW: &[Plan] = &[(
    620.0,
    18.0,
    13.0,
    0.5,
    3.0,
    &[
        "GM ADAM TNX FER CALL UR RST 579 579 NAME EWA EWA QTH KRAKOW",
        "RIG IC7300 ANT DIPOLE WX SUNNY 12C HW CPY",
    ],
)];

/// The spans of the picture: its name, the tones at its edges.
const NARROW: (&str, f64, f64) = ("300-1200 Hz", 300.0, 1200.0);
const MEDIUM: (&str, f64, f64) = ("200-2000 Hz", 200.0, 2000.0);
const WHOLE: (&str, f64, f64) = ("199-3996 Hz", 199.0, 3996.0);

struct Scene {
    name: &'static str,
    stations: &'static [Plan],
    seconds: f64,
    /// The height of the picture, points, and its spans.
    height: f64,
    spans: [(&'static str, f64, f64); 2],
    /// The station whose words count apart (the DX), Hz.
    dx_hz: Option<f64>,
}

const SCENES: [Scene; 3] = [
    Scene {
        name: "contest",
        stations: CONTEST,
        seconds: 74.0,
        height: 106.0,
        spans: [NARROW, WHOLE],
        dx_hz: None,
    },
    Scene {
        name: "DX",
        stations: DX,
        seconds: 48.0,
        height: 146.0,
        spans: [MEDIUM, WHOLE],
        dx_hz: Some(600.0),
    },
    Scene {
        name: "ragchew",
        stations: RAGCHEW,
        seconds: 48.0,
        height: 66.0,
        spans: [NARROW, WHOLE],
        dx_hz: None,
    },
];

impl Scene {
    fn overs(&self) -> Vec<Over> {
        let mut out = Vec::new();
        for &(hz, wpm, snr_db, first_s, pause_s, texts) in self.stations {
            let mut at_s = first_s;
            for text in texts.iter().cycle() {
                if at_s >= self.seconds - 2.0 {
                    break;
                }
                out.push(Over {
                    hz,
                    wpm,
                    snr_db,
                    at_s,
                    text: text.to_string(),
                });
                at_s += nominal_duration_s(text, wpm) + pause_s;
            }
        }
        out
    }
}

// ---------- the way of the program ----------

#[derive(Clone, Debug, Deserialize)]
struct Line {
    channel: u32,
    x: f64,
    at_s: f64,
    ahead: f64,
    words: Vec<Word>,
}

#[derive(Clone, Debug, Deserialize)]
struct Word {
    kind: String,
    hz: f64,
    letters: Vec<Letter>,
}

#[derive(Clone, Debug, Deserialize)]
struct Letter {
    text: String,
}

impl Word {
    fn text(&self) -> String {
        self.letters.iter().map(|l| l.text.as_str()).collect()
    }
}

/// The time that this thread has worked. The threshold of a layout is about the work in it, and on a busy computer the clock of the wall also counts the
/// time in which other programs had the processor. Linux counts it in steps of its timer (a few ms), so only a mean over many calls means something;
/// where there is no such count, it is the clock of the wall.
fn time_of_this_thread() -> Duration {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    let on_the_processor = std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse().ok());
    on_the_processor.map_or_else(|| START.elapsed(), Duration::from_nanos)
}

/// The lines of the list as the painter of the program takes them.
fn picture_lines(list: &[Line]) -> Vec<PictureLine> {
    let word = |w: &Word| LineWord {
        kind: LetterKind::Plain,
        hz: w.hz,
        letters: w
            .letters
            .iter()
            .map(|l| LineLetter {
                text: ["E", "", "", "<SK>"][l.text.chars().count() - 1], // only its width counts
                uncertain: false,
            })
            .collect(),
    };
    list.iter()
        .map(|l| PictureLine {
            channel: l.channel,
            x: l.x,
            at_s: l.at_s,
            ahead: l.ahead,
            words: l.words.iter().map(word).collect(),
        })
        .collect()
}

/// A word that the decoder finished.
#[derive(Debug)]
struct Told {
    channel: u32,
    /// The middle of its signal as the decoder has it.
    at_s: f64,
    hz: f64,
    call: bool,
    text: String,
    /// When its end was known.
    known_s: f64,
}

/// A word on the picture in one frame.
struct Drawn {
    /// It is the first one of its line.
    first: bool,
    /// The left edge of the line and the row that it stands at, counted from the start of the scene.
    x: f64,
    row: f64,
    /// The row at which it stood first after its signal had come so far down as the line stands: from then on it goes with the picture.
    from: Option<f64>,
}

/// What one picture showed.
struct Shown {
    /// The words that stood on it: the first frame, and where.
    first_s: BTreeMap<usize, f64>,
    at: BTreeMap<usize, Drawn>,
    /// The words that went out before they had left the picture.
    gave_way: BTreeSet<usize>,
    /// The farthest that a word moved, points; without the lines beside the right edge that got another word.
    moved: f64,
    /// Lines that lay over each other, or over the trace of another station; lines that were not drawn; callsigns that went out.
    faults: BTreeSet<String>,
    layout: Duration,
    layouts: u32,
}

struct Run {
    told: Vec<Told>,
    /// The pictures of the spans, and these again with another station chosen every five seconds.
    shown: Vec<Shown>,
    picture: ColumnTimes,
}

/// What the page asks for; `chosen` is the station that the operator chose.
fn ask(
    (letter_w, width, row_h): (f64, f64, f64),
    (lo, hi): (f64, f64),
    chosen: Option<u32>,
) -> String {
    let front: Vec<u32> = chosen.into_iter().collect();
    format!(
        r#"{{"columns_per_s":{SPEED},"picture":null,"lines":{{"letter_w":{letter_w},"width":{width},"lo_hz":{lo},"hi_hz":{hi},"row_h":{row_h},
        "uncertain_below":0.6,"unreadable_below":0.3,"revised":true,"front":{front:?}}}}}"#
    )
}

/// A picture of a scene.
struct Picture {
    letters: Letters,
    list: Vec<Line>,
    shown: Shown,
    /// The tones at its edges.
    span: (f64, f64),
    /// The operator chooses another station every five seconds.
    restless: bool,
}

impl Picture {
    fn new(span: (f64, f64), restless: bool, row_h: f64) -> Self {
        let mut letters = Letters::new(Some(Stamp::AfterEnd));
        letters
            .set(&ask((LETTER, WIDTH, row_h), span, None))
            .unwrap();
        Picture {
            letters,
            list: Vec::new(),
            shown: Shown {
                first_s: BTreeMap::new(),
                at: BTreeMap::new(),
                gave_way: BTreeSet::new(),
                moved: 0.0,
                faults: BTreeSet::new(),
                layout: Duration::ZERO,
                layouts: 0,
            },
            span,
            restless,
        }
    }
}

fn listen(scene: &Scene, overs: &[Over], audio: &[f32]) -> Run {
    let mut engine = Engine::new(EngineConfig {
        sample_rate: RATE,
        mode: Mode::Multi { max_channels: 8 },
        decoder: DecoderKind::Neural {
            model_dir: root().join("models/cw-v1-s-v7"),
        },
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context: None,
        rtty: None,
    })
    .expect("engine");
    let row_h = scene.height / ROWS as f64;
    // a picture so large that every word has its own line on it gives the list of all words
    let mut all = Letters::new(Some(Stamp::AfterEnd));
    all.set(&ask((1e-3, 1e6, 1e4), (0.0, 4000.0), None))
        .unwrap();
    let mut pictures: Vec<Picture> = [false, true]
        .into_iter()
        .flat_map(|restless| {
            let spans = scene.spans.iter();
            spans.map(move |&(_, lo, hi)| Picture::new((lo, hi), restless, row_h))
        })
        .collect();
    let mut run = Run {
        told: Vec::new(),
        shown: Vec::new(),
        picture: ColumnTimes::new(COLUMNS),
    };
    let mut finder = TrackFinder::new();
    let mut tones: BTreeMap<u32, f64> = BTreeMap::new();
    let (mut tick, mut rows, mut columns) = (0.5, 0u64, 0usize);
    let mut pending: Option<(u64, f64)> = None;
    let mut events = Vec::new();
    for block in audio.chunks(BLOCK) {
        events.clear();
        engine.push_audio(block, &mut events);
        for e in &events {
            if let EngineEvent::Spectrum { time_s, power, .. } = e {
                finder.push_row(power);
                let group = rows * SPEED * 256 / 8000;
                rows += 1;
                if pending.is_none_or(|(g, _)| g != group) {
                    if let Some((_, start_s)) = pending {
                        run.picture.push(start_s);
                        columns += 1;
                    }
                    pending = Some((group, time_s - ROW_S / 2.0));
                }
            }
            if let EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } = e
            {
                tones.insert(*channel, *freq_hz);
            }
        }
        let now = engine.stream_time_s();
        let channels = engine.channels_shown();
        for c in &channels {
            tones.insert(c.channel, c.freq_hz);
        }
        let status = tick <= now;
        while tick <= now {
            tick += 0.5;
        }
        let heard = finder.tracks_hz();
        let feed = |letters: &mut Letters, heard: &[f64]| {
            letters.heard(now, heard);
            for e in &events {
                let tone = match e {
                    EngineEvent::Char { channel, .. } => tones.get(channel).copied(),
                    _ => None,
                };
                letters.event(e, tone.unwrap_or(0.0));
            }
            if status {
                letters.status(now, &channels);
            }
            letters.observe(now, &[]);
        };
        feed(&mut all, &[]);
        if let Some(json) = all.take() {
            let mut list: Vec<Line> = serde_json::from_str(&json).unwrap();
            list.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
            for l in list {
                let known = |t: &Told| t.channel == l.channel && (t.at_s - l.at_s).abs() < 1e-6;
                if run.told.iter().any(known) {
                    continue;
                }
                assert_eq!(l.words.len(), 1, "a line of its own");
                run.told.push(Told {
                    channel: l.channel,
                    at_s: l.at_s,
                    hz: l.words[0].hz,
                    call: l.words[0].kind == "call",
                    text: l.words[0].text(),
                    known_s: now,
                });
            }
        }
        for p in &mut pictures {
            if p.restless && status {
                let chosen = Some((now / 5.0) as u32 % 8);
                p.letters
                    .set(&ask((LETTER, WIDTH, row_h), p.span, chosen))
                    .unwrap();
            }
            feed(&mut p.letters, &heard);
            let from = time_of_this_thread();
            let json = p.letters.take();
            if let Some(json) = json {
                p.shown.layout += time_of_this_thread().saturating_sub(from);
                p.shown.layouts += 1;
                p.list = serde_json::from_str(&json).unwrap();
            }
            let depth = |t: f64| {
                let x = run.picture.x_of(t.max(0.0), 1.0 / SPEED as f64)?;
                Some((COLUMNS as f64 - x) * row_h)
            };
            let size = (LETTER, row_h, scene.height);
            let places = line_places(&picture_lines(&p.list), size, &[], depth);
            let own = |l: &Line| depth(l.at_s).unwrap() - l.ahead * row_h;
            frame(
                scene,
                overs,
                p,
                &run.told,
                &places,
                now,
                columns as f64,
                own,
            );
        }
    }
    run.shown = pictures.into_iter().map(|p| p.shown).collect();
    run
}

/// Looks at one frame: which words stand where, does anything lie over anything else, and is every line there? `own` is the depth of the place of a
/// line, and `columns` is the number of rows that the scene has so far.
#[allow(clippy::too_many_arguments)]
fn frame(
    scene: &Scene,
    overs: &[Over],
    p: &mut Picture,
    told: &[Told],
    places: &[(usize, f64)],
    now: f64,
    columns: f64,
    own: impl Fn(&Line) -> f64,
) {
    let (shown, (lo, hi), row_h) = (&mut p.shown, p.span, scene.height / ROWS as f64);
    let x_of = |hz: f64| (hz - lo) / (hi - lo) * WIDTH;
    // the last row aside: the list and the picture round differently there
    let on = |y: f64| y - 7.0 < scene.height - row_h;
    let mut boxes: Vec<(f64, f64, f64, &Line)> = Vec::new();
    let mut here = BTreeSet::new();
    for (i, line) in p.list.iter().enumerate() {
        let Some(&(_, y)) = places.iter().find(|q| q.0 == i) else {
            // a line whose signal has not come so far yet may wait at the top edge for the one before it
            if own(line) >= 7.0 && on(own(line)) {
                let text = line.words[0].text();
                shown.faults.insert(format!("{text} is not drawn"));
            }
            continue;
        };
        let letters: usize = line.words.iter().map(|w| w.text().chars().count()).sum();
        let right = line.x + (letters + line.words.len() - 1) as f64 * LETTER;
        for b in &boxes {
            if line.x < b.1 && b.0 < right && (b.2 - y).abs() < 14.0 - row_h {
                let text = line.words[0].text();
                shown
                    .faults
                    .insert(format!("{text} over {}", b.3.words[0].text()));
            }
        }
        boxes.push((line.x, right, y, line));
        // the words of the line: the first one by its time, each of the others after the one before it
        let mut next = told
            .iter()
            .position(|t| t.channel == line.channel && (t.at_s - line.at_s).abs() < 1e-6)
            .expect("a word that was told");
        for (k, w) in line.words.iter().enumerate() {
            if k > 0 {
                next = (next + 1..told.len())
                    .find(|&j| told[j].channel == line.channel && told[j].text == w.text())
                    .expect("the next word");
            }
            let t = &told[next];
            assert_eq!(t.text, w.text());
            here.insert(next);
            let row = columns - y / row_h;
            let old = shown.at.get(&next);
            let from = old.and_then(|o| o.from);
            let drawn = Drawn {
                first: k == 0,
                x: line.x,
                row,
                from: from.or((own(line) >= 7.0).then_some(row)),
            };
            if let Some(old) = old {
                let turned = (drawn.x - old.x).abs() > 1e-6 && x_of(t.hz) > right;
                let dx = if turned { 0.0 } else { (drawn.x - old.x).abs() };
                let dy = (row - from.unwrap_or(old.row)).abs() * row_h;
                shown.moved = shown.moved.max(dx).max(dy);
            } else {
                shown.first_s.insert(next, now);
                // the traces that were on the picture when the word ended
                for o in overs.iter().filter(|o| (o.hz - t.hz).abs() > 20.0) {
                    let end = o.at_s + nominal_duration_s(&o.text, o.wpm);
                    let heard = o.at_s + 1.5 <= t.known_s && t.known_s <= end + 1.0;
                    let trace = (x_of(o.hz - TRACE_HZ), x_of(o.hz + TRACE_HZ));
                    if heard && line.x < trace.1 && trace.0 < right {
                        let fault = format!("{} {} over {} Hz", scene.name, t.text, o.hz);
                        shown.faults.insert(fault);
                    }
                }
            }
            shown.at.insert(next, drawn);
        }
    }
    for (&i, drawn) in &shown.at {
        if !here.contains(&i)
            && on((columns - drawn.row) * row_h)
            && shown.gave_way.insert(i)
            && told[i].call
        {
            shown.faults.insert(format!("{} went out", told[i].text));
        }
    }
}

// ---------- the measures ----------

#[derive(Clone, Debug, Default)]
struct Tally {
    /// Callsigns, other words, the words of the DX: `(finished, shown)`.
    calls: (usize, usize),
    others: (usize, usize),
    dx: (usize, usize),
    /// The words that went out for a callsign, with and without the choice of other stations.
    gave_way: (usize, usize),
    /// Seconds from the end of the last letter to the first frame with the word.
    late: Vec<f64>,
    /// Points between the first word of a line and the middle of its signal.
    off: Vec<f64>,
    moved: f64,
    faults: BTreeSet<String>,
    layout_ms: Vec<f64>,
}

impl Tally {
    fn add(&mut self, o: Tally) {
        for (a, b) in [
            (&mut self.calls, o.calls),
            (&mut self.others, o.others),
            (&mut self.dx, o.dx),
            (&mut self.gave_way, o.gave_way),
        ] {
            *a = (a.0 + b.0, a.1 + b.1);
        }
        self.late.extend(o.late);
        self.off.extend(o.off);
        self.moved = self.moved.max(o.moved);
        self.faults.extend(o.faults);
        self.layout_ms.extend(o.layout_ms);
    }
}

fn pct((all, shown): (usize, usize)) -> f64 {
    100.0 * shown as f64 / all.max(1) as f64
}

fn quantile(v: &[f64], q: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 * q).ceil() as usize).saturating_sub(1))
        .copied()
        .unwrap_or(f64::NAN)
}

/// The stretches of the words that were keyed: tone, start, end.
fn sent_words(overs: &[Over], sent: &[Sent]) -> Vec<(f64, f64, f64)> {
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    let mut letters = sent.iter();
    for o in overs {
        for word in o.text.split(' ') {
            let mine: Vec<&Sent> = letters.by_ref().take(word.chars().count()).collect();
            let text: String = mine.iter().map(|s| s.text).collect();
            assert_eq!((text.as_str(), mine[0].hz), (word, o.hz));
            out.push((o.hz, mine[0].start, mine[mine.len() - 1].end));
        }
    }
    out
}

fn measure(scene: &Scene, words: &[(f64, f64, f64)], run: &Run, k: usize) -> Tally {
    let (shown, (_, lo, hi)) = (&run.shown[k], scene.spans[k]);
    let restless = &run.shown[scene.spans.len() + k];
    let row_h = scene.height / ROWS as f64;
    let mut t = Tally {
        gave_way: (restless.gave_way.len(), shown.gave_way.len()),
        moved: shown.moved.max(restless.moved),
        faults: shown.faults.union(&restless.faults).cloned().collect(),
        layout_ms: vec![1e3 * shown.layout.as_secs_f64() / f64::from(shown.layouts.max(1))],
        ..Tally::default()
    };
    for (i, w) in run.told.iter().enumerate() {
        if !(lo..=hi).contains(&w.hz) {
            continue;
        }
        let first_s = shown.first_s.get(&i);
        let one = usize::from(first_s.is_some());
        let of_kind = if w.call { &mut t.calls } else { &mut t.others };
        *of_kind = (of_kind.0 + 1, of_kind.1 + one);
        if scene.dx_hz.is_some_and(|hz| (hz - w.hz).abs() < 20.0) {
            t.dx = (t.dx.0 + 1, t.dx.1 + one);
        }
        // what was keyed there
        let far = |s: &&(f64, f64, f64)| ((s.1 + s.2) / 2.0 - w.at_s).abs();
        let near = words
            .iter()
            .filter(|s| (s.0 - w.hz).abs() < 20.0)
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .filter(|s| far(s) < 1.0);
        let (Some(first_s), Some(s)) = (first_s, near) else {
            continue;
        };
        t.late.push(first_s - s.2);
        let drawn = &shown.at[&i];
        if drawn.first {
            let row = |t: f64| run.picture.x_of(t, 1.0 / SPEED as f64).unwrap();
            let total = COLUMNS as f64 - run.picture_columns();
            let own = row((s.1 + s.2) / 2.0) - total;
            t.off.push(((drawn.row - own) * row_h).abs());
        }
    }
    t
}

impl Run {
    /// How many columns the picture has.
    fn picture_columns(&self) -> f64 {
        let first = self.picture.first_s().expect("a column");
        COLUMNS as f64 - self.picture.x_of(first, 1.0 / SPEED as f64).unwrap()
    }
}

#[test]
fn the_words_of_the_vertical_waterfall_stand_by_the_recorded_thresholds() {
    let jobs: Vec<(usize, u64)> = (0..SCENES.len())
        .flat_map(|k| (0..3).map(move |n| (k, 400 + 10 * k as u64 + n)))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, usize, Tally)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&(k, seed)) = jobs.get(at) else {
                    return;
                };
                let scene = &SCENES[k];
                let overs = scene.overs();
                let (audio, sent) = render(seed, scene.seconds, &overs, &Fist::machine(0.0));
                let run = listen(scene, &overs, &audio);
                let words = sent_words(&overs, &sent);
                for span in 0..scene.spans.len() {
                    let t = measure(scene, &words, &run, span);
                    results.lock().unwrap().push((k, span, t));
                }
            });
        }
    });
    let mut sums: BTreeMap<(usize, usize), Tally> = BTreeMap::new();
    for (k, span, t) in results.into_inner().unwrap() {
        sums.entry((k, span)).or_default().add(t);
    }
    println!("scene | span | calls % of | others % of | DX % of | late: median, 95 %, longest, s | off the signal: within 7 pt %, farthest, pt | moved, pt | gave way, with other stations chosen | a layout, ms");
    let (mut near, mut lines) = (0, 0);
    let mut faults = Vec::new();
    let mut check = |ok: bool, what: String| {
        if !ok {
            faults.push(what);
        }
    };
    for (&(k, span), t) in &sums {
        let (scene, name) = (&SCENES[k], SCENES[k].spans[span].0);
        let within = t.off.iter().filter(|d| **d <= 7.0).count();
        let layout_ms = quantile(&t.layout_ms, 1.0);
        println!(
            "{} | {name} | {:.1} of {} | {:.1} of {} | {:.1} of {} | {:.2}, {:.2}, {:.2} | {:.0} of {}, {:.1} | {:.2} | {}, {} | {layout_ms:.2}",
            scene.name,
            pct(t.calls),
            t.calls.0,
            pct(t.others),
            t.others.0,
            pct(t.dx),
            t.dx.0,
            quantile(&t.late, 0.5),
            quantile(&t.late, 0.95),
            quantile(&t.late, 1.0),
            100.0 * within as f64 / t.off.len().max(1) as f64,
            t.off.len(),
            quantile(&t.off, 1.0),
            t.moved,
            t.gave_way.1,
            t.gave_way.0,
        );
        let at = format!("{} {name}", scene.name);
        // the thresholds of docs/QUESTIONS.md
        let (calls, others) = match (k, span) {
            (0, 0) => (98.0, 95.0),
            (0, _) => (70.0, 60.0),
            _ => (0.0, 0.0),
        };
        check(
            pct(t.calls) >= calls,
            format!("{at}: calls {:.1}", pct(t.calls)),
        );
        check(
            pct(t.others) >= others,
            format!("{at}: others {:.1}", pct(t.others)),
        );
        if k == 1 {
            check(pct(t.dx) >= 95.0, format!("{at}: DX {:.1}", pct(t.dx)));
        }
        if k == 2 {
            let both = (t.calls.0 + t.others.0, t.calls.1 + t.others.1);
            check(pct(both) >= 95.0, format!("{at}: words {:.1}", pct(both)));
        }
        for (q, limit) in [(0.5, 1.2), (0.95, 2.2), (1.0, 3.5)] {
            let late = quantile(&t.late, q);
            check(late <= limit, format!("{at}: {late:.2} s late at {q}"));
        }
        if k < 2 {
            near += within;
            lines += t.off.len();
        }
        let far = quantile(&t.off, 1.0);
        check(
            far <= 28.0,
            format!("{at}: {far:.1} points from the signal"),
        );
        check(t.moved <= 1.0, format!("{at}: moved {:.2}", t.moved));
        check(t.faults.is_empty(), format!("{at}: {:?}", t.faults));
        if k == 0 {
            check(layout_ms <= 1.0, format!("{at}: {layout_ms:.2} ms"));
        }
    }
    let share = 100.0 * f64::from(near as u32) / f64::from(lines as u32);
    println!("within 7 points of the signal, contest and DX: {share:.1} % of {lines}");
    check(share >= 90.0, format!("{share:.1} % at the signal"));
    assert!(faults.is_empty(), "{faults:#?}");
}
