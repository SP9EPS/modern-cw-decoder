//! How long the window stands still at a Start, a Stop and a dropped file, and how soon the sound is decoded (T44.42).

use super::random_tests::{Dropped, Sound};
use super::*;
use crate::settings_ui::Setting;
use crate::workspace::Workspace;
use cw_sim::soak::{soak_piece, SoakSound};
use eframe::App as _;

/// The program without a screen, drawn 60 times a second; a frame = all the work of the thread of the window.
struct Window {
    app: CwApp,
    ctx: egui::Context,
    began: Instant,
}

/// What an action did: the longest frame after it and the time until its sound came as a row of the picture, ms.
#[derive(Clone, Copy)]
struct Took {
    frame: f64,
    sound: Option<f64>,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

impl Window {
    fn new(dir: &Path, sound: &Sound, area: Workspace) -> Window {
        let mut s = Settings::default();
        s.normalize_workspaces();
        s.switch_workspace(area);
        s.my_call = "SP9XYZ".into();
        s.session_dir = dir.join("sessions").display().to_string();
        let mut app = CwApp::with_settings(s, dir.join("settings.json"));
        app.refresh_models();
        app.test_sound = Some(sound.clone());
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.enable_accesskit();
        let began = Instant::now();
        let mut w = Window { app, ctx, began };
        w.run(0.5);
        w
    }

    /// One frame; `act` is done by the thread of the window in it.
    fn frame(&mut self, input: egui::RawInput, act: impl FnOnce(&mut CwApp)) -> f64 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 768.0),
            )),
            time: Some(self.began.elapsed().as_secs_f64()),
            ..input
        };
        let mut frame = eframe::Frame::_new_kittest();
        let (app, t0) = (&mut self.app, Instant::now());
        act(app);
        app.logic(&self.ctx, &mut frame);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
        let _ = (self.ctx).tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();
        ms(t0)
    }

    fn run(&mut self, seconds: f64) -> f64 {
        self.act(seconds, egui::RawInput::default(), |_| ()).frame
    }

    fn act(&mut self, seconds: f64, input: egui::RawInput, act: impl FnOnce(&mut CwApp)) -> Took {
        let mut rows = self.app.state.waterfall.version();
        let mut file = self.app.file_ctl.is_some();
        let band = self.app.band.is_some();
        let ran = self.app.receiving();
        let t0 = Instant::now();
        let mut took = Took {
            frame: self.frame(input, act),
            sound: None,
        };
        loop {
            let app = &self.app;
            let now = app.state.waterfall.version();
            let heard = match &app.band {
                Some(run) => !band && run.with_view(|v| v.time_s > 0.0) == Some(true),
                None => app.worker.is_some() && now != rows && now > 0,
            };
            // what ran goes on until the file is there: its rows are not those of the file
            let begins = !file && app.file_ctl.is_some();
            if begins {
                (file, rows) = (true, now);
            }
            if heard && !begins && took.sound.is_none() {
                took.sound = Some(ms(t0));
            }
            // (a start is followed to its first sound, a Stop right after a start is not kept waiting)
            let on_its_way = app.starting() || (!ran && app.receiving() && took.sound.is_none());
            let waits = seconds >= 0.3 && on_its_way && ms(t0) < 20_000.0;
            if ms(t0) >= seconds * 1000.0 && !waits {
                return took;
            }
            std::thread::sleep(std::time::Duration::from_micros(16_667));
            let one = self.frame(egui::RawInput::default(), |_| ());
            took.frame = took.frame.max(one);
        }
    }

    /// Ctrl+Shift+Enter.
    fn start_stop(&mut self, seconds: f64) -> Took {
        let modifiers = egui::Modifiers {
            ctrl: true,
            command: true,
            shift: true,
            ..Default::default()
        };
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let input = egui::RawInput {
            events: vec![key(true), key(false)],
            ..Default::default()
        };
        let runs = self.app.receiving() || self.app.starting();
        let took = self.act(seconds, input, |_| ());
        let now = self.app.receiving() || self.app.starting();
        assert!(now != runs, "{:?}", self.app.ui_error);
        took
    }

    fn drop_file(&mut self, seconds: f64, path: &Path) -> Took {
        let input = egui::RawInput {
            dropped_files: vec![Arc::new(Dropped(path.to_path_buf()))],
            ..Default::default()
        };
        self.act(seconds, input, |_| ())
    }
}

