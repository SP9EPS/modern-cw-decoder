//! The letters of the waterfall on sound (FUNC6.2). Scenes of the simulator go the way of the program: the decoder, the layout of the letters with
//! the speed it measures itself (`cw_web::letters` over `cw_lang::wf_letters`) and the columns of the picture. The thresholds are the ones
//! recorded before the code in `docs/QUESTIONS.md` (2026-12-23, FUNC6.2 and the changes of FUNC6.3 after the UX review); the test fails below
//! any of them. The last results: `docs/results/func6-uklad-liter.md`.
//!
//! The picture is 757 by 111 points, 300 to 1200 Hz, a letter is 7.2 points wide, 8 columns a second. Of the letters that the decoder gave:
//!
//! - **shown**: the ones that stand on the picture `LOOK_S` later;
//! - **over its own signal**: of the shown ones that were read correctly, those whose middle lies between the start and the end of their own marks
//!   or in the nearer half of the gap beside them (1.5 dots): the definition of FUNC6.1 (`tools/reference/letter_place.py`); apart for the last
//!   letters of the words, which the decoder stamps later than the others.
//!
//! Run (release; about 20 s on 4 cores):
//! `cargo test --release -p cw-web --test letters_sound -- --ignored --nocapture`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_core::token::{encode, token_str, SPACE};
use cw_engine::{
    rolling_context, ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig, EngineEvent,
    Mode, DEFAULT_BEAM, DEFAULT_N_BEST,
};
use cw_lang::wf_letters::{middle_s, ColumnTimes, Stamp};
use cw_sim::dist::sample_fist;
use cw_sim::keying::{key_text, Fist, FistKind};
use cw_sim::textgen::{gen_text_for_duration, nominal_duration_s};
use cw_web::letters::Letters;
use cw_web::{parse_config, Assets, Session};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod sound;
use sound::{root, Over, Sent};

const RATE: u32 = 8000;
/// Samples pushed at once: 40 ms, about a block of the page.
const BLOCK: usize = 320;
/// Seconds of one spectrum row.
const ROW_S: f64 = 0.032;
/// The width of a letter, columns of the picture.
const LETTER: f64 = 7.2 * 256.0 / 757.0;
/// A letter is looked for this long after it was read: its word is finished and still on the picture of 32 s.
const LOOK_S: f64 = 25.0;
/// A letter of the picture and one of the text farther apart than this many widths are not the same.
const FAR: f64 = 4.0;
/// Columns the test keeps: more than any scene has, so that no letter leaves the picture.
const COLUMNS: usize = 20_000;

/// What the page asks for, at `speed` columns a second.
fn ask(speed: u32) -> String {
    format!(
        r#"{{"columns_per_s":{speed},"picture":{{"letter_cols":{LETTER},"height":111,"lo_hz":300,"hi_hz":1200,"letter_h":13.2,"row_h":10.5,
        "uncertain_below":0.6,"unreadable_below":0.3,"revised":true,"front":[]}}}}"#
    )
}

// ---------- the scenes ----------

struct Scene {
    name: &'static str,
    seed: u64,
    seconds: f64,
    overs: Vec<Over>,
    calls: BTreeSet<String>,
    mode: Mode,
    /// The picture runs at 4 columns a second until then.
    slow_until: f64,
    /// How the stations key.
    fist: Fist,
    classic: bool,
    /// Decoding with context: `true` revises while the transmission goes on.
    context: Option<bool>,
}

impl Scene {
    /// A scene without a station: the noise alone.
    fn quiet(name: &'static str, seed: u64, seconds: f64) -> Scene {
        Scene {
            name,
            seed,
            seconds,
            overs: Vec::new(),
            calls: BTreeSet::new(),
            mode: Mode::Fixed { freq_hz: 600.0 },
            slow_until: 0.0,
            fist: Fist::machine(0.0),
            classic: false,
            context: None,
        }
    }

    /// Adds a station: overs of contest, DX and ragchew traffic with pauses between them.
    fn station(mut self, hz: f64, wpm: f64, snr_db: f64) -> Scene {
        const KINDS: [f64; 8] = [1.0, 1.0, 1.0, 1.0, 0.5, 2.0, 0.0, 0.5];
        let mut rng = Rng::from_seed(self.seed).fork(hz as u64);
        let mut at_s = rng.range(0.5, 1.5);
        loop {
            let m = gen_text_for_duration(&KINDS, wpm, 5.0, 15.0, &mut rng);
            let length = nominal_duration_s(&m.text, wpm);
            if at_s + length > self.seconds - 2.0 {
                return self;
            }
            self.calls.extend(m.callsigns);
            self.overs.push(Over {
                hz,
                wpm,
                snr_db,
                at_s,
                text: m.text,
            });
            at_s += length + rng.range(1.5, 3.0);
        }
    }

