//! The state and the window of the program over a contest of 48 hours (T67.35). The events come from an engine that hears the simulator for a while, and then
//! from the same events again and again, later and with other callsigns: so two days pass in minutes.

use super::*;
use cw_core::token::{decode, encode, SPACE};
use cw_engine::StreamOffsets;
use cw_sim::soak::{soak_piece, SoakSound};
use std::sync::mpsc::{channel, Sender};

const RATE: f64 = 8000.0;
/// Seconds of sound that are made at once, and between two rows of the table.
const PIECE_S: f64 = 600.0;

/// The simulator as a live input that is always ready.
struct Scene {
    sound: SoakSound,
    stations: usize,
    calls: Vec<String>,
    left_s: f64,
    number: u64,
    piece: Vec<f32>,
    at: usize,
}

impl cw_engine::AudioSource for Scene {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        if self.at == self.piece.len() && self.left_s > 0.0 {
            let s = self.left_s.min(PIECE_S);
            self.left_s -= s;
            self.piece = soak_piece(self.sound, self.stations, &self.calls, self.number, s);
            self.number += 1;
            self.at = 0;
        }
        let n = buf.len().min(self.piece.len() - self.at);
        buf[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        n
    }
    fn is_finished(&self) -> bool {
        self.at == self.piece.len() && self.left_s <= 0.0
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

/// Whether a word looks like a callsign, not like a report or a number.
fn is_call(word: &str) -> bool {
    let letters = word.chars().filter(char::is_ascii_uppercase).count();
    let digit = word.chars().any(|c| c.is_ascii_digit());
    word.len() >= 4 && letters >= 2 && digit
}

/// The letters and the digits moved on by `k`.
fn other_call(word: &str, k: u8) -> String {
    let turn = |c: char| match c {
        'A'..='Z' => char::from(b'A' + (c as u8 - b'A' + k % 26) % 26),
        '0'..='9' => char::from(b'0' + (c as u8 - b'0' + k % 10) % 10),
        _ => c,
    };
    word.chars().map(turn).collect()
}

fn other_text(text: &str, k: u8) -> String {
    let words = text.split(' ');
    let new = |w: &str| {
        if is_call(w) {
            other_call(w, k)
        } else {
            w.to_string()
        }
    };
    words.map(new).collect::<Vec<_>>().join(" ")
}

/// Marks the characters that stand in callsigns.
fn call_places<'a>(chars: impl Iterator<Item = (usize, &'a DecodedChar)>, out: &mut Vec<usize>) {
    let mut word: Vec<(usize, u8)> = Vec::new();
    let mut end = |word: &mut Vec<(usize, u8)>| {
        let tokens: Vec<u8> = word.iter().map(|x| x.1).collect();
        if is_call(&decode(&tokens)) {
            out.extend(word.iter().map(|x| x.0));
        }
        word.clear();
    };
    for (i, c) in chars {
        if c.token == SPACE {
            end(&mut word);
        } else {
            word.push((i, c.token));
        }
    }
    end(&mut word);
}

use cw_core::decoder::DecodedChar;

fn other_token(token: u8, k: u8) -> u8 {
    let new = encode(&other_call(&decode(&[token]), k)).unwrap_or_default();
    new.first()
        .copied()
        .filter(|_| new.len() == 1)
        .unwrap_or(token)
}

/// What an engine told, to be told again.
struct Tape {
    events: Vec<EngineEvent>,
    /// The places of the letters of callsigns among the `Char` events.
    calls: Vec<usize>,
    rows: Vec<Vec<f32>>,
    length_s: f64,
}

impl Tape {
    fn new(mut events: Vec<EngineEvent>, rows: Vec<Vec<f32>>, length_s: f64) -> Tape {
        let mut channels: std::collections::BTreeMap<u32, Vec<(usize, DecodedChar)>> =
            Default::default();
        for (i, e) in events.iter_mut().enumerate() {
            if let EngineEvent::Char { channel, ch } = e {
                channels.entry(*channel).or_default().push((i, ch.clone()));
            }
        }
        let mut calls = Vec::new();
        for list in channels.values() {
            call_places(list.iter().map(|(i, c)| (*i, c)), &mut calls);
        }
        calls.sort_unstable();
        Tape {
            events,
            calls,
            rows,
            length_s,
        }
    }