/// The rows of the table, in the order they were first measured.
#[derive(Default)]
struct Table(Vec<(String, Vec<Took>)>);

impl Table {
    fn add(&mut self, name: &str, took: Took) {
        match self.0.iter_mut().find(|r| r.0 == name) {
            Some(r) => r.1.push(took),
            None => self.0.push((name.into(), vec![took])),
        }
    }

    fn print(&self) {
        let of = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            let n = v.len();
            match n {
                0 => "- | -".to_string(),
                _ => format!("{:.0} | {:.0}", (v[(n - 1) / 2] + v[n / 2]) / 2.0, v[n - 1]),
            }
        };
        println!("| action | n | frame median | longest | sound median | longest |");
        for (name, t) in &self.0 {
            let frames = of(t.iter().map(|t| t.frame).collect());
            let sound = of(t.iter().filter_map(|t| t.sound).collect());
            println!("| {name} | {} | {frames} | {sound} |", t.len());
        }
    }
}

/// The table of `docs/results/t4442-okno.md`: the defaults of the program with the real model. `CW_START_N` = how often (10).
#[test]
#[ignore = "a measurement of about five minutes in real time (release): run it alone with --ignored --nocapture"]
fn how_long_a_start_holds_the_window() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let dir = cw_testkit::temp_dir().join(format!("start-times-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let times: usize = std::env::var("CW_START_N").map_or(10, |n| n.parse().unwrap());
    let calls: Vec<String> = ["SP9ABC", "DL1XYZ", "K5ZD"].map(String::from).to_vec();
    let minute = soak_piece(SoakSound::Contest, 1, &calls, 7, 60.0);
    let wav = |name: &str, minutes: usize, up: usize| {
        let one: Vec<f32> = minute.iter().flat_map(|x| vec![*x; up]).collect();
        let path = dir.join(name);
        cw_sim::wav::write_wav_i16(&path, &one.repeat(minutes), 8000 * up as u32).unwrap();
        path
    };
    let files = [
        ("WAV 1 min, 8 kHz", wav("1.wav", 1, 1)),
        ("WAV 60 min, 8 kHz", wav("60.wav", 60, 1)),
        ("WAV 60 min, 48 kHz", wav("60-48.wav", 60, 6)),
    ];
    let iq = dir.join("band.wav");
    let spec = cw_iq::iqfile::IqHeader {
        sample_rate: 96_000,
        format: cw_iq::iqfile::SampleFormat::S16,
        center_hz: Some(7_030_000.0),
        start_unix: Some(1_795_824_000.0),
    };
    let mut w = cw_iq::iqfile::IqWriter::create(&iq, &spec, Default::default()).unwrap();
    let pairs: Vec<(f32, f32)> = (minute.iter()).flat_map(|x| vec![(*x, 0.0); 12]).collect();
    w.write(&pairs).unwrap();
    w.finish().unwrap();
    let sound = Sound::new(minute.clone(), 1.0);
    let mut table = Table::default();
    for _ in 0..times {
        for (name, area) in [
            ("contest", Workspace::Contest),
            ("ragchew", Workspace::Ragchew),
        ] {
            let mut w = Window::new(&dir, &sound, area);
            table.add(&format!("Start, sound card, {name}"), w.start_stop(3.0));
            table.add(&format!("Stop, sound card, {name}"), w.start_stop(0.3));
            table.add("Start again", w.start_stop(1.0));
            // (a frame of its own: the program changes the decoder between two looks at it)
            for (what, set) in [("classic", "classic"), ("neural", "neural-s")] {
                let took = w.act(0.8, Default::default(), |app| {
                    let before = app.effective_decoder();
                    let mode = app.mode_index();
                    app.decoder_by_mode[mode] = DecoderChoice::parse(set).unwrap();
                    app.sync_engine(before);
                });
                table.add(&format!("the decoder changes to {what}"), took);
            }
            let took = w.act(0.8, Default::default(), |app| {
                app.change(Setting::SecondOpinion(false));
            });
            table.add("the second opinion goes off", took);
            let took = w.act(0.8, Default::default(), |app| {
                app.switch_workspace(Workspace::Dx);
            });
            table.add("another area", took);
            table.add(
                "a 1 min WAV over the sound card",
                w.drop_file(1.5, &files[0].1),
            );
            w.start_stop(0.3);
        }
        let mut w = Window::new(&dir, &sound, Workspace::Contest);
        for (name, path) in &files {
            table.add(name, w.drop_file(2.5, path));
            table.add(&format!("Stop, {name}"), w.start_stop(0.3));
            if !name.ends_with("48 kHz") {
                table.add(&format!("goes on, {name}"), w.start_stop(1.0));
                w.run(0.3);
                w.start_stop(0.3);
            }
            w.app.file_resume = None;
        }
        table.add("IQ file", w.drop_file(0.3, &iq));
        assert!(w.app.iq_file.is_some() && !w.app.receiving());
        w.app.close_iq_file();
        for (name, mode) in [
            ("Demo, receiver", crate::sdr::MODE_RECEIVER),
            ("Demo, band", crate::sdr::MODE_BAND),
        ] {
            w.app.file_resume = None;
            w.app.extra.sdr.use_sdr = true;
            w.app.extra.sdr.mode = mode.into();
            table.add(&format!("Start, {name}"), w.start_stop(2.5));
            table.add(&format!("Stop, {name}"), w.start_stop(0.3));
            w.start_stop(0.15);
            table.add(
                &format!("Stop 0.15 s after Start, {name}"),
                w.start_stop(0.6),
            );
        }
        table.print();
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Writes what the window gets from the engine for a dropped file and for the sound card to the file `CW_START_TAPE` (all events but the status, whose
/// moments are those of the clock), to compare two builds: threshold W3.
#[test]
#[ignore = "a comparison of two builds, 50 s: run it alone with --ignored --nocapture"]
fn what_the_window_gets_from_the_start_on() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let to = std::env::var("CW_START_TAPE").expect("CW_START_TAPE");
    let dir = cw_testkit::temp_dir().join(format!("start-tape-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let calls: Vec<String> = ["SP9ABC", "DL1XYZ", "K5ZD"].map(String::from).to_vec();
    let samples = soak_piece(SoakSound::Contest, 1, &calls, 7, 25.0);
    let path = dir.join("tape.wav");
    cw_sim::wav::write_wav_i16(&path, &samples, 8000).unwrap();
    let sound = Sound::new(samples, 1.0);
    let mut w = Window::new(&dir, &sound, Workspace::Contest);
    let mut out = String::new();
    for name in ["file", "sound card"] {
        w.app.test_tape = Some(Vec::new());
        match name {
            "file" => {
                w.drop_file(1.5, &path);
                while w.app.receiving() {
                    w.run(0.1);
                }
            }
            _ => {
                w.app.file_resume = None;
                w.start_stop(20.0);
            }
        }
        for line in w.app.test_tape.take().unwrap() {
            out += &format!("{name}: {line}\n");
        }
    }
    std::fs::write(to, out).unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

/// What a Start is made of, each part alone, median of ten.
#[test]
#[ignore = "a measurement (release): run it alone with --ignored --nocapture"]
fn what_a_start_is_made_of() {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    std::env::set_current_dir(&root).unwrap();
    fn time<T>(name: &str, mut f: impl FnMut() -> T) {
        let mut v: Vec<f64> = (0..10)
            .map(|_| {
                let t = Instant::now();
                let kept = std::hint::black_box(f());
                let ms = ms(t);
                drop(kept);
                ms
            })
            .collect();
        v.sort_by(f64::total_cmp);
        println!("| {name} | {:.1} | {:.1} |", (v[4] + v[5]) / 2.0, v[9]);
    }
    println!("| part | median, ms | longest, ms |");
    for area in [Workspace::Contest, Workspace::Ragchew] {
        let mut s = Settings::default();
        s.normalize_workspaces();
        s.switch_workspace(area);
        let mut cfg = s.to_engine_config(RATE);
        let app = CwApp::with_settings(s, PathBuf::from("/nonexistent/s.json"));
        cfg.decoder = app.effective_decoder();
        let DecoderKind::Neural { model_dir } = cfg.decoder.clone() else {
            panic!("no model")
        };
        let c = cfg.context.clone().expect("a context");
        // (what a second engine takes while the one before it still runs; Linux)
        let resident = || {
            let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
            let kb = s.lines().find_map(|l| l.strip_prefix("VmRSS:"));
            kb.and_then(|k| k.trim().trim_end_matches(" kB").parse::<f64>().ok())
                .unwrap_or(0.0)
                / 1024.0
        };
        let first = cw_engine::Engine::new(cfg.clone()).unwrap();
        let before = resident();
        let second = cw_engine::Engine::new(cfg.clone()).unwrap();
        println!(
            "{area:?}: {before:.0} MB with one engine, a second one {:.0} MB more",
            resident() - before
        );
        drop((first, second));
        println!("| **{area:?}** | | |");
        time("the whole engine", || {
            cw_engine::Engine::new(cfg.clone()).unwrap()
        });
        time("the model", || cw_decode::Model::load(&model_dir).unwrap());
        time("all of the context", || {
            cw_engine::load_context_parts(&c).unwrap()
        });
        let none = cw_engine::ContextConfig {
            second: None,
            ..c.clone()
        };
        time("the context without the second opinion", || {
            cw_engine::load_context_parts(&none).unwrap()
        });
        let lm = cw_engine::effective_lm_path(&c);
        time("its language model", || {
            cw_lang::NgramModel::load(&lm).unwrap()
        });
        if let Some(p) = &c.scp_path {
            time("the callsign book", || cw_lang::CallBook::load(p).unwrap());
        }
        let parts = cw_engine::EngineParts {
            model: Some(Arc::new(cw_decode::Model::load(&model_dir).unwrap())),
            ..cw_engine::load_context_parts(&c).unwrap()
        };
        time("the engine from loaded parts", || {
            cw_engine::Engine::with_parts(cfg.clone(), parts.clone()).unwrap()
        });
    }
}

const RATE: u32 = 8000;

/// A window with a sound of its own and an earlier text; the folder is the caller's to remove.
fn quiet_window(name: &str) -> (PathBuf, Window) {
    let dir = cw_testkit::temp_dir().join(format!("cw-app-start-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let sound = Sound::new(vec![0.0; 80_000], 1.0);
    let mut w = Window::new(&dir, &sound, Workspace::Ragchew);
    w.app.test_text("OLDTEXT");
    (dir, w)
}

impl CwApp {
    /// Puts a decoded text in the window.
    fn test_text(&mut self, text: &str) {
        let (channel, freq_hz, time_s) = (1, 600.0, 0.0);
        self.apply_event(EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s,
        });
        for (i, token) in (cw_core::token::encode(text).unwrap().into_iter()).enumerate() {
            let ch = cw_core::decoder::DecodedChar::new(token, i as f64 * 0.1, 1.0);
            self.apply_event(EngineEvent::Char { channel, ch });
        }
    }

    fn has_old_text(&self) -> bool {
        let old = |c: &crate::state::ChannelView| {
            cw_core::decoder::chars_to_string(&c.chars).contains("OLDTEXT")
        };
        self.state.channels.iter().any(old)
    }
}

/// W4 and „nothing false”: while the engine is made the button is Stop, nothing is received and the old text stands; Stop leaves all as it was.
#[test]
fn a_start_on_its_way_receives_nothing_and_stop_gives_it_up() {
    let (dir, mut w) = quiet_window("way");
    w.app.start();
    assert!(w.app.starting() && !w.app.receiving() && w.app.has_old_text());
    let rx = crate::rxstate::rx_state(&w.app.rx_inputs());
    assert_eq!(rx, crate::rxstate::RxState::Stopped);
    w.app.toggle_run();
    assert!(!w.app.starting() && !w.app.receiving() && w.app.has_old_text());
    w.run(0.3);
    assert!(!w.app.receiving() && w.app.has_old_text() && w.app.ui_error.is_none());
    // the next one receives
    w.app.toggle_run();
    w.app.wait_for_start();
    assert!(w.app.receiving() && w.app.live_source() && !w.app.has_old_text());
    w.app.stop();
    std::fs::remove_dir_all(&dir).ok();
}

/// What was changed between the click and the engine reaches it.
#[test]
fn a_setting_changed_on_the_way_reaches_the_engine() {
    let (dir, mut w) = quiet_window("late");
    w.app.mode = ModeChoice::Single;
    w.app.freq_hz = 600.0;
    w.app.start();
    w.app.freq_hz = 725.0;
    w.app.wait_for_start();
    let t0 = Instant::now();
    let open = |a: &CwApp| {
        a.state
            .channels
            .iter()
            .any(|c| (c.freq_hz - 725.0).abs() < 1.0)
    };
    while !open(&w.app) && t0.elapsed() < Duration::from_secs(10) {
        w.run(0.05);
    }
    assert!(open(&w.app));
    w.app.stop();
    std::fs::remove_dir_all(&dir).ok();
}

/// A file that is dropped while another one plays: the first plays on until the second is there, and a Stop before that keeps the place and the path
/// of the first. A file that cannot be read stops nothing.
#[test]
fn a_file_on_its_way_leaves_the_one_that_plays() {
    let (dir, mut w) = quiet_window("file");
    let wav = |name: &str| {
        let path = dir.join(name);
        cw_sim::wav::write_wav_i16(&path, &vec![0.0; 80_000], 8000).unwrap();
        path
    };
    let (one, two) = (wav("one.wav"), wav("two.wav"));
    w.app.play_chosen_file(Some(one.clone()));
    assert!(w.app.starting() && !w.app.receiving() && w.app.has_old_text());
    w.app.wait_for_start();
    assert!(w.app.receiving() && !w.app.live_source());
    w.run(0.4);
    w.app.play_chosen_file(Some(two.clone()));
    assert!(w.app.receiving() && w.app.starting());
    w.app.toggle_run();
    assert!(!w.app.receiving() && !w.app.starting());
    let place = w.app.file_resume.clone().unwrap();
    assert!(place.path == one && place.frame > 0, "{place:?}");
    // Start goes on with the first
    w.app.toggle_run();
    w.app.wait_for_start();
    assert!(w.app.file_ctl.as_ref().unwrap().position_frames() >= place.frame);
    // one that cannot be read
    w.app.play_chosen_file(Some(dir.join("none.wav")));
    w.app.wait_for_start();
    assert!(w.app.receiving() && w.app.ui_error.take().is_some());
    w.app.stop();
    assert_eq!(w.app.file_resume.clone().unwrap().path, one);
    // the last of two that are dropped one after the other plays
    w.app.play_chosen_file(Some(one));
    w.app.play_chosen_file(Some(two.clone()));
    w.app.wait_for_start();
    assert_eq!(w.app.played_path, two.display().to_string());
    w.app.stop();
    std::fs::remove_dir_all(&dir).ok();
}

/// The file that plays ends while the next one is read: the next one is not given up with it.
#[test]
fn the_end_of_a_file_does_not_give_up_the_next_one() {
    let (dir, mut w) = quiet_window("end");
    let path = dir.join("short.wav");
    cw_sim::wav::write_wav_i16(&path, &vec![0.0; 1600], 8000).unwrap();
    w.app.play_chosen_file(Some(path.clone()));
    w.app.wait_for_start();
    let t0 = Instant::now();
    while (w.app.worker.as_ref()).is_some_and(|w| !w.is_finished()) {
        assert!(t0.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
    }
    w.app.play_chosen_file(Some(path));
    // the program looks at the end of the worker in a frame
    w.app.end_source();
    assert!(!w.app.receiving() && w.app.starting());
    w.app.wait_for_start();
    assert!(w.app.receiving());
    w.app.stop();
    std::fs::remove_dir_all(&dir).ok();
}