    /// How the decoder stamps its letters.
    fn stamp(&self) -> Stamp {
        if self.classic {
            Stamp::Start
        } else {
            Stamp::AfterEnd
        }
    }

    /// The sound, and the letters in it.
    fn render(&self) -> (Vec<f32>, Vec<Sent>) {
        sound::render(self.seed, self.seconds, &self.overs, &self.fist)
    }
}

// ---------- the way of the program ----------

/// A letter that the decoder gave.
struct Read {
    channel: u32,
    text: &'static str,
    time_s: f64,
    /// The decoder ended a word after it.
    spaced: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Word {
    channel: u32,
    at_s: f64,
    letters: Vec<Letter>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Letter {
    ahead: f64,
    text: String,
}

struct Revised {
    t_start: f64,
    t_end: f64,
    ctx: String,
    /// Characters of the text, spaces included, that had been read by then.
    chars: usize,
    /// The list before it and the list after it.
    lists: (usize, usize),
}

struct Run {
    read: Vec<Read>,
    /// The characters of the text with their times, spaces included.
    chars: Vec<(f64, &'static str)>,
    /// The tone of each channel when it opened.
    tones: BTreeMap<u32, f64>,
    /// Every list the page would get, with the stream time.
    lists: Vec<(f64, String)>,
    /// The number of letters read when each list was made.
    known: Vec<usize>,
    revised: Vec<Revised>,
    picture: ColumnTimes,
    columns: usize,
    /// The level of the 600 Hz tone in each row, with its time.
    levels: Vec<(f64, f64)>,
    layout: Duration,
    layouts: u32,
}

impl Run {
    /// The place of a moment, in columns from the start of the scene.
    fn x_of(&self, t: f64) -> f64 {
        let x = self.picture.x_of(t.max(0.0), 0.125).expect("a column");
        x - (COLUMNS - self.columns) as f64
    }
}

/// The context of the program: after each transmission, or (its general profile) while the transmission goes on.
fn context(rolling: bool) -> ContextConfig {
    let base = ContextConfig {
        lm_path: root().join("models/lm-v1.json"),
        scp_path: Some(root().join("databases/MASTER.SCP")),
        active_path: None,
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::General,
        cty_path: None,
        length_bonus: 0.0,
        beam: DEFAULT_BEAM,
        n_best: DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: None,
    };
    if !rolling {
        return base;
    }
    let list = |name: &str| Some(root().join("databases").join(name));
    let lm = root().join("models/lm-ragchew-open-v2.json");
    rolling_context(base, lm, list("scowl-60.txt"), list("cw-abbrev.txt"))
}

fn listen(scene: &Scene, audio: &[f32]) -> Run {
    let mut engine = Engine::new(EngineConfig {
        sample_rate: RATE,
        mode: scene.mode.clone(),
        decoder: if scene.classic {
            DecoderKind::Classic
        } else {
            DecoderKind::Neural {
                model_dir: root().join("models/cw-v1-s-v7"),
            }
        },
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context: scene.context.map(context),
        rtty: None,
    })
    .expect("engine");
    let mut letters = Letters::new(Some(scene.stamp()));
    let mut run = Run {
        read: Vec::new(),
        chars: Vec::new(),
        tones: BTreeMap::new(),
        lists: vec![(0.0, "[]".to_string())],
        known: vec![0],
        revised: Vec::new(),
        picture: ColumnTimes::new(COLUMNS),
        columns: 0,
        levels: Vec::new(),
        layout: Duration::ZERO,
        layouts: 0,
    };
    let mut speed = if scene.slow_until > 0.0 { 4 } else { 8 };
    letters.set(&ask(speed)).unwrap();
    let (mut tick, mut rows, mut pending) = (0.5, 0u64, None::<(u64, f64)>);
    let mut tones: BTreeMap<u32, f64> = BTreeMap::new();
    let mut events = Vec::new();
    let mut blocks = audio.chunks(BLOCK);
    let mut going = true;
    while going {
        events.clear();
        match blocks.next() {
            Some(b) => engine.push_audio(b, &mut events),
            None => {
                engine.finish(&mut events);
                going = false;
            }
        }
        let first_revised = run.revised.len();
        for e in &events {
            if let EngineEvent::Char { ch, .. } = e {
                run.chars.push((ch.time_s, token_str(ch.token).unwrap()));
            }
            match e {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => {
                    tones.insert(*channel, *freq_hz);
                    run.tones.insert(*channel, *freq_hz);
                }
                EngineEvent::Char { channel, ch } if ch.token == SPACE => {
                    let last = run.read.iter_mut().rev().find(|r| r.channel == *channel);
                    if let Some(r) = last {
                        r.spaced = true;
                    }
                }
                EngineEvent::Char { channel, ch } => run.read.push(Read {
                    channel: *channel,
                    text: token_str(ch.token).unwrap(),
                    time_s: ch.time_s,
                    spaced: false,
                }),
                EngineEvent::Revision {
                    t_start,
                    t_end,
                    ctx,
                    ..
                } => run.revised.push(Revised {
                    t_start: *t_start,
                    t_end: *t_end,
                    ctx: ctx.clone(),
                    chars: 0,
                    lists: (run.lists.len() - 1, 0),
                }),
                EngineEvent::Spectrum { time_s, power, .. } => {
                    let group = rows * u64::from(speed) * 256 / 8000;
                    rows += 1;
                    if pending.is_none_or(|(g, _)| g != group) {
                        if let Some((_, start_s)) = pending {
                            run.picture.push(start_s);
                            run.columns += 1;
                        }
                        pending = Some((group, time_s - ROW_S / 2.0));
                    }
                    let level: f32 = power[76..=78].iter().sum();
                    run.levels.push((*time_s, f64::from(level)));
                }
                _ => {}
            }
            let tone = match e {
                EngineEvent::Char { channel, .. } => tones.get(channel).copied(),
                _ => None,
            };
            letters.event(e, tone.unwrap_or(0.0));
        }
        let now = engine.stream_time_s();
        let channels = engine.channels_shown();
        for c in &channels {
            tones.insert(c.channel, c.freq_hz);
        }
        if tick <= now {
            letters.status(now, &channels);
            while tick <= now {
                tick += 0.5;
            }
        }
        letters.observe(now, &[]);
        if speed == 4 && now >= scene.slow_until {
            speed = 8;
            if let Some((_, start_s)) = pending.take() {
                run.picture.push(start_s);
                run.columns += 1;
            }
            letters.set(&ask(8)).unwrap();
        }
        let from = Instant::now();
        let list = letters.take();
        if let Some(list) = list {
            run.layout += from.elapsed();
            run.layouts += 1;
            run.lists.push((now, list));
            run.known.push(run.read.len());
        }
        for r in &mut run.revised[first_revised..] {
            r.lists.1 = run.lists.len() - 1;
            r.chars = run.chars.len();
        }
    }
    run
}

/// The lists that the session of the page gives for the same sound in the same blocks.
fn lists_of_the_page(scene: &Scene, audio: &[f32]) -> Vec<(f64, String)> {
    let dir = root().join("models/cw-v1-s-v7");
    let assets = Assets {
        model_meta: std::fs::read_to_string(dir.join("model.json")).unwrap(),
        model_stream: std::fs::read(dir.join("model-stream.onnx")).unwrap(),
        ..Assets::default()
    };
    assert!(matches!(scene.mode, Mode::Multi { max_channels: 8 }));
    let config = r#"{"sample_rate":8000,"mode":"multi","max_channels":8,"decoder":"neural"}"#;
    let mut s = Session::new(&parse_config(config).unwrap(), &assets).unwrap();
    s.set_letters(&ask(8)).unwrap();
    let mut lists = vec![(0.0, "[]".to_string())];
    for b in audio.chunks(BLOCK) {
        s.push_audio(b);
        lists.extend(s.take_letters().map(|l| (s.stream_time_s(), l)));
    }
    s.finish();
    lists.extend(s.take_letters().map(|l| (s.stream_time_s(), l)));
    lists
}

// ---------- the measures ----------

/// The pairs (sent, read) of equal letters in the alignment with the fewest edits, of those the closest in time (`matches` of
/// `tools/reference/letter_place.py`).
fn matches(sent: &[&Sent], read: &[&Read]) -> Vec<(usize, usize)> {
    let (n, m) = (sent.len(), read.len());
    let mut cost = vec![vec![0.0f64; m + 1]; n + 1];
    let mut pair = vec![vec![0.0f64; m + 1]; n + 1];
    for (i, row) in cost.iter_mut().enumerate() {
        row[0] = i as f64;
    }
    for (j, c) in cost[0].iter_mut().enumerate() {
        *c = j as f64;
    }
    for i in 1..=n {
        for j in 1..=m {
            let far = (read[j - 1].time_s - sent[i - 1].end).abs().min(10.0);
            let step = if sent[i - 1].text == read[j - 1].text {
                1e-5 * far
            } else {
                1.0
            };
            pair[i][j] = cost[i - 1][j - 1] + step;
            cost[i][j] = pair[i][j]
                .min(cost[i - 1][j] + 1.0)
                .min(cost[i][j - 1] + 1.0);
        }
    }
    let (mut out, mut i, mut j) = (Vec::new(), n, m);
    while i > 0 && j > 0 {
        if cost[i][j] == pair[i][j] {
            (i, j) = (i - 1, j - 1);
            if sent[i].text == read[j].text {
                out.push((i, j));
            }
        } else if cost[i][j] == cost[i - 1][j] + 1.0 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
struct Tally {
    /// Letters read, and those shown.
    read: usize,
    shown: usize,
    /// Letters shown and read correctly, and those over their own signal.
    right: usize,
    own: usize,
    /// The same for the last letters of the words.
    last_right: usize,
    last_own: usize,
    /// Callsigns read correctly, and those shown.
    calls: usize,
    calls_shown: usize,
    /// Letters of the picture that are not in the text.
    from_nothing: usize,
    /// The smallest distance of two letters of a station, and the farthest a shown letter moved, widths.
    closest: Option<f64>,
    moved: f64,
}

impl Tally {
    fn add(&mut self, o: &Tally) {
        self.read += o.read;
        self.shown += o.shown;
        self.right += o.right;
        self.own += o.own;
        self.last_right += o.last_right;
        self.last_own += o.last_own;
        self.calls += o.calls;
        self.calls_shown += o.calls_shown;
        self.from_nothing += o.from_nothing;
        self.closest = match (self.closest, o.closest) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.moved = self.moved.max(o.moved);
    }
    fn shown_pct(&self) -> f64 {
        100.0 * self.shown as f64 / self.read.max(1) as f64
    }
    fn own_pct(&self) -> f64 {
        100.0 * self.own as f64 / self.right.max(1) as f64
    }
    fn last_own_pct(&self) -> f64 {
        100.0 * self.last_own as f64 / self.last_right.max(1) as f64
    }
    fn calls_pct(&self) -> f64 {
        100.0 * self.calls_shown as f64 / self.calls.max(1) as f64
    }
}

/// Where each letter of the text stands on one list, columns from the start of the scene; and the number of letters that are not in the text.
fn places(
    run: &Run,
    wpm: &BTreeMap<u32, f64>,
    of: &BTreeMap<u32, Vec<usize>>,
    known: usize,
    stamp: Stamp,
    list: &[Word],
) -> (BTreeMap<usize, f64>, usize) {
    let (mut found, mut from_nothing) = (BTreeMap::new(), 0);
    for w in list {
        let at = run.x_of(w.at_s);
        let none = Vec::new();
        let ids = of.get(&w.channel).unwrap_or(&none);
        let ids = &ids[..ids.partition_point(|&id| id < known)];
        let wanted = |id: usize| {
            let r = &run.read[id];
            let dot = 1.2 / wpm.get(&w.channel).copied().unwrap_or(25.0);
            let token = encode(r.text).unwrap()[0];
            run.x_of(middle_s(token, r.time_s, dot, stamp))
        };
        let first = at + w.letters[0].ahead;
        let start = (0..(ids.len() + 1).saturating_sub(w.letters.len()))
            .filter(|&j| {
                let same =
                    |(k, l): (usize, &Letter)| l.text == "?" || l.text == run.read[ids[j + k]].text;
                w.letters.iter().enumerate().all(same)
            })
            .map(|j| ((first - wanted(ids[j])).abs(), j))
            .filter(|(far, _)| *far <= FAR * LETTER)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match start {
            Some((_, j)) => {
                for (k, l) in w.letters.iter().enumerate() {
                    found.insert(ids[j + k], at + l.ahead);
                }
            }
            None => from_nothing += w.letters.len(),
        }
    }
    (found, from_nothing)
}

/// The measures of a scene, for the letters read after the picture got its last speed.
fn measure(scene: &Scene, sent: &[Sent], run: &Run) -> Tally {
    // the station of a channel is the one nearest to its tone; a channel of nobody has the usual speed
    let station = |channel: &u32| {
        let tone = run.tones[channel];
        let near = |a: &&Over, b: &&Over| (a.hz - tone).abs().total_cmp(&(b.hz - tone).abs());
        let o = scene.overs.iter().min_by(near);
        o.filter(|o| (o.hz - tone).abs() < 60.0)
            .map(|o| (o.hz, o.wpm))
    };
    let mut wpm = BTreeMap::new();
    let mut of: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut by_station: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (id, r) in run.read.iter().enumerate() {
        of.entry(r.channel).or_default().push(id);
        if let Some((hz, w)) = station(&r.channel) {
            wpm.insert(r.channel, w);
            by_station.entry(hz as u64).or_default().push(id);
        }
    }
    let mut truth: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    for (hz, mut ids) in by_station {
        ids.sort_by(|a, b| run.read[*a].time_s.total_cmp(&run.read[*b].time_s));
        let mut mine: Vec<&Sent> = sent.iter().filter(|s| s.hz as u64 == hz).collect();
        mine.sort_by(|a, b| a.start.total_cmp(&b.start));
        let read: Vec<&Read> = ids.iter().map(|&i| &run.read[i]).collect();
        for (i, j) in matches(&mine, &read) {
            let s = mine[i];
            if (read[j].time_s - s.end).abs() <= 2.0 {
                let half_gap = 1.5 * 1.2 / s.wpm;
                let span = (run.x_of(s.start - half_gap), run.x_of(s.end + half_gap));
                truth.insert(ids[j], span);
            }
        }
    }
    let mut t = Tally::default();
    // every list in turn: the distances and the moves
    let mut stands: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    let mut seen: Vec<(f64, BTreeMap<usize, f64>)> = Vec::new();
    for ((now, json), &known) in run.lists.iter().zip(&run.known) {
        let list: Vec<Word> = serde_json::from_str(json).unwrap();
        let mut xs: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        for w in &list {
            let at = run.x_of(w.at_s);
            let of_channel = xs.entry(w.channel).or_default();
            of_channel.extend(w.letters.iter().map(|l| at + l.ahead));
        }
        for v in xs.values_mut() {
            v.sort_by(f64::total_cmp);
            for d in v.windows(2) {
                let d = (d[1] - d[0]) / LETTER;
                t.closest = Some(t.closest.map_or(d, |c| c.min(d)));
            }
        }
        let (found, from_nothing) = places(run, &wpm, &of, known, scene.stamp(), &list);
        t.from_nothing += from_nothing;
        stands.retain(|id, _| found.contains_key(id));
        for (&id, &x) in &found {
            let (lo, hi) = stands.entry(id).or_insert((x, x));
            (*lo, *hi) = (lo.min(x), hi.max(x));
            t.moved = t.moved.max((*hi - *lo) / LETTER);
        }
        seen.push((*now, found));
    }
    let stands_later = |id: usize| -> Option<f64> {
        let until = run.read[id].time_s + LOOK_S;
        let at = seen
            .partition_point(|(now, _)| *now <= until)
            .saturating_sub(1);
        seen[at].1.get(&id).copied()
    };
    let inside = |id: usize| run.read[id].time_s >= scene.slow_until;
    for id in (0..run.read.len()).filter(|&id| inside(id)) {
        t.read += 1;
        let Some(x) = stands_later(id) else { continue };
        t.shown += 1;
        if let Some((lo, hi)) = truth.get(&id) {
            let own = usize::from((*lo..=*hi).contains(&x));
            t.right += 1;
            t.own += own;
            if run.read[id].spaced {
                t.last_right += 1;
                t.last_own += own;
            }
        }
    }
    for ids in of.values() {
        for word in ids.split_inclusive(|&id| run.read[id].spaced) {
            let text: String = word.iter().map(|&id| run.read[id].text).collect();
            if inside(word[0]) && scene.calls.contains(&text) {
                t.calls += 1;
                t.calls_shown += usize::from(word.iter().all(|&id| stands_later(id).is_some()));
            }
        }
    }
    t
}

/// How much later the rows of the picture carry the keying than it was sent, seconds: the shift at which their levels agree best.
fn lag_of_the_rows(sent: &[Over], run: &Run) -> f64 {
    let mut marks = Vec::new();
    for o in sent {
        let tokens = encode(&o.text).unwrap();
        let k = key_text(&tokens, &Fist::machine(o.wpm), &mut Rng::from_seed(0));
        marks.extend(k.marks.iter().map(|m| (o.at_s + m.t_on, o.at_s + m.t_off)));
    }
    let mean = run.levels.iter().map(|l| l.1).sum::<f64>() / run.levels.len() as f64;
    let score = |shift: f64| -> f64 {
        run.levels
            .iter()
            .filter(|(t, _)| {
                let at = marks.partition_point(|m| m.0 <= t - shift);
                at > 0 && marks[at - 1].1 > t - shift
            })
            .map(|(_, level)| level - mean)
            .sum()
    };
    (-20..=20)
        .map(|k| f64::from(k) * 0.004)
        .max_by(|a, b| score(*a).total_cmp(&score(*b)))
        .unwrap()
}

/// Looks at every revision of a run: the new words stand where the revised signal is, and no other word changes. Gives the measures of the new
/// letters, the number of the revisions that changed the picture (as `calls`), and what was wrong.
fn check_revisions(scene: &Scene, sent: &[Sent], run: &Run) -> (Tally, Vec<String>) {
    let list = |i: usize| -> Vec<Word> { serde_json::from_str(&run.lists[i].1).unwrap() };
    let text = |w: &Word| -> String { w.letters.iter().map(|l| l.text.as_str()).collect() };
    let span = |w: &Word| {
        let at = run.x_of(w.at_s);
        (
            at + w.letters[0].ahead,
            at + w.letters[w.letters.len() - 1].ahead,
        )
    };
    let same = |a: &Word, b: &Word| {
        text(a) == text(b) && (span(a).1 - span(b).1).abs() <= 0.5 * LETTER + 1e-6
    };
    // the middle of the longest letter is so much before its stamp, and the revision is given in stamps
    let before_s = 13.0 * 1.2 / scene.overs[0].wpm;
    let (mut t, mut wrong) = (Tally::default(), Vec::new());
    for g in run.revised.chunk_by(|a, b| a.lists == b.lists) {
        let (from, to) = g[0].lists;
        if from == to {
            continue;
        }
        let (before, after, now) = (list(from), list(to), run.lists[to].0);
        let revised = |w: &Word| {
            let at = |r: &Revised| {
                span(w).1 >= run.x_of(r.t_start - before_s) && span(w).0 <= run.x_of(r.t_end)
            };
            g.iter().any(at)
        };
        // the text as the program shows it then: each revision in the place of the characters it covers, at the time it starts
        let done = run.revised.partition_point(|r| r.lists.1 <= to);
        let covered = |t: f64| {
            run.revised[..done]
                .iter()
                .any(|r| t >= r.t_start && t <= r.t_end)
        };
        let chars = run.chars[..g[0].chars].iter().filter(|c| !covered(c.0));
        let mut parts: Vec<(f64, u8, &str)> = chars.map(|c| (c.0, 1, c.1)).collect();
        parts.extend(
            run.revised[..done]
                .iter()
                .map(|r| (r.t_start, 0, r.ctx.as_str())),
        );
        parts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let shown_text: Vec<char> = parts.iter().flat_map(|p| p.2.chars()).collect();
        let in_text = |w: &Word| {
            let shown: Vec<char> = text(w).chars().collect();
            let equal = |(a, b): (&char, &char)| a == b || *b == '?' && *a != ' ';
            shown_text
                .windows(shown.len())
                .any(|t| t.iter().zip(&shown).all(equal))
        };
        // a revision that ends inside a word cuts it: the rest of the word stands where it stood
        let rest = |w: &Word| {
            before.iter().any(|b| {
                let stood = (span(b).1 - span(w).1).abs() <= 0.5 * LETTER + 1e-6;
                revised(b) && stood && text(b).ends_with(&text(w))
            })
        };
        // the last word may have grown in the same block
        let last = |w: &Word, list: &[Word]| list.last() == Some(w);
        let mut new = Vec::new();
        for w in after.iter().filter(|a| !before.iter().any(|b| same(a, b))) {
            if revised(w) && in_text(w) {
                new.push(w);
            } else if !(last(w, &after) || rest(w)) {
                wrong.push(format!("{} appeared with {:?}", text(w), g[0].ctx));
            }
        }
        for w in before.iter().filter(|b| !after.iter().any(|a| same(a, b))) {
            if !(revised(w) || last(w, &before) || w.at_s < now - 31.0) {
                wrong.push(format!("{} vanished with {:?}", text(w), g[0].ctx));
            }
        }
        if new.is_empty() {
            continue;
        }
        t.calls += 1;
        // the new letters, with the time of the place they stand at
        let mut letters = Vec::new();
        for w in new {
            for l in &w.letters {
                let token = encode(&l.text).ok().and_then(|t| t.first().copied());
                letters.push(Read {
                    channel: w.channel,
                    text: token.and_then(token_str).unwrap_or("?"),
                    time_s: w.at_s + l.ahead / 8.0,
                    spaced: false,
                });
            }
        }
        let (a, b) = (
            letters[0].time_s - 1.0,
            letters[letters.len() - 1].time_s + 1.0,
        );
        let near: Vec<&Sent> = sent.iter().filter(|s| s.end >= a && s.start <= b).collect();
        t.read += letters.len();
        for (i, j) in matches(&near, &letters.iter().collect::<Vec<_>>()) {
            let (s, x) = (near[i], run.x_of(letters[j].time_s));
            let half_gap = 1.5 * 1.2 / s.wpm;
            let over = run.x_of(s.start - half_gap)..=run.x_of(s.end + half_gap);
            t.right += 1;
            t.own += usize::from(over.contains(&x));
        }
    }
    (t, wrong)
}

#[test]
#[ignore = "20 s in release on 4 cores: the letters of the waterfall on sound (FUNC6.2)"]
fn the_letters_stand_over_their_signals() {
    let one = |name, seed, wpm, snr_db, seconds| {
        Scene::quiet(name, seed, seconds).station(600.0, wpm, snr_db)
    };
    let mut scenes = Vec::new();
    for (k, snr_db) in [-9.0, -3.0, 3.0, 10.0, 20.0]
        .repeat(2)
        .into_iter()
        .enumerate()
    {
        let seed = 100 + k as u64;
        scenes.push(one("one, 12 WPM", seed, 12.0, snr_db, 150.0));
        scenes.push(one("one, 25 WPM", seed, 25.0, snr_db, 100.0));
        scenes.push(one("one, 45 WPM", seed, 45.0, snr_db, 80.0));
        for wpm in [20.0, 32.0] {
            scenes.push(one(
                "speed not told, 20 and 32 WPM",
                seed,
                wpm,
                snr_db,
                60.0,
            ));
        }
        scenes.push(Scene {
            slow_until: 50.0,
            ..one("4, then 8 columns/s, 25 WPM", seed, 25.0, snr_db, 120.0)
        });
    }
    // what has no threshold: hands instead of a machine, and the classic decoder
    for (k, snr_db) in [0.0, 10.0, 20.0].repeat(2).into_iter().enumerate() {
        let seed = 150 + k as u64;
        for (name, kind, wpm) in [
            ("straight key, 18 WPM", FistKind::Straight, 18.0),
            ("bug, 25 WPM", FistKind::Bug, 25.0),
            ("paddle, 25 WPM", FistKind::Paddle, 25.0),
        ] {
            let mut scene = Scene::quiet(name, seed, 100.0);
            scene.fist = sample_fist(kind, wpm, &mut Rng::from_seed(seed));
            scenes.push(scene.station(600.0, wpm, snr_db));
        }
        if snr_db > 0.0 {
            scenes.push(Scene {
                classic: true,
                ..one("classic decoder, 25 WPM", seed, 25.0, snr_db, 100.0)
            });
        }
    }
    for seed in [200, 201, 202] {
        let mut five = Scene::quiet("five stations, 24-34 WPM", seed, 80.0);
        five.mode = Mode::Multi { max_channels: 8 };
        // the tones, the speeds and about the levels of the mock-up (docs/design/func6-makieta/band.py)
        for (hz, wpm, snr_db) in [
            (460.0, 28.0, 17.0),
            (640.0, 32.0, 12.0),
            (820.0, 24.0, 4.0),
            (1000.0, 34.0, 19.0),
            (1130.0, 26.0, 9.0),
        ] {
            five = five.station(hz, wpm, snr_db);
        }
        scenes.push(five);
    }
    for seed in [300, 301] {
        for (k, snr_db) in [-15.0, -13.0, -11.0].into_iter().enumerate() {
            let seed = seed + 10 * k as u64;
            for (name, rolling) in [("revisions after", false), ("revisions on the way", true)] {
                scenes.push(Scene {
                    context: Some(rolling),
                    ..one(name, seed, 25.0, snr_db, 120.0)
                });
            }
        }
        scenes.push(Scene::quiet("noise", seed, 60.0));
    }
    type Result = (usize, Tally, String, Vec<String>);
    let results: Mutex<Vec<Result>> = Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(scene) = scenes.get(k) else { return };
                let (audio, sent) = scene.render();
                let run = listen(scene, &audio);
                let mut note = String::new();
                if scene.context.is_some() {
                    let (t, wrong) = check_revisions(scene, &sent, &run);
                    let note = format!(
                        "{} revisions, {} on the picture",
                        run.revised.len(),
                        t.calls
                    );
                    results.lock().unwrap().push((k, t, note, wrong));
                    continue;
                }
                let mut wrong = Vec::new();
                if matches!(scene.mode, Mode::Multi { .. }) {
                    let ms = 1e3 * run.layout.as_secs_f64() / f64::from(run.layouts.max(1));
                    note = format!("{} lists, {ms:.2} ms each", run.layouts);
                    if run.lists != lists_of_the_page(scene, &audio) {
                        wrong.push("the page has other lists".to_string());
                    }
                } else if scene.overs.first().is_some_and(|o| o.snr_db >= 10.0)
                    && scene.fist.kind == FistKind::Machine
                {
                    let lag = lag_of_the_rows(&scene.overs, &run);
                    note = format!("the rows carry the signal {:.0} ms late", 1e3 * lag);
                    if lag.abs() > 0.016 {
                        wrong.push(note.clone());
                    }
                }
                let t = measure(scene, &sent, &run);
                results.lock().unwrap().push((k, t, note, wrong));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    assert_eq!(results.len(), scenes.len());
    let mut sums: BTreeMap<&str, Tally> = BTreeMap::new();
    println!("scene | dB | read | shown % | right | own % | own % of the last letters | calls % of | closest | moved | not in the text");
    let line = |name: &str, db: &str, t: &Tally, note: &str| {
        println!(
            "{name} | {db} | {} | {:.1} | {} | {:.1} | {:.1} of {} | {:.1} of {} | {:.3} | {:.3} | {} {note}",
            t.read,
            t.shown_pct(),
            t.right,
            t.own_pct(),
            t.last_own_pct(),
            t.last_right,
            t.calls_pct(),
            t.calls,
            t.closest.unwrap_or(f64::NAN),
            t.moved,
            t.from_nothing,
        );
    };
    let mut faults = Vec::new();
    for (k, t, note, wrong) in &results {
        faults.extend(wrong.iter().map(|w| format!("{}: {w}", scenes[*k].name)));
        let db = scenes[*k].overs.first().map_or("-".to_string(), |o| {
            if matches!(scenes[*k].mode, Mode::Multi { .. }) {
                "4..19".to_string()
            } else {
                format!("{:.0}", o.snr_db)
            }
        });
        line(scenes[*k].name, &db, t, note);
        sums.entry(scenes[*k].name).or_default().add(t);
    }
    println!("--- together");
    for (name, t) in &sums {
        line(name, "all", t, "");
    }
    assert!(faults.is_empty(), "{faults:#?}");
    for name in ["revisions after", "revisions on the way"] {
        assert!(sums[name].calls >= 10, "{name}: too few to say anything");
    }
    // the thresholds of docs/QUESTIONS.md
    for (name, shown, own, last, calls) in [
        ("one, 12 WPM", 99.0, 97.0, 0.0, 0.0),
        ("one, 25 WPM", 99.0, 94.0, 97.0, 0.0),
        ("one, 45 WPM", 80.0, 70.0, 0.0, 95.0),
        ("five stations, 24-34 WPM", 97.0, 90.0, 97.0, 0.0),
        ("4, then 8 columns/s, 25 WPM", 95.0, 90.0, 0.0, 0.0),
        ("speed not told, 20 and 32 WPM", 97.0, 85.0, 0.0, 0.0),
    ] {
        let t = &sums[name];
        let of_last = t.last_own_pct();
        assert!(of_last >= last, "{name}: own {of_last:.1} of the last");
        assert!(t.shown_pct() >= shown, "{name}: shown {:.1}", t.shown_pct());
        assert!(t.own_pct() >= own, "{name}: own {:.1}", t.own_pct());
        assert!(t.calls_pct() >= calls, "{name}: calls {:.1}", t.calls_pct());
    }
    for (name, t) in &sums {
        assert_eq!(
            t.from_nothing, 0,
            "{name}: letters that are not in the text"
        );
        assert!(
            t.closest.is_none_or(|c| c >= 0.95),
            "{name}: {:?}",
            t.closest
        );
        assert!(t.moved <= 0.5 + 1e-6, "{name}: moved {:.3}", t.moved);
    }
}