    /// The event `i` in the round `k` (from 1 on), before its time and its numbers are moved.
    fn event(&self, i: usize, k: u8) -> EngineEvent {
        let mut e = self.events[i].clone();
        match &mut e {
            EngineEvent::Char { ch, .. } if self.calls.binary_search(&i).is_ok() => {
                ch.token = other_token(ch.token, k);
            }
            EngineEvent::Spectrum { power, .. } => *power = self.rows[i % self.rows.len()].clone(),
            EngineEvent::Revision {
                raw,
                ctx,
                raw_tokens,
                ctx_tokens,
                ..
            } => {
                for (text, tokens) in [(raw, raw_tokens), (ctx, ctx_tokens)] {
                    let (spoken, new) = (decode(tokens), other_text(&decode(tokens), k));
                    if let Some(t) = encode(&new).ok().filter(|t| t.len() == tokens.len()) {
                        if new != spoken {
                            *text = other_text(text, k);
                            *tokens = t;
                        }
                    }
                }
            }
            EngineEvent::FinalText { chars, calls, .. } => {
                let mut places = Vec::new();
                call_places(chars.iter().enumerate(), &mut places);
                for p in places {
                    chars[p].token = other_token(chars[p].token, k);
                }
                for c in calls {
                    c.text = other_text(&c.text, k);
                }
            }
            EngineEvent::CallCandidate(c) => c.text = other_text(&c.text, k),
            _ => {}
        }
        e
    }
}

fn of_process(key: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let l = s.lines().find(|l| l.starts_with(key)).unwrap_or_default();
    let n = l.split_whitespace().nth(1).and_then(|n| n.parse().ok());
    n.unwrap_or(0)
}

/// How much every part of the state holds: the length of what it prints of itself.
fn sizes(app: &CwApp) -> Vec<(&'static str, usize)> {
    fn of(x: &dyn std::fmt::Debug) -> usize {
        struct Count(usize);
        impl std::fmt::Write for Count {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                self.0 += s.len();
                Ok(())
            }
        }
        let mut n = Count(0);
        let _ = std::fmt::write(&mut n, format_args!("{x:?}"));
        n.0
    }
    let s = &app.state;
    vec![
        ("channels", s.channels.len()),
        ("chars", s.channels.iter().map(|c| c.chars.len()).sum()),
        (
            "revisions",
            s.channels.iter().map(|c| c.revisions.len()).sum(),
        ),
        (
            "zone_marks",
            s.channels.iter().map(|c| c.zone_marks.len()).sum(),
        ),
        ("calls", s.calls.len()),
        ("dividers", s.dividers.len()),
        ("exch", of(&s.exch)),
        ("alert", of(&s.alert)),
        ("dx", of(&s.dx)),
        ("dx_listen", of(&s.dx_listen)),
        ("notes", of(&s.notes)),
        ("radar", of(&s.radar)),
        ("sap", of(&s.sap)),
        ("letters", of(&s.letters)),
        ("heard", of(&s.heard)),
        ("trace", of(&s.trace)),
        ("repeats", of(&s.repeats)),
        ("stations", of(&s.stations)),
        ("turns", of(&s.turns)),
        ("tracks", of(&s.tracks)),
        ("tx", of(&s.tx)),
        ("learn", of(&s.learn)),
        ("keybar", of(&s.keybar)),
        ("private", s.debug_private_len()),
    ]
}

/// The window drives on: the events go through its queue, and it is drawn once a minute of sound.
struct Run {
    app: CwApp,
    ctx: egui::Context,
    tx: Sender<EngineEvent>,
    now_s: f64,
    next_frame_s: f64,
    next_row_s: f64,
    /// Processor time of the events and of the frames since the last row, milliseconds.
    events_ms: f64,
    frames_ms: Vec<f64>,
    late: Vec<f64>,
    threads: u64,
    table: Vec<Vec<(&'static str, f64)>>,
    print: bool,
}

impl Run {
    fn new(name: &str, area: crate::workspace::Workspace, mode: ModeChoice) -> Run {
        let mut s = Settings::default();
        s.normalize_workspaces();
        let dir = std::env::temp_dir().join(format!("cw-app-soak-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        s.session_log = true;
        s.session_dir = dir.join("sessions").display().to_string();
        s.my_call = "SP9XYZ".into();
        let mut app = CwApp::with_settings(s, dir.join("settings.json"));
        app.switch_workspace(area);
        app.set_mode(mode);
        app.start_session(RATE as u32);
        let (tx, rx) = channel();
        app.events = Some(rx);
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        Run {
            app,
            ctx,
            tx,
            now_s: 0.0,
            next_frame_s: 60.0,
            next_row_s: PIECE_S,
            events_ms: 0.0,
            frames_ms: Vec::new(),
            late: Vec::new(),
            threads: 0,
            table: Vec::new(),
            print: false,
        }
    }

    fn event(&mut self, e: EngineEvent) {
        if let EngineEvent::Revision {
            second: true,
            t_end,
            ..
        } = &e
        {
            self.late.push(self.now_s - t_end);
        }
        let tick = match &e {
            EngineEvent::Status { stream_time_s, .. } => Some(*stream_time_s),
            _ => None,
        };
        self.tx.send(e).unwrap();
        let Some(now) = tick else { return };
        self.now_s = now;
        let t0 = Instant::now();
        self.app.drain_events();
        self.events_ms += t0.elapsed().as_secs_f64() * 1000.0;
        self.threads = self.threads.max(of_process("Threads:"));
        if now >= self.next_frame_s {
            self.next_frame_s = now + 60.0;
            // the first one makes the picture and the text of the minute, the second one is an ordinary frame
            for first in [true, false] {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 800.0),
                    )),
                    ..Default::default()
                };
                let kind = self.app.effective_decoder();
                let t0 = Instant::now();
                let app = &mut self.app;
                let mut out = self
                    .ctx
                    .run_ui(input, |ui| app.main_layout(ui, kind.clone()));
                let _ = self.ctx.tessellate(std::mem::take(&mut out.shapes), 1.0);
                out.textures_delta.clear();
                if !first {
                    self.frames_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
                }
            }
        }
        if now >= self.next_row_s {
            self.next_row_s += PIECE_S;
            self.row();
        }
    }

    fn row(&mut self) {
        let mid = |x: &mut Vec<f64>| {
            x.sort_by(f64::total_cmp);
            let m = x.get(x.len() / 2).copied().unwrap_or(0.0);
            let most = x.last().copied().unwrap_or(0.0);
            x.clear();
            (m, most)
        };
        let (frame, _) = mid(&mut self.frames_ms);
        let (late, latest) = mid(&mut self.late);
        let log = self.app.session.as_ref().map(|s| s.path().to_path_buf());
        let log = log.and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
        let mut row = vec![
            ("hours", self.now_s / 3600.0),
            ("rss_mib", of_process("VmRSS:") as f64 / 1024.0),
            ("threads", self.threads as f64),
            ("events_ms_per_s", self.events_ms / PIECE_S),
            ("frame_ms", frame),
            ("late_s", late),
            ("latest_s", latest),
            ("log_mib", log as f64 / 1048576.0),
        ];
        row.extend(sizes(&self.app).into_iter().map(|(n, x)| (n, x as f64)));
        self.events_ms = 0.0;
        self.threads = 0;
        if self.print {
            if self.table.is_empty() {
                let names: Vec<&str> = row.iter().map(|x| x.0).collect();
                println!("{}", names.join("\t"));
            }
            let cells: Vec<String> = row
                .iter()
                .map(|(_, x)| format!("{:.*}", if x.fract() == 0.0 { 0 } else { 3 }, x))
                .collect();
            println!("{}", cells.join("\t"));
        }
        self.table.push(row);
    }

    /// The engine of the settings of the window hears `scene`; its events go into the window, and those of the last `keep_s` seconds onto a tape,
    /// without the rows of the `picture` when they are not wanted.
    fn hear(&mut self, scene: Scene, keep_s: f64, picture: bool) -> Tape {
        let length = scene.left_s;
        let from = length - keep_s;
        let mut cfg = self.app.current_settings().to_engine_config(RATE as u32);
        cfg.decoder = self.app.effective_decoder();
        let (worker, events) = Worker::spawn(cfg, Box::new(scene)).unwrap();
        let (mut kept, mut rows) = (Vec::new(), Vec::new());
        for e in events {
            let wanted = picture || !matches!(e, EngineEvent::Spectrum { .. });
            if self.now_s >= from && wanted {
                let mut e = e.clone();
                if let EngineEvent::Spectrum { power, .. } = &mut e {
                    let row = std::mem::take(power);
                    if rows.len() < 997 {
                        rows.push(row);
                    }
                }
                kept.push(e);
            }
            self.event(e);
        }
        drop(worker);
        Tape::new(kept, rows, length)
    }

    /// The tape again and again until `hours`.
    fn again(&mut self, tape: &Tape, hours: f64) {
        let mut offsets = StreamOffsets::default();
        // the numbers that the tape itself has used
        offsets.shift(&mut tape.events.clone());
        for k in 1u8.. {
            if self.now_s >= hours * 3600.0 {
                return;
            }
            offsets.advance(tape.length_s);
            for i in 0..tape.events.len() {
                let mut e = [tape.event(i, k)];
                offsets.shift(&mut e);
                let [mut e] = e;
                if let EngineEvent::Status {
                    stream_time_s,
                    channels,
                    ..
                } = &mut e
                {
                    *stream_time_s += offsets.time_offset_s;
                    for c in channels {
                        c.channel += offsets.id_offset;
                    }
                }
                self.event(e);
            }
        }
    }
}

fn scene(sound: SoakSound, stations: usize, hours: f64) -> Scene {
    let book = cw_lang::calls::CallBook::load(std::path::Path::new("databases/MASTER.SCP"));
    let calls = book.map_or(Vec::new(), |b| b.iter().map(str::to_string).collect());
    Scene {
        sound,
        stations,
        calls,
        left_s: hours * 3600.0,
        number: 0,
        piece: Vec::new(),
        at: 0,
    }
}

/// Two minutes of the band, and the same again and again for two hours: what the state keeps of it does not grow with the hours. (An hour after
/// a channel closed its text goes, so the first hour does not count.)
#[test]
fn the_state_does_not_grow_with_the_hours() {
    let mut run = Run::new(
        "short",
        crate::workspace::Workspace::Contest,
        ModeChoice::Multi,
    );
    run.app.decoder_by_mode = [DecoderChoice::Classic; 2];
    let mut two = scene(SoakSound::Contest, 6, 1.0 / 30.0);
    two.calls = vec!["SP9ABC".into(), "DL1XYZ".into(), "K5ZD".into()];
    let tape = run.hear(two, 120.0, false);
    run.again(&tape, 2.0);
    let at = |hours: f64, name: &str| {
        let row = (run.table.iter())
            .find(|r| r[0].1 > hours - 0.01)
            .expect("a row");
        let cell = row.iter().find(|x| x.0 == name).expect("a column");
        cell.1
    };
    assert!(at(4.0 / 3.0, "chars") > 1000.0, "the text came");
    for (name, _) in &sizes(&run.app) {
        let (before, after) = (at(4.0 / 3.0, name), at(2.0, name));
        // (what is there at one moment differs a little from that of another)
        assert!(
            after <= 1.25 * before + 3000.0,
            "{name}: {before} after 1 h 20 min, {after} after 2 h"
        );
    }
}

/// The long run: `CW_SOAK="contest multi 1 48"` (area, mode, hours of the engine, hours in all) and `CW_SOAK_SOUND` (contest, talk, noise, silence).
/// `CW_SOAK="contest multi 1 48" cargo test --release -p cw-app the_window_over_many_hours -- --ignored --nocapture`; `CW_SOAK_DUMP=FILE` writes what the
/// largest parts of the state hold at the end.
#[test]
#[ignore = "hours of sound (T67.35): prints a table, run with --release --ignored --nocapture"]
fn the_window_over_many_hours() {
    use crate::workspace::Workspace;
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let what = std::env::var("CW_SOAK").unwrap_or("contest multi 0.5 4".into());
    let w: Vec<&str> = what.split_whitespace().collect();
    let area = match w[0] {
        "contest" => Workspace::Contest,
        "dx" => Workspace::Dx,
        _ => Workspace::Ragchew,
    };
    let multi = w[1] == "multi";
    let hours = |i: usize| w[i].parse::<f64>().unwrap();
    let sound = match std::env::var("CW_SOAK_SOUND").as_deref() {
        Ok("talk") => SoakSound::Talk,
        Ok("noise") => SoakSound::Noise,
        Ok("silence") => SoakSound::Silence,
        _ => SoakSound::Contest,
    };
    let mode = if multi {
        ModeChoice::Multi
    } else {
        ModeChoice::Single
    };
    let mut run = Run::new("long", area, mode);
    run.print = true;
    let stations = if multi { 16 } else { 1 };
    let heard_s = hours(2) * 3600.0;
    let mut tape = run.hear(scene(sound, stations, hours(2)), heard_s.min(3600.0), true);
    // (a tape shorter than what was heard begins later)
    let from = heard_s - heard_s.min(3600.0);
    tape.length_s = heard_s - from;
    assert!(
        from < 1.0 || hours(3) <= hours(2),
        "a tape of the whole run only"
    );
    run.again(&tape, hours(3));
    // what is in the part that grows
    if let Ok(file) = std::env::var("CW_SOAK_DUMP") {
        let s = &run.app.state;
        let text = format!("{:?}\n{:?}\n{:?}\n{:?}\n", s.exch, s.dx, s.radar, s.learn);
        std::fs::write(file, text).unwrap();
    }
}
