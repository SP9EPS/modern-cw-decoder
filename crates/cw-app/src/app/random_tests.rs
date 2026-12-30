//! An operator who does anything at all (T67.51): random but repeatable clicks, drags, keys, typed text, files, window sizes and settings through
//! the whole frame of the program ([`eframe::App::ui`]), and a look after each one at what must never happen. The steps come from a seed; the
//! threads of the engine run in real time, so the same seed gives the same steps, not always the same moment of the sound.

use super::*;
use crate::workspace::Workspace;
use cw_core::rng::Rng;
use cw_sim::soak::{soak_piece, SoakSound};
use eframe::App as _;
use std::collections::BTreeMap;
use std::fmt::Write as _;

const RATE: u32 = 8000;

/// What the program hears after Start in place of the sound card: the same piece of sound again and again, `speed` times faster than real time.
#[derive(Clone)]
pub(crate) struct Sound {
    samples: Arc<Vec<f32>>,
    speed: f64,
}

impl Sound {
    /// `samples` at 8 kHz, `speed` times as fast as real time.
    pub(crate) fn new(samples: Vec<f32>, speed: f64) -> Sound {
        let samples = Arc::new(samples);
        Sound { samples, speed }
    }
}

struct Loop {
    sound: Sound,
    started: Option<Instant>,
    pos: usize,
}

impl cw_engine::AudioSource for Loop {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let started = *self.started.get_or_insert_with(Instant::now);
        let due = (started.elapsed().as_secs_f64() * self.sound.speed * f64::from(RATE)) as usize;
        let n = due.saturating_sub(self.pos).min(buf.len());
        let len = self.sound.samples.len();
        for (i, b) in buf[..n].iter_mut().enumerate() {
            *b = self.sound.samples[(self.pos + i) % len];
        }
        self.pos += n;
        n
    }
    fn is_finished(&self) -> bool {
        false
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

impl CwApp {
    /// [`CwApp::start`] with the sound of the test in place of the sound card; false when the test has none.
    pub(crate) fn start_test_sound(&mut self) -> bool {
        let Some(sound) = self.test_sound.clone() else {
            return false;
        };
        let source = Loop {
            sound,
            started: None,
            pos: 0,
        };
        self.make_engine(None, Box::new(source), RATE, "test".into());
        true
    }
}

#[derive(Debug)]
pub(crate) struct Dropped(pub(crate) PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// What an operator may type or paste.
const TEXTS: &[&str] = &[
    "",
    " ",
    "0",
    "-5",
    "600",
    "601.5",
    "7030",
    "7.030",
    "7030,5",
    "14025000",
    "1e9",
    "NaN",
    "inf",
    "99999999999999999999",
    "SP9ABC",
    "sp9abc/p",
    "K1ABC, DL1XYZ; g3xyz",
    "ąęśćż ŁÓDŹ",
    "Привет",
    "日本語テスト",
    "🙂",
    "\u{202e}abc",
    "a\tb\nc",
    "../..",
    "COM16",
    "127.0.0.1:1",
    "?",
    "0:03",
    "1:99",
    "12060",
    "65535",
    "65536",
];

/// A widget of the last frame.
#[derive(Clone)]
struct Seen {
    id: egui::Id,
    rect: egui::Rect,
    full: egui::Rect,
    drag: bool,
    name: String,
    role: String,
}

/// What a run found besides a panic: the first place of each, and how often.
type Faults = BTreeMap<String, (String, u32)>;

struct Operator {
    app: Option<CwApp>,
    ctx: egui::Context,
    rng: Rng,
    dir: PathBuf,
    files: Vec<PathBuf>,
    size: egui::Vec2,
    scale: f32,
    began: Instant,
    pointer: egui::Pos2,
    seen: Vec<Seen>,
    log: Vec<String>,
    seed: u64,
    step: usize,
    faults: Faults,
    /// The banners that were shown (to read them through).
    banners: BTreeMap<String, u32>,
    frames_ms: Vec<(f64, String)>,
    /// The texts of the last frame and what the system was told since the start.
    shown: String,
    told: usize,
    /// The memory after every 250 steps, MB.
    memory_mb: Vec<f64>,
    /// How many frames each state of the program was seen in.
    states: BTreeMap<String, u32>,
    cut: BTreeMap<u64, u32>,
    cut_texts: BTreeMap<String, u32>,
    /// The widgets that were clicked, and the seconds of sound that were decoded.
    clicked: std::collections::BTreeSet<String>,
    heard_s: f64,
    /// When the time of the stream last moved, and where it was.
    alive: (Instant, f64),
    /// Files and threads are looked at: a run that is alone in its process.
    alone: bool,
    /// The folder of a stand-in helper: the run is about the start of a receiver then (T44.38).
    helper: Option<PathBuf>,
    quiet_n1mm: std::net::UdpSocket,
}

impl Drop for Operator {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("seed {} step {}: the last steps", self.seed, self.step);
            let from = self.log.len().saturating_sub(25);
            for l in &self.log[from..] {
                eprintln!("  {l}");
            }
        }
    }
}

/// The names of the settings that differ.
fn differing(a: &Settings, b: &Settings) -> Vec<String> {
    let map = |s: &Settings| match serde_json::to_value(s) {
        Ok(serde_json::Value::Object(m)) => m,
        _ => Default::default(),
    };
    let (a, b) = (map(a), map(b));
    a.iter()
        .filter(|(k, v)| b.get(*k) != Some(v))
        .map(|(k, v)| {
            let mut t = format!(
                "{k}: {v} -> {}",
                b.get(k).unwrap_or(&serde_json::Value::Null)
            );
            if t.len() > 200 {
                t = format!("{k} (long)");
            }
            t
        })
        .collect()
}

fn texts(shape: &egui::Shape, f: &mut impl FnMut(&str)) {
    match shape {
        egui::Shape::Text(t) => f(t.galley.text()),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, f)),
        _ => {}
    }
}

/// The texts that their panel or the window cuts at the left or right side.
fn cut_texts(shape: &egui::Shape, clip: egui::Rect, out: &mut std::collections::BTreeSet<String>) {
    match shape {
        // (the letters and the numbers on the picture end where the picture ends)
        egui::Shape::Text(t)
            if t.angle == 0.0 && t.galley.text().chars().any(char::is_lowercase) =>
        {
            let r = t.visual_bounding_rect();
            let shown = r.top() < clip.bottom() && r.bottom() > clip.top();
            if shown && (r.right() > clip.right() + 3.0 || r.left() < clip.left() - 3.0) {
                let text: String = t.galley.text().chars().take(50).collect();
                out.insert(format!(
                    "{text:?} {:.0}..{:.0} in {:.0}..{:.0}",
                    r.left(),
                    r.right(),
                    clip.left(),
                    clip.right()
                ));
            }
        }
        egui::Shape::Vec(v) => v.iter().for_each(|s| cut_texts(s, clip, out)),
        _ => {}
    }
}

/// Files of every kind the program can be given, whole and broken.
fn make_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).unwrap();
    let p = |n: &str| dir.join(n);
    let calls = vec!["SP9ABC".into(), "DL1XYZ".into(), "K5ZD".into()];
    let talk = soak_piece(SoakSound::Contest, 3, &calls, 1, 20.0);
    cw_sim::wav::write_wav_i16(&p("contest.wav"), &talk, 8000).unwrap();
    cw_sim::wav::write_wav_i16(&p("short.wav"), &talk[..4000], 8000).unwrap();
    cw_sim::wav::write_wav_i16(&p("none.wav"), &[], 8000).unwrap();
    cw_sim::wav::write_wav_i16(&p("rate.wav"), &talk[..8000], 12345).unwrap();
    let up: Vec<f32> = talk.iter().flat_map(|x| [*x; 6]).collect();
    cw_sim::wav::write_wav_i16(&p("contest48.wav"), &up, 48000).unwrap();
    let whole = std::fs::read(p("contest.wav")).unwrap();
    std::fs::write(p("cut.wav"), &whole[..whole.len() / 2 + 1]).unwrap();
    std::fs::write(p("head.wav"), &whole[..30]).unwrap();
    std::fs::write(p("empty.wav"), b"").unwrap();
    std::fs::write(p("text.wav"), "not a wav file at all ".repeat(50)).unwrap();
    std::fs::write(p("notes.txt"), "hello").unwrap();
    for (name, center) in [("band.wav", Some(7_030_000.0)), ("nocentre.wav", None)] {
        let spec = cw_iq::iqfile::IqHeader {
            sample_rate: 48_000,
            format: cw_iq::iqfile::SampleFormat::S16,
            center_hz: center,
            start_unix: center.map(|_| 1_795_824_000.0),
        };
        let mut w = cw_iq::iqfile::IqWriter::create(&p(name), &spec, BTreeMap::new()).unwrap();
        // the sound of the stations beside the centre: only one side of it, which a real signal is not, but it has keying
        let iq: Vec<(f32, f32)> = up.iter().take(48_000 * 8).map(|x| (*x, 0.0)).collect();
        w.write(&iq).unwrap();
        w.finish().unwrap();
    }
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    all.sort();
    all.push(p("missing.wav"));
    all.push(dir.to_path_buf());
    all
}

/// A helper that answers after 0 to 3 s, as one that loads its drivers, and does not start one time in ten; one time in
/// five its receiver refuses to open, one time in ten it is lost after 6 s. `sim` is the program `cw-sdr-sim`.
/// Returns the folder it is in.
fn slow_helper(dir: &Path, sim: &str) -> PathBuf {
    let dir = dir.join("helper");
    std::fs::create_dir_all(&dir).unwrap();
    let script = format!(
        "#!/bin/sh\nn=$(od -An -N2 -tu2 /dev/urandom)\nn=$((n % 3000))\n[ $((n % 10)) -eq 0 ] && exit 1\n\
         sleep $((n / 1000)).$(printf %03d $((n % 1000)))\n\
         case $((n % 10)) in 1|2) exec '{sim}' --realtime --refuse ;; 3) exec timeout 6 '{sim}' --realtime ;; esac\n\
         exec '{sim}' --realtime\n"
    );
    let path = dir.join("cw-sdr-soapy");
    // written by another process, as in the tests of the search
    let done = std::process::Command::new("sh")
        .args(["-c", r#"printf '%s' "$1" > "$2" && chmod +x "$2""#, "sh"])
        .args([script.into(), path.into_os_string()])
        .status();
    assert!(done.unwrap().success());
    dir
}

impl Operator {
    fn new(seed: u64, settings: Option<&str>, alone: bool) -> Operator {
        let dir = cw_testkit::temp_dir().join(format!("random-{seed}"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        // the files are the same for every seed: made once for the whole program of the tests
        static FILES: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
        let place = format!("random-files-{}", std::process::id());
        let files = FILES
            .get_or_init(|| make_files(&cw_testkit::temp_dir().join(place)))
            .clone();
        if let Some(text) = settings {
            std::fs::write(dir.join("settings.json"), text).unwrap();
        }
        let sim = std::env::var("CW_RANDOM_HELPER").ok().filter(|_| alone);
        let helper = sim.map(|sim| slow_helper(&dir, &sim));
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.enable_accesskit();
        let mut o = Operator {
            app: None,
            ctx,
            rng: Rng::from_seed(seed),
            dir,
            files,
            size: egui::vec2(1366.0, 768.0),
            scale: 1.0,
            began: Instant::now(),
            pointer: egui::Pos2::ZERO,
            seen: Vec::new(),
            log: Vec::new(),
            seed,
            step: 0,
            faults: Faults::new(),
            banners: BTreeMap::new(),
            frames_ms: Vec::new(),
            states: BTreeMap::new(),
            shown: String::new(),
            told: 0,
            memory_mb: Vec::new(),
            cut: BTreeMap::new(),
            cut_texts: BTreeMap::new(),
            clicked: Default::default(),
            heard_s: 0.0,
            alive: (Instant::now(), 0.0),
            alone,
            helper,
            quiet_n1mm: std::net::UdpSocket::bind(("127.0.0.1", 0)).unwrap(),
        };
        o.open();
        o
    }

    fn app(&mut self) -> &mut CwApp {
        self.app.as_mut().expect("the program runs")
    }

    /// The program starts with the settings file of the run.
    fn open(&mut self) {
        let mut app = CwApp::open(self.dir.join("settings.json"));
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        app.cwd = root;
        app.refresh_models();
        app.refresh_contests();
        app.wide_cache = self.dir.join("wfcache");
        app.replay.dir = Some(self.dir.join("films"));
        app.sound_factory = |_| Err("no sound in the tests".into());
        if self.helper.is_some() {
            app.exe_dir.clone_from(&self.helper);
        }
        self.app = Some(app);
        self.new_sound();
        self.keep_inside();
    }

    fn new_sound(&mut self) {
        let kind = *self.rng.pick(&[
            SoakSound::Contest,
            SoakSound::Contest,
            SoakSound::Talk,
            SoakSound::Noise,
        ]);
        let stations = self.rng.int_range(1, 8) as usize;
        let speed = *self.rng.pick(&[1.0, 1.0, 3.0, 8.0]);
        let calls = vec![
            "SP9ABC".into(),
            "DL1XYZ".into(),
            "K5ZD".into(),
            "SP9XYZ".into(),
        ];
        let samples = Arc::new(soak_piece(kind, stations, &calls, self.seed, 60.0));
        self.say(format!(
            "sound {kind:?} of {stations}, {speed} times as fast"
        ));
        self.app().test_sound = Some(Sound { samples, speed });
    }

    fn say(&mut self, what: String) {
        let t = self.began.elapsed().as_secs_f64();
        let line = format!("{} [{t:.1}] {what}", self.step);
        if std::env::var_os("CW_RANDOM_LOG").is_some() {
            eprintln!("{line}");
        }
        self.log.push(line);
    }

    fn fault(&mut self, what: String) {
        let last = self.log.last().cloned().unwrap_or_default();
        let e = &self.app().extra;
        let (lang, area) = (e.language.clone(), e.workspace.clone());
        let place = format!(
            "seed {} {last} [{:.0}x{:.0} {lang} {area}]",
            self.seed, self.size.x, self.size.y
        );
        self.faults.entry(what).or_insert((place, 0)).1 += 1;
    }

    /// Nothing the operator chose may reach the outside of the test: no folder, no port of a program that may run, no sound device.
    fn keep_inside(&mut self) {
        let dir = self.dir.clone();
        let app = self.app();
        if !Path::new(&app.extra.session_dir).starts_with(&dir) {
            app.extra.session_dir = dir.join("sessions").display().to_string();
        }
        for a in [&mut app.extra.rig_addr, &mut app.extra.rig_flrig_addr] {
            if a.as_str() != "127.0.0.1:1" {
                *a = "127.0.0.1:1".into();
            }
        }
        app.extra.sdr.helper_path.clear();
        for d in [&mut app.extra.monitor_device, &mut app.extra.listen_device] {
            if d.is_none() {
                *d = Some("no device of the tests".into());
            }
        }
        // a run of its own has only the engine that hears the test
        let own = app.worker.is_some()
            && app.sdr.is_none()
            && app.file_ctl.is_none()
            && app.iq_file.is_none();
        app.test_live = own;
    }

    fn draw(&mut self, events: Vec<egui::Event>) {
        self.draw_with(events, Vec::new());
    }

    fn draw_with(&mut self, events: Vec<egui::Event>, dropped: Vec<PathBuf>) {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.began.elapsed().as_secs_f64()),
            events,
            ..Default::default()
        };
        input.dropped_files = (dropped.into_iter())
            .map(|p| Arc::new(Dropped(p)) as egui::DroppedFileHandle)
            .collect();
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), self.size);
        let info = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        info.native_pixels_per_point = Some(self.scale);
        info.inner_rect = Some(rect);
        info.outer_rect = Some(rect);
        info.monitor_size = Some(egui::vec2(2560.0, 1440.0));
        let mut frame = eframe::Frame::_new_kittest();
        let app = self.app.as_mut().expect("the program runs");
        let t0 = Instant::now();
        app.logic(&self.ctx, &mut frame);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
        let mut clash = Vec::new();
        let mut cut = std::collections::BTreeSet::new();
        self.shown.clear();
        self.told += out.platform_output.commands.len();
        self.told += (out.viewport_output.values())
            .map(|v| v.commands.len())
            .sum::<usize>();
        for n in (out.platform_output.accesskit_update.iter()).flat_map(|t| &t.nodes) {
            self.shown += &format!(
                "{:?}{:?}{:?};",
                n.1.toggled(),
                n.1.is_selected(),
                n.1.label()
            );
        }
        self.shown += &self.told.to_string();
        for s in &out.shapes {
            texts(&s.shape, &mut |t| self.shown.push_str(t));
            cut_texts(&s.shape, s.clip_rect, &mut cut);
            texts(&s.shape, &mut |t| {
                if t.starts_with('🔥') {
                    clash.push(t.lines().next().unwrap_or_default().to_string());
                }
            });
        }
        let _ = (self.ctx).tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        out.textures_delta.clear();
        let place = self.log.last().cloned().unwrap_or_default();
        self.frames_ms.push((ms, place));
        let mut counts = BTreeMap::new();
        for t in cut {
            let n = self.cut_texts.get(&t).copied().unwrap_or(0) + 1;
            if n == 4 {
                self.fault(format!("text cut at the side: {t}"));
            }
            counts.insert(t, n);
        }
        self.cut_texts = counts;
        for c in clash {
            self.fault(format!("two widgets with one id: {c}"));
        }
        for v in out.viewport_output.values() {
            for c in &v.commands {
                match c {
                    egui::ViewportCommand::InnerSize(s) => {
                        self.size = s.max(egui::vec2(480.0, 80.0));
                    }
                    egui::ViewportCommand::Close => self.fault("the window closes itself".into()),
                    _ => {}
                }
            }
        }
        self.widgets(out.platform_output.accesskit_update);
        self.keep_inside();
        self.look();
    }

    /// The widgets of the frame, and those that the window cuts off at the side.
    fn widgets(&mut self, tree: Option<egui::accesskit::TreeUpdate>) {
        let mut names: std::collections::HashMap<egui::accesskit::NodeId, (String, String)> =
            Default::default();
        for (id, n) in tree.iter().flat_map(|t| &t.nodes) {
            let name = n.label().or(n.value()).unwrap_or_default().to_string();
            names.insert(*id, (name, format!("{:?}", n.role())));
        }
        let mut seen: Vec<Seen> = self.ctx.viewport(|v| {
            (v.prev_pass.widgets.layers())
                .flat_map(|(_, list)| list)
                .filter(|w| w.enabled && w.visible && w.interact_rect.is_positive())
                .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
                .map(|w| Seen {
                    id: w.id,
                    rect: w.interact_rect,
                    full: w.rect,
                    drag: w.sense.senses_drag(),
                    name: String::new(),
                    role: String::new(),
                })
                .collect()
        });
        seen.sort_by(|a, b| {
            let key = |s: &Seen| (s.rect.min.y, s.rect.min.x, s.full.max.x, s.id.value());
            key(a).partial_cmp(&key(b)).unwrap()
        });
        for s in &mut seen {
            if let Some((name, role)) = names.get(&s.id.accesskit_id()) {
                (s.name, s.role) = (name.chars().take(40).collect(), role.clone());
            }
        }
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        let mut cut = BTreeMap::new();
        for s in (seen.iter()).filter(|s| !s.role.is_empty() && s.role != "Splitter") {
            let outside = s.full.right() > window.right() + 1.0 || s.full.left() < -1.0;
            let clipped = s.rect.width() < s.full.width() - 3.0;
            if outside || clipped {
                let n = self.cut.get(&s.id.value()).copied().unwrap_or(0) + 1;
                cut.insert(s.id.value(), n);
                // (a frame or two is the time a layout needs to settle)
                if n == 4 {
                    let how = if outside {
                        "outside the window"
                    } else {
                        "cut at the side"
                    };
                    if s.role == "Window" {
                        let at = format!("its window \"{}\" stands at {:?}", s.name, s.full);
                        self.say(at);
                    }
                    self.fault(format!("{how}: {} \"{}\"", s.role, s.name));
                }
            }
        }
        self.cut = cut;
        self.seen = seen;
    }

    /// What must hold after every frame.
    fn look(&mut self) {
        let app = self.app();
        let banners: Vec<String> = app
            .visible_errors()
            .iter()
            .map(|e| e.text.clone())
            .collect();
        let running = app.worker.is_some();
        let paused = app.file_ctl.as_ref().is_some_and(|c| c.is_paused());
        let now = app.state.stream_time_s;
        let stuck =
            !running && !app.receiving() && (app.capture.is_some() || app.session.is_some());
        let left = !app.receiving() && (app.monitor.is_some() || app.sdr.is_some());
        let on = app.receiving();
        // (a file is read while the source before it goes on)
        let both = on && (app.opening.is_some() || app.making.is_some());
        let second = (app.state.channels.iter()).any(|c| c.revisions.iter().any(|r| r.second));
        let mut states = vec![format!("{} {:?}", app.extra.workspace, app.mode)];
        for (name, here) in [
            ("receiving", on),
            ("a receiver is being opened", app.opening.is_some()),
            ("an engine is being made", app.making.is_some()),
            ("a file is being read", app.reading.is_some()),
            ("RTTY", on && app.extra.rtty_enabled),
            ("receiver", on && app.sdr.is_some()),
            ("a text of the second opinion", second),
            ("band", app.band.is_some()),
            ("IQ file", app.iq_file.is_some()),
            ("WAV file", app.file_ctl.is_some()),
            (
                "bar",
                app.window_mode == crate::compact::WindowMode::Compact,
            ),
            ("settings open", app.settings_open),
            ("tutorial", app.tutorial.is_some()),
        ] {
            if here {
                states.push(name.into());
            }
        }
        for b in banners {
            *self.banners.entry(b).or_default() += 1;
        }
        for s in states {
            *self.states.entry(s).or_default() += 1;
        }
        let zoom = self.ctx.zoom_factor();
        if (zoom - 1.0).abs() > 1e-3 {
            self.fault("the whole window is zoomed by a key of egui".into());
            self.ctx.set_zoom_factor(1.0);
        }
        if both {
            self.fault("a receiver is being opened while another source runs".into());
        }
        if stuck || left {
            self.fault("something of the session is left after its end".into());
        }
        self.heard_s += (now - self.alive.1).clamp(0.0, 5.0);
        if !running || paused || (now - self.alive.1).abs() > 1e-9 {
            self.alive = (Instant::now(), now);
        } else if self.alive.0.elapsed() > Duration::from_secs(10) {
            self.alive.0 = Instant::now();
            self.fault("the stream stands still for 10 s".into());
        }
    }

    /// The memory of the program, MB.
    fn memory() -> f64 {
        let text = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let pages = text.split(' ').nth(1).and_then(|x| x.parse::<f64>().ok());
        pages.unwrap_or(0.0) * 4096.0 / 1e6
    }

    /// The settings, the texts and the state of the controls of the last frame.
    fn whole(&mut self) -> String {
        let set = serde_json::to_string(&self.app().current_settings()).unwrap_or_default();
        format!("{set}{}", self.shown)
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            std::thread::sleep(Duration::from_millis(10));
            self.draw(Vec::new());
        }
    }

    fn wait(&mut self, ms: u64) {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(ms) {
            self.draw(Vec::new());
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn place(&mut self) -> egui::Pos2 {
        egui::pos2(
            self.rng.range(0.0, f64::from(self.size.x)) as f32,
            self.rng.range(0.0, f64::from(self.size.y)) as f32,
        )
    }

    fn modifiers(&mut self) -> egui::Modifiers {
        use egui::Modifiers as M;
        *self.rng.pick(&[
            M::NONE,
            M::NONE,
            M::NONE,
            M::COMMAND | M::CTRL,
            M::COMMAND | M::CTRL,
            M::SHIFT,
            M::ALT,
            M::COMMAND | M::CTRL | M::SHIFT,
        ])
    }

    fn some_widget(&mut self, keep: impl Fn(&Seen) -> bool) -> Option<Seen> {
        let list: Vec<Seen> = self.seen.iter().filter(|s| keep(s)).cloned().collect();
        (!list.is_empty()).then(|| self.rng.pick(&list).clone())
    }

    fn button(&self, b: egui::PointerButton, pressed: bool, m: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos: self.pointer,
            button: b,
            pressed,
            modifiers: m,
        }
    }

    fn click(&mut self, at: egui::Pos2, times: usize, b: egui::PointerButton, m: egui::Modifiers) {
        self.pointer = at;
        self.draw(vec![egui::Event::PointerMoved(at)]);
        for _ in 0..times {
            let (down, up) = (self.button(b, true, m), self.button(b, false, m));
            if self.rng.bool(0.3) {
                self.draw(vec![down, up]);
            } else {
                self.draw(vec![down]);
                self.draw(vec![up]);
            }
        }
    }

    fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        let e = |pressed, repeat| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers,
        };
        let held = self.rng.bool(0.1);
        self.draw(vec![e(true, false)]);
        for _ in 0..if held { 6 } else { 0 } {
            self.draw(vec![e(true, true)]);
        }
        self.draw(vec![e(false, false)]);
    }

    fn text(&mut self) -> String {
        if self.rng.bool(0.03) {
            return "LONG TEXT ".repeat(600);
        }
        self.rng.pick(TEXTS).to_string()
    }

    /// One random act and the frames after it.
    fn act(&mut self) {
        use egui::{Key, Modifiers, PointerButton as B};
        self.step += 1;
        let before = self.app().state.stream_time_s;
        let was_running = self.app().receiving() || self.app().starting();
        // (an operator receives most of the time)
        let start = !was_running && self.rng.bool(0.25);
        let kind = self.rng.choose_weighted(if self.helper.is_some() {
            &[
                20.0, 2.0, 2.0, 1.0, 3.0, 1.0, 3.0, 1.0, 6.0, 1.0, 20.0, 12.0, 14.0, 2.0, 2.0, 4.0,
                0.5, 8.0,
            ]
        } else {
            &[
                36.0, 5.0, 10.0, 5.0, 14.0, 4.0, 9.0, 4.0, 4.0, 3.0, 5.0, 2.0, 8.0, 1.0, 2.0, 0.7,
                1.5, 0.0,
            ]
        });
        match if start { 10 } else { kind } {
            0 => {
                if let Some(w) = self.some_widget(|_| true) {
                    let b = *self.rng.pick(&[
                        B::Primary,
                        B::Primary,
                        B::Primary,
                        B::Primary,
                        B::Secondary,
                    ]);
                    let n = *self.rng.pick(&[1, 1, 1, 1, 2, 3]);
                    let m = if self.rng.bool(0.1) {
                        self.modifiers()
                    } else {
                        Modifiers::NONE
                    };
                    let (x, y) = (
                        self.rng.range(0.1, 0.9) as f32,
                        self.rng.range(0.1, 0.9) as f32,
                    );
                    let at = w.rect.min + egui::vec2(x, y) * w.rect.size();
                    self.say(format!(
                        "click {n} {b:?} on {} \"{}\" at {at:?}",
                        w.role, w.name
                    ));
                    self.clicked.insert(format!("{} {}", w.role, w.name));
                    self.click(at, n, b, m);
                }
            }
            1 => {
                let at = self.place();
                let n = self.rng.int_range(1, 2) as usize;
                self.say(format!("click {n} on the place {at:?}"));
                self.click(at, n, B::Primary, Modifiers::NONE);
            }
            2 => {
                let from = match self.some_widget(|s| s.drag) {
                    Some(w) if self.rng.bool(0.8) => w.rect.center(),
                    _ => self.place(),
                };
                let mut to = self.place();
                if self.rng.bool(0.15) {
                    to += egui::vec2(3000.0, -500.0);
                }
                let m = self.modifiers();
                self.say(format!("drag from {from:?} to {to:?} with {m:?}"));
                self.pointer = from;
                self.draw(vec![egui::Event::PointerMoved(from)]);
                self.draw(vec![self.button(B::Primary, true, m)]);
                let n = self.rng.int_range(2, 8);
                for i in 1..=n {
                    self.pointer = from + (to - from) * (i as f32 / n as f32);
                    self.draw(vec![egui::Event::PointerMoved(self.pointer)]);
                }
                if self.rng.bool(0.1) {
                    self.draw(vec![egui::Event::PointerGone]);
                }
                self.draw(vec![self.button(B::Primary, false, m)]);
            }
            3 => {
                self.pointer = self.place();
                let m = self.modifiers();
                let d = *self.rng.pick(&[1.0, -1.0, 3.0, -3.0, 40.0, -40.0]);
                let delta = if self.rng.bool(0.8) {
                    egui::vec2(0.0, d)
                } else {
                    egui::vec2(d, 0.0)
                };
                self.say(format!("wheel {delta:?} at {:?} with {m:?}", self.pointer));
                self.draw(vec![
                    egui::Event::PointerMoved(self.pointer),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers: m,
                    },
                ]);
                self.frames(3);
            }
            4 => {
                let key = if self.rng.bool(0.8) {
                    *self.rng.pick(&crate::shortcuts::KEYS)
                } else {
                    *self.rng.pick(&[
                        Key::Escape,
                        Key::ArrowUp,
                        Key::ArrowDown,
                        Key::Home,
                        Key::PageUp,
                        Key::Delete,
                        Key::Num0,
                        Key::A,
                        Key::V,
                        Key::F5,
                    ])
                };
                let m = self.modifiers();
                self.say(format!("key {key:?} with {m:?}"));
                self.key(key, m);
            }
            5 => {
                let n = self.rng.int_range(1, 15);
                let back = self.rng.bool(0.3);
                let last =
                    *self
                        .rng
                        .pick(&[Key::Enter, Key::Space, Key::ArrowDown, Key::ArrowRight]);
                self.say(format!("Tab {n} times (back: {back}), then {last:?}"));
                for _ in 0..n {
                    self.key(
                        Key::Tab,
                        if back {
                            Modifiers::SHIFT
                        } else {
                            Modifiers::NONE
                        },
                    );
                }
                self.key(last, Modifiers::NONE);
            }
            6 => {
                let field = |s: &Seen| s.role.contains("Text") || s.role.contains("Spin");
                let text = self.text();
                let short: String = text.chars().take(20).collect();
                if let Some(w) = self.some_widget(field) {
                    self.say(format!("type {short:?} into {} \"{}\"", w.role, w.name));
                    self.click(w.rect.center(), 1, B::Primary, Modifiers::NONE);
                    self.key(Key::A, Modifiers::COMMAND | Modifiers::CTRL);
                } else {
                    self.say(format!("type {short:?}"));
                }
                if self.rng.bool(0.3) {
                    self.draw(vec![egui::Event::Paste(text)]);
                } else {
                    self.draw(vec![egui::Event::Text(text)]);
                }
                match self.rng.int_range(0, 3) {
                    0 => self.key(Key::Enter, Modifiers::NONE),
                    1 => self.key(Key::Tab, Modifiers::NONE),
                    2 => self.key(Key::Escape, Modifiers::NONE),
                    _ => {}
                }
            }
            7 => {
                let compact = self.app().window_mode == crate::compact::WindowMode::Compact;
                self.size = if compact {
                    egui::vec2(
                        self.rng.range(480.0, 1600.0) as f32,
                        self.rng.range(80.0, 300.0) as f32,
                    )
                } else {
                    let (w, h) = *self.rng.pick(&[
                        (640.0, 360.0),
                        (800.0, 600.0),
                        (1024.0, 600.0),
                        (1366.0, 768.0),
                        (1920.0, 1080.0),
                        (2560.0, 1440.0),
                        (0.0, 0.0),
                    ]);
                    if w == 0.0 {
                        let (w, h) = (self.rng.range(640.0, 2560.0), self.rng.range(360.0, 1440.0));
                        egui::vec2(w as f32, h as f32)
                    } else {
                        egui::vec2(w, h)
                    }
                };
                self.scale = *self.rng.pick(&[1.0, 1.0, 1.25, 1.5, 2.0]);
                self.say(format!("window {:?} at {}", self.size, self.scale));
                self.frames(3);
            }
            8 => {
                let n = *self.rng.pick(&[1, 1, 1, 2, 3]);
                let list: Vec<PathBuf> =
                    (0..n).map(|_| self.rng.pick(&self.files).clone()).collect();
                let names: Vec<_> = list.iter().filter_map(|p| p.file_name()).collect();
                self.say(format!("drop {names:?}"));
                self.draw_with(Vec::new(), list);
            }
            9 => {
                let all = crate::strings::Lang::ALL;
                let lang = self.rng.pick(&all).code();
                self.say(format!("language {lang}"));
                self.app().extra.language = lang.into();
            }
            10 => {
                self.say("Start or Stop".into());
                self.key(
                    Key::Enter,
                    Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT,
                );
            }
            11 => {
                let often = if self.helper.is_some() { 0.9 } else { 0.6 };
                let (on, band) = (self.rng.bool(often), self.rng.bool(0.5));
                let helper = self.helper.is_some() && self.rng.bool(0.8);
                self.say(format!(
                    "receiver: {on}, whole band: {band}, helper: {helper}"
                ));
                let sdr = &mut self.app().extra.sdr;
                sdr.use_sdr = on;
                sdr.device = if helper {
                    crate::sdr::HELPER
                } else {
                    crate::sdr::DEMO
                }
                .into();
                sdr.mode = if band {
                    crate::sdr::MODE_BAND
                } else {
                    crate::sdr::MODE_RECEIVER
                }
                .into();
            }
            12 => {
                let ms = self.rng.int_range(100, 1500) as u64;
                self.say(format!("wait {ms} ms"));
                self.wait(ms);
            }
            13 => {
                self.say("the window is hidden for a while".into());
                let ctx = self.ctx.clone();
                for _ in 0..10 {
                    self.app().drain_while_hidden(&ctx);
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            14 => {
                let theme = *self.rng.pick(&["dark", "light", "system", "contrast"]);
                let w = *self.rng.pick(&Workspace::ALL);
                self.say(format!("theme {theme}, area {w:?}"));
                self.app().extra.theme = theme.into();
                self.app().switch_workspace(w);
            }
            15 => self.restart(),
            17 => {
                self.say("the settings of the receiver".into());
                let app = self.app();
                app.settings_open = !app.settings_open;
                app.settings_tab = crate::settings_ui::SettingsTab::Sdr;
            }
            _ => self.packet(),
        }
        self.frames(2);
        let app = self.app();
        let fresh = !was_running && app.receiving() && app.state.stream_time_s < before;
        if fresh && app.state.stream_time_s < 0.5 && !app.state.text_is_empty() {
            self.fault("text in a session that has just begun".into());
        }
        if self.step.is_multiple_of(4) {
            self.nothing_moves_by_itself();
        }
        if self.step.is_multiple_of(250) {
            self.memory_mb.push(Self::memory().round());
        }
        if self.step.is_multiple_of(20) {
            self.file_is_the_window();
        }
    }

    /// A packet of N1MM, good or cut.
    fn packet(&mut self) {
        let f = self.rng.int_range(702_000, 703_500);
        let text = format!(
            "<?xml version=\"1.0\"?><RadioInfo><app>N1MM</app><StationName>X</StationName><RadioNr>1</RadioNr><Freq>{f}</Freq><TXFreq>{f}</TXFreq>\
             <Mode>CW</Mode><OpCall>SP9XYZ</OpCall><IsRunning>False</IsRunning><FocusEntry>1</FocusEntry><ActiveRadioNr>1</ActiveRadioNr></RadioInfo>"
        );
        let cut = if self.rng.bool(0.2) {
            text.len() / 2
        } else {
            text.len()
        };
        let port = self.app().extra.n1mm_port;
        self.say(format!("a packet of N1MM on {f}, {cut} bytes, to {port}"));
        if self.quiet_n1mm.connect(("127.0.0.1", port)).is_ok() {
            self.quiet_n1mm.send(&text.as_bytes()[..cut]).ok();
        }
    }

    /// With no hand on the controls the settings stay as they are.
    fn nothing_moves_by_itself(&mut self) {
        if self.app().n1mm.is_some() || self.app().rig.is_some() {
            return;
        }
        self.frames(1);
        let a = self.app().current_settings();
        self.frames(4);
        let b = self.app().current_settings();
        if differing(&a, &b).iter().any(|d| d.contains("side_px")) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                ..Default::default()
            };
            let mut frame = eframe::Frame::_new_kittest();
            let app = self.app.as_mut().unwrap();
            let mut out = self.ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
            out.textures_delta.clear();
            println!("PROBE side {} size {}", app.extra.side_px, self.size);
            let x = self.size.x - app.extra.side_px;
            let mut ws: Vec<_> = self.ctx.viewport(|v| {
                v.prev_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, l)| l.iter().copied())
                    .collect()
            });
            ws.retain(|w| w.rect.left() > x - 30.0);
            ws.sort_by(|a, b| b.rect.right().total_cmp(&a.rect.right()));
            for w in ws.iter().take(25) {
                println!(
                    "PROBE w {:.1}..{:.1} y {:.1}..{:.1}",
                    w.rect.left(),
                    w.rect.right(),
                    w.rect.top(),
                    w.rect.bottom()
                );
            }
            fn walk(s: &egui::Shape, x: f32) {
                match s {
                    egui::Shape::Text(t) if t.pos.x > x => {
                        let r = t.visual_bounding_rect();
                        println!(
                            "PROBE t {:.1}..{:.1} y {:.1} {:?}",
                            r.left(),
                            r.right(),
                            r.top(),
                            t.galley.text()
                        );
                    }
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, x)),
                    _ => {}
                }
            }
            out.shapes.iter().for_each(|s| walk(&s.shape, x));
        }
        for d in differing(&a, &b) {
            self.fault(format!("changes by itself: {d}"));
        }
    }

    /// The file has what the window has, and the next start reads the same out of it.
    fn file_is_the_window(&mut self) {
        let app = self.app();
        if app.current_settings() != app.last_saved {
            return;
        }
        let mut want = app.last_saved.clone();
        want.sync_workspace_store();
        let path = app.settings_path.clone();
        if !path.exists() {
            return;
        }
        let (got, problem) = Settings::load_checked(&path);
        if let Some(p) = problem {
            self.fault(format!("the settings file cannot be read: {p}"));
        }
        for d in differing(&want, &got) {
            self.fault(format!("another value after the next start: {d}"));
        }
    }

    /// The program is closed and started again.
    fn restart(&mut self) {
        self.say("the program is closed and started again".into());
        let mut app = self.app.take().expect("the program runs");
        let mut want = app.current_settings();
        let first_run = app.tutorial.as_ref().is_some_and(|t| t.first_run);
        app.on_exit();
        want.window = app.extra.window;
        want.compact_window = app.extra.compact_window;
        want.sync_workspace_store();
        let held = app.settings_held;
        drop(app);
        self.open();
        let got = self.app().extra.clone();
        if !first_run && !held {
            for d in differing(&want, &got) {
                self.fault(format!("another value after the program was closed: {d}"));
            }
        }
        self.size = self.size.max(egui::vec2(640.0, 360.0));
    }

    /// The end of a run: Stop, and nothing of the session is left.
    fn finish(&mut self) {
        self.say("the end".into());
        if self.app().receiving() || self.app().starting() {
            self.app().toggle_run();
        }
        self.frames(3);
        if self.app().receiving() || self.app().starting() {
            self.fault("Stop does not stop".into());
        }
        if self.alone {
            self.app().extra.sdr.ears = false;
            // (the server of the spots stands while its switch is on, with a session or without: SPEC, T41.4c)
            self.app().extra.spots_enabled = false;
            self.frames(2);
            let t0 = Instant::now();
            let mut left = threads();
            while !left.is_empty() && t0.elapsed() < Duration::from_secs(20) {
                self.wait(100);
                left = threads();
            }
            if !left.is_empty() {
                self.fault(format!("threads after Stop: {left:?}"));
            }
        }
    }

    /// The table of a run.
    fn report(&self) -> String {
        let mut out = String::new();
        let mut ms: Vec<f64> = self.frames_ms.iter().map(|x| x.0).collect();
        ms.sort_by(f64::total_cmp);
        let at = |q: f64| ms[((ms.len() - 1) as f64 * q) as usize];
        let worst = self.frames_ms.iter().max_by(|a, b| a.0.total_cmp(&b.0));
        let _ = writeln!(
            out,
            "RUN seed {} steps {} seconds {:.0} heard {:.0} s clicked {} frames {} median {:.1} ms 99% {:.1} ms most {:.1} ms at {}",
            self.seed,
            self.step,
            self.began.elapsed().as_secs_f64(),
            self.heard_s,
            self.clicked.len(),
            ms.len(),
            at(0.5),
            at(0.99),
            at(1.0),
            worst.map_or("", |w| &w.1)
        );
        for (what, (place, n)) in &self.faults {
            let _ = writeln!(out, "FAULT {what} | {n} times | {place}");
        }
        let _ = writeln!(out, "MEMORY {:?} MB", self.memory_mb);
        for (ms, place) in self.frames_ms.iter().filter(|f| f.0 > 50.0) {
            let _ = writeln!(out, "SLOW {ms:.0} ms at {place}");
        }
        for (what, n) in &self.states {
            let _ = writeln!(out, "STATE {what} | {n} frames");
        }
        for (b, n) in &self.banners {
            let _ = writeln!(out, "BANNER {b} | {n} frames");
        }
        out
    }
}

/// Runs `f` with a language of this thread alone: the operator changes it, and the other tests run at the same time.
fn in_own_language(f: impl FnOnce()) {
    crate::strings::with_lang(crate::strings::Lang::En, f);
}

/// The threads that belong to a session, by name.
fn threads() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut all: Vec<String> = dir
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
        .map(|n| n.trim().to_string())
        .filter(|n| {
            ["cw-", "band", "ears", "iq-", "second", "wide", "sdr"]
                .iter()
                .any(|p| n.starts_with(p))
        })
        .collect();
    all.sort();
    all
}

/// The long run: `CW_RANDOM="FIRST_SEED SEEDS STEPS"`; `CW_RANDOM_START` is a settings file to start with (`none`: the first start of all),
/// `CW_RANDOM_LOG=1` prints every step, `CW_RANDOM_HELPER=target/debug/cw-sdr-sim` (a whole path) makes the run about the start of a receiver
/// behind a slow helper.
#[test]
#[ignore = "minutes to hours of random use (T67.51): prints what it found, run with --ignored --nocapture"]
fn a_random_operator_for_long() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let what = std::env::var("CW_RANDOM").unwrap_or("1 3 200".into());
    let n: Vec<u64> = what
        .split_whitespace()
        .map(|x| x.parse().unwrap())
        .collect();
    let start = match std::env::var("CW_RANDOM_START") {
        Ok(f) if f != "none" => Some(std::fs::read_to_string(f).unwrap()),
        _ => None,
    };
    for seed in n[0]..n[0] + n[1] {
        crate::wavpicker::TEST_ANSWER.set(Some(None));
        let mut o = Operator::new(seed, start.as_deref(), true);
        for i in 0..n[2] {
            let file = o.rng.pick(&o.files.clone()).clone();
            crate::wavpicker::TEST_ANSWER.set(Some((i % 3 > 0).then_some(file)));
            o.act();
        }
        o.finish();
        println!("{}", o.report());
    }
}

/// The words "no station yet" in one line made the side column of the Learn area wider than the window: the switches in it were outside.
#[test]
fn the_learn_column_stays_in_the_window_in_the_longest_languages() {
    in_own_language(|| {
        for lang in ["de", "pt", "nl", "es"] {
            let mut o = Operator::new(1, Some("{}"), false);
            o.size = egui::vec2(1200.0, 700.0);
            o.app().extra.language = lang.into();
            o.app().switch_workspace(Workspace::Learn);
            o.frames(6);
            assert!(o.faults.is_empty(), "{}", o.report());
        }
    });
}

/// A station that is hard to read in a folded card of the column of the Learn area: its line takes the lines it needs, not more width.
#[test]
fn a_station_that_is_hard_to_read_does_not_widen_the_learn_column() {
    use cw_lang::station_grade::{assess, Limits, Station};
    let limits = Limits::default();
    let verdict = assess(&limits, Some(48.0), Some(2.0));
    let station = Station {
        channel: 1,
        freq_hz: 600.0,
        wpm: Some(48.0),
        snr_db: Some(2.0),
        grade: verdict.grade,
        verdict,
        read_wpm: Some(48.0),
        read_snr_db: Some(2.0),
    };
    let theme = crate::theme::Theme::dark();
    let mut wide = Vec::new();
    for lang in crate::strings::Lang::ALL {
        crate::strings::with_lang(lang, || {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let room = crate::learn_ui::SIDE_W - 46.0;
                ui.set_max_width(room);
                let one = std::slice::from_ref(&station);
                crate::learn_ui::show_stations_folded(ui, one, &limits, Some(1), &theme);
                if ui.min_rect().width() > room + 1.0 {
                    wide.push(format!("{lang:?}: {}", ui.min_rect().width()));
                }
            });
            out.textures_delta.clear();
        });
    }
    assert!(wide.is_empty(), "{wide:#?}");
}

/// A note of many words was written in one line of the status bar, as wide as it is.
#[test]
fn the_status_bar_repeats_only_the_start_of_a_long_note() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        let note = "A LONG NOTE\nOF MANY LINES ".repeat(200);
        o.app().copied = Some((note, Instant::now()));
        o.frames(6);
        assert!(o.shown.contains("A LONG NOTE OF MANY"), "{}", o.shown);
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// The bar of two rows with the state of the TNC port, at its least width.
#[test]
fn the_port_of_the_logger_does_not_push_the_buttons_out_of_the_bar() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.app().extra.tnc_port = "COM16".into();
        o.app().start();
        for lang in ["ja", "uk", "cs", "de"] {
            for width in [480.0, 576.0] {
                let ctx = o.ctx.clone();
                let app = o.app();
                app.extra.language = lang.into();
                app.extra.my_call = "SP9XYZ/P".into();
                if app.window_mode == crate::compact::WindowMode::Full {
                    app.set_window_mode(&ctx, crate::compact::WindowMode::Compact);
                }
                o.frames(2);
                o.size = egui::vec2(width, 104.0);
                o.frames(6);
            }
        }
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// A height of the waterfall that a low window has no room for was written over with the room there was.
#[test]
fn a_low_window_does_not_change_the_height_of_the_waterfall() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        for (orient, area) in [
            ("horizontal", Workspace::Contest),
            ("vertical", Workspace::Ragchew),
        ] {
            o.app().switch_workspace(area);
            o.app().extra.wf_orient = orient.into();
            // (egui keeps the height it has drawn once)
            o.ctx.memory_mut(|m| m.data.clear());
            o.app().extra.waterfall_px = 380.0;
            o.app().extra.waterfall_px_h = Some(380.0);
            for size in [[1366.0, 768.0], [640.0, 360.0], [1366.0, 768.0]] {
                o.size = size.into();
                o.frames(4);
                let now = o.app().extra.panel_px();
                assert!((now - 380.0).abs() < 0.5, "{orient} {size:?}: {now}");
            }
        }
    });
}

/// The word of an overload hangs under the level meter, which stands at the right edge of a narrow window.
#[test]
fn the_word_of_an_overload_stays_in_a_narrow_window() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.size = egui::vec2(640.0, 360.0);
        o.app().start();
        for _ in 0..200 {
            o.frames(1);
            if o.app().state.stream_time_s > 0.0 {
                break;
            }
        }
        for lang in crate::strings::Lang::ALL {
            o.app().extra.language = lang.code().into();
            o.app().state.overload_until_s = 1e9;
            o.frames(6);
            let word = crate::strings::s().overload;
            assert!(o.shown.contains(word), "{lang:?}: no {word}");
        }
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// The window with the settings of the waterfall keeps its top right corner: pulled wider at the left side of the screen it went out of it.
#[test]
fn the_settings_of_the_waterfall_stay_in_the_window_when_pulled_wider() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.app()
            .change(crate::settings_ui::Setting::WfPanelOpen(true));
        o.frames(6);
        let place = |o: &Operator| -> egui::Rect {
            let w = o.seen.iter().find(|w| w.role == "Window");
            w.expect("the window is there").full
        };
        let pull = |o: &mut Operator, from: egui::Pos2, to: egui::Pos2| {
            let b = egui::PointerButton::Primary;
            o.pointer = from;
            o.draw(vec![egui::Event::PointerMoved(from)]);
            let press = o.button(b, true, egui::Modifiers::NONE);
            o.draw(vec![press]);
            for i in 1..=5 {
                o.pointer = from + (to - from) * (i as f32 / 5.0);
                o.draw(vec![egui::Event::PointerMoved(o.pointer)]);
            }
            let release = o.button(b, false, egui::Modifiers::NONE);
            o.draw(vec![release]);
            o.frames(6);
        };
        let at = place(&o);
        let title = at.left_top() + egui::vec2(40.0, 12.0);
        pull(&mut o, title, egui::pos2(60.0, 100.0));
        let at = place(&o);
        assert!(at.left() < 50.0, "not moved: {at:?}");
        let edge = at.right_center();
        pull(&mut o, edge, edge + egui::vec2(500.0, 0.0));
        let wide = place(&o);
        assert!(wide.width() > at.width() + 100.0, "not pulled: {wide:?}");
        assert!(o.faults.is_empty(), "{wide:?} {}", o.report());
    });
}

/// Dragged past a side of the window, or its left edge pulled over the right one, the window with the settings of the waterfall is held at the side.
#[test]
fn the_settings_of_the_waterfall_are_held_at_the_side() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.app().extra.language = "ru".into();
        o.size = egui::vec2(640.0, 360.0);
        let open = crate::settings_ui::Setting::WfPanelOpen(true);
        o.app().change(open);
        o.frames(6);
        for (title, by) in [
            (true, -400.0),
            (true, 440.0),
            (true, -900.0),
            (true, 200.0),
            (false, 440.0),
            (false, -300.0),
        ] {
            let w = o.seen.iter().find(|w| w.role == "Window");
            let at = w.expect("the window is there").full;
            let from = match title {
                true => at.left_top() + egui::vec2(60.0, 12.0),
                false => at.left_center(),
            };
            let b = egui::PointerButton::Primary;
            o.pointer = from;
            o.draw(vec![egui::Event::PointerMoved(from)]);
            let press = o.button(b, true, egui::Modifiers::NONE);
            o.draw(vec![press]);
            for i in 1..=8 {
                o.pointer = from + egui::vec2(by * i as f32 / 8.0, 0.0);
                o.draw(vec![egui::Event::PointerMoved(o.pointer)]);
                let w = o.seen.iter().find(|w| w.role == "Window");
                let at = w.expect("the window is there").full;
                assert!(at.right() <= 641.0, "{by} {i}: {at:?}");
            }
            let release = o.button(b, false, egui::Modifiers::NONE);
            o.draw(vec![release]);
            o.frames(6);
            let w = o.seen.iter().find(|w| w.role == "Window");
            let at = w.expect("the window is there").full;
            assert!(at.left() >= -1.0 && at.right() <= 641.0, "{by}: {at:?}");
        }
    });
}

/// The row with the buttons of the notes made a side panel of the least width wider, and the settings kept that; while dragged the button for a
/// new contact stood outside.
#[test]
fn the_buttons_of_the_notes_leave_the_narrowest_side_panel_alone() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{\"side_px\": 200.0}"), false);
        o.app().switch_workspace(Workspace::Ragchew);
        o.size = egui::vec2(1466.0, 826.0);
        for lang in crate::strings::Lang::ALL {
            o.app().extra.language = lang.code().into();
            o.frames(6);
            let new = crate::strings::s().notes_new;
            assert!(o.seen.iter().any(|w| w.name == new), "{lang:?}: no {new}");
            let px = o.app().extra.side_px;
            assert!((px - 200.0).abs() < 0.5, "{lang:?}: {px}");
        }
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// The reason why the port of the logger does not open made the dialog of the settings wider than a small window: its tabs stood outside.
#[test]
fn a_port_that_does_not_open_keeps_the_settings_in_the_window() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.size = egui::vec2(640.0, 360.0);
        o.app().settings_open = true;
        o.app().settings_tab = crate::settings_ui::SettingsTab::N1mm;
        o.app().extra.tnc_port = "a port that is not on this computer".into();
        o.app().test_sound = Some(Sound {
            samples: Arc::new(vec![0.0; 48_000]),
            speed: 1.0,
        });
        o.app().start();
        o.wait(300);
        for lang in crate::strings::Lang::ALL {
            o.app().extra.language = lang.code().into();
            o.frames(6);
        }
        let state = o.app().tnc_state();
        assert!(matches!(state, crate::tnc::TncState::Error(_)), "{state:?}");
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// The line with the keys made the panel of the Magic selection wider than its width.
#[test]
fn the_panel_of_the_magic_selection_keeps_its_width() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.app().magnify.open = true;
        for lang in crate::strings::Lang::ALL {
            for width in [640.0, 1024.0] {
                o.size = egui::vec2(width, 600.0);
                o.app().extra.language = lang.code().into();
                o.frames(5);
                let title = crate::strings::s().mg_title;
                let w = o.seen.iter().find(|w| w.name == title);
                let w = w.expect("the panel is there").full.width();
                assert!(w < crate::magnify::PANEL_W + 30.0, "{lang:?} {width}: {w}");
            }
        }
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// `egui` closes the program on Ctrl+Q, and no list of the shortcuts says so.
#[test]
fn ctrl_q_does_not_close_the_program() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        o.frames(2);
        for shift in [false, true] {
            let m = egui::Modifiers {
                ctrl: true,
                command: true,
                shift,
                ..Default::default()
            };
            o.key(egui::Key::Q, m);
            o.frames(1);
        }
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// The buttons over the text ran out of a narrow window, and under the side panel of a window of 1024 points.
#[test]
fn the_row_of_buttons_stays_in_the_window() {
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        for lang in ["de", "cs", "nl", "ru", "ja"] {
            for size in [[640.0, 360.0], [900.0, 360.0], [1024.0, 600.0]] {
                for area in Workspace::ALL {
                    o.size = size.into();
                    o.app().extra.language = lang.into();
                    o.app().switch_workspace(area);
                    o.app().mode = crate::settings::ModeChoice::Multi;
                    o.frames(6);
                }
            }
        }
        assert!(o.faults.is_empty(), "{}", o.report());
    });
}

/// T67.51: in every language and area the side panel keeps the width of the setting; the words of a card made it wider, and that was stored.
#[test]
fn the_side_panel_keeps_its_width_in_every_language() {
    in_own_language(|| {
        let mut wrong = Vec::new();
        let mut o = Operator::new(1, Some("{}"), false);
        for lang in crate::strings::Lang::ALL {
            for area in Workspace::ALL {
                o.app().extra.language = lang.code().into();
                o.app().switch_workspace(area);
                o.app().extra.side_px = crate::settings::SIDE_PX_DEFAULT;
                let set = o.app().extra.side_px;
                o.frames(4);
                let now = o.app().extra.side_px;
                if (set - now).abs() > 0.5 {
                    wrong.push(format!("{} {area:?}: {set} -> {now}", lang.code()));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    });
}

/// At a scale of 1.25 and beside the scroll bar the panel grew by a pixel with every frame, up to its limit (T67.51).
#[test]
fn the_side_panel_does_not_grow_beside_the_scroll_bar() {
    let theme = crate::theme::Theme::dark();
    let mut wrong = Vec::new();
    for scale in [1.0, 1.1, 1.25, 1.5, 1.75, 2.0] {
        for set in [300.0, 317.0, 333.4] {
            let ctx = egui::Context::default();
            let mut now = 0.0;
            for _ in 0..60 {
                let size = egui::vec2(1024.0, 600.0);
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
                window.native_pixels_per_point = Some(scale);
                let mut out = ctx.run_ui(input, |ui| {
                    let side = egui::Panel::right("side")
                        .frame(crate::theme::side_frame(ui.style()))
                        .default_size(set)
                        .size_range(200.0..=520.0)
                        .show(ui, |ui| {
                            crate::cards::apply_side_scroll_style(ui);
                            crate::cards::side_scroll(ui, |ui| {
                                crate::card_kit::card_frame(&theme).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.set_height(900.0);
                                });
                            });
                        });
                    now = side.response.rect.width();
                });
                out.textures_delta.clear();
            }
            if (set - now).abs() > 0.5 {
                wrong.push(format!("{scale}: {set} -> {now}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A few seeds of the random operator in every run of the tests. What stands outside the window is left to the long run and the survey: it depends
/// on the moment of the sound.
#[test]
fn a_random_operator_for_a_moment() {
    let runs: Vec<_> = (1..=4)
        .map(|seed| {
            std::thread::spawn(move || {
                in_own_language(|| {
                    let mut o = Operator::new(seed, (seed % 2 == 0).then_some("{}"), false);
                    for i in 0..100 {
                        let file = o.rng.pick(&o.files.clone()).clone();
                        crate::wavpicker::TEST_ANSWER.set(Some((i % 3 > 0).then_some(file)));
                        o.act();
                    }
                    o.finish();
                    o.faults.retain(|what, _| {
                        !what.contains("cut at the side") && !what.starts_with("outside the window")
                    });
                    assert!(o.faults.is_empty(), "{}", o.report());
                })
            })
        })
        .collect();
    for r in runs {
        r.join().unwrap();
    }
}

/// Every language, area and size once, with a look for what stands outside the window (T67.51).
#[test]
#[ignore = "a survey of about a minute"]
fn nothing_stands_outside_in_any_language() {
    in_own_language(|| {
        let mut wrong = std::collections::BTreeSet::new();
        let mut o = Operator::new(1, Some("{}"), false);
        for lang in crate::strings::Lang::ALL {
            for area in Workspace::ALL {
                for size in [
                    [640.0, 360.0],
                    [1024.0, 600.0],
                    [1200.0, 700.0],
                    [1366.0, 768.0],
                ] {
                    for mode in [
                        crate::settings::ModeChoice::Single,
                        crate::settings::ModeChoice::Multi,
                    ] {
                        o.size = size.into();
                        o.app().extra.language = lang.code().into();
                        o.app().switch_workspace(area);
                        o.app().mode = mode;
                        o.frames(6);
                        for what in std::mem::take(&mut o.faults).into_keys() {
                            wrong.insert(format!(
                                "{} {area:?} {size:?} {mode:?}: {what}",
                                lang.code()
                            ));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    });
}

/// The same with 8 stations on the band, in full windows and in the bar, with a TNC port that is closed and the callsign set (T67.51).
#[test]
#[ignore = "a survey of minutes"]
fn nothing_stands_outside_while_stations_are_read() {
    let mut wrong = std::collections::BTreeSet::new();
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        let calls: Vec<String> = ["SP9ABC", "DL1XYZ", "K5ZD"].map(String::from).to_vec();
        for rtty in [false, true] {
            o.app().mode = crate::settings::ModeChoice::Multi;
            o.app().extra.rtty_enabled = rtty;
            o.app().extra.my_call = "SP9XYZ/QRP".into();
            o.app().extra.tnc_port = "COM16".into();
            o.app().extra.monitor_device = Some("Digital output (2- USB Audio CODEC)".into());
            let samples = soak_piece(SoakSound::Contest, 8, &calls, 3, 60.0);
            o.app().test_sound = Some(Sound {
                samples: Arc::new(samples),
                speed: 3.0,
            });
            o.app().start();
            o.wait(9000);
            for lang in crate::strings::Lang::ALL {
                for area in Workspace::ALL {
                    for (w, h, bar) in [
                        (640.0, 360.0, false),
                        (1024.0, 600.0, false),
                        (1366.0, 768.0, false),
                        (480.0, 80.0, true),
                        (640.0, 104.0, true),
                    ] {
                        o.app().extra.language = lang.code().into();
                        o.app().switch_workspace(area);
                        let to = match bar {
                            true => crate::compact::WindowMode::Compact,
                            false => crate::compact::WindowMode::Full,
                        };
                        if o.app().window_mode != to {
                            let ctx = o.ctx.clone();
                            o.app().set_window_mode(&ctx, to);
                            o.frames(1);
                        }
                        o.size = egui::vec2(w, h);
                        o.faults.clear();
                        o.frames(6);
                        for what in std::mem::take(&mut o.faults).into_keys() {
                            wrong.insert(format!(
                                "{} {area:?} {w}x{h} RTTY {rtty}: {what}",
                                lang.code()
                            ));
                        }
                    }
                }
            }
            println!("channels {}", o.app().state.channels.len());
            o.app().stop();
        }
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The windows and the tabs of the settings in every language, in two small windows and in a large text (T67.51).
#[test]
#[ignore = "a survey of minutes"]
fn no_window_or_tab_stands_outside_in_any_language() {
    use crate::settings_ui::{Setting, SettingsTab as T};
    let mut wrong = std::collections::BTreeSet::new();
    let tabs = [
        T::Audio,
        T::Decoder,
        T::Context,
        T::Text,
        T::N1mm,
        T::Radio,
        T::Sdr,
        T::MyCall,
        T::Session,
        T::About,
    ];
    in_own_language(|| {
        let mut o = Operator::new(1, Some("{}"), false);
        for lang in crate::strings::Lang::ALL {
            for size in [[640.0, 360.0], [1024.0, 600.0]] {
                o.size = size.into();
                o.app().extra.language = lang.code().into();
                for what in 0..tabs.len() + 3 {
                    let app = o.app();
                    app.settings_open = what < tabs.len();
                    app.advanced_open = true;
                    let name = match tabs.get(what) {
                        Some(tab) => {
                            app.settings_tab = *tab;
                            format!("{tab:?}")
                        }
                        None => format!("window {}", what - tabs.len()),
                    };
                    app.magnify.open = what == tabs.len();
                    app.change(Setting::WfPanelOpen(what == tabs.len() + 1));
                    app.cq.open = what == tabs.len() + 2;
                    o.frames(6);
                    for what in std::mem::take(&mut o.faults).into_keys() {
                        wrong.insert(format!("{} {name} {size:?}: {what}", lang.code()));
                    }
                }
            }
        }
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Clicks every control of each area while nothing is received, each in a fresh program, and prints those after which nothing is different: no text, no
/// setting, no word for the system (T67.51).
#[test]
#[ignore = "a survey of minutes: prints the controls without an effect, run with --ignored --nocapture"]
fn which_controls_do_nothing() {
    in_own_language(|| {
        let mut dead = BTreeMap::<String, Vec<String>>::new();
        for area in Workspace::ALL {
            for settings in [false, true] {
                let mut i = 0;
                loop {
                    let mut o = Operator::new(1, Some("{}"), false);
                    o.size = egui::vec2(1366.0, 768.0);
                    crate::wavpicker::TEST_ANSWER.set(Some(Some(o.dir.join("nothing.wav"))));
                    o.app().switch_workspace(area);
                    o.app().settings_open = settings;
                    o.frames(4);
                    let Some(w) = o.seen.get(i).cloned() else {
                        break;
                    };
                    i += 1;
                    let point = w.role.contains("Label") || w.role.contains("Slider");
                    if w.role.is_empty() || point || w.role == "Splitter" {
                        continue;
                    }
                    let idle = o.whole();
                    o.frames(1);
                    if o.whole() != idle {
                        println!("MOVES {area:?}, settings {settings}");
                    }
                    let before = o.whole();
                    o.click(
                        w.rect.center(),
                        1,
                        egui::PointerButton::Primary,
                        egui::Modifiers::NONE,
                    );
                    o.pointer = egui::Pos2::ZERO;
                    o.draw(vec![egui::Event::PointerGone]);
                    o.frames(2);
                    if o.whole() == before {
                        let place = format!("{area:?}, settings {settings}, {:?}", w.rect);
                        let name = format!("{} {}", w.role, w.name);
                        dead.entry(name).or_default().push(place);
                    }
                }
            }
        }
        for (name, places) in dead {
            println!("DEAD {name} | {} | {}", places.len(), places[0]);
        }
    });
}

/// How long a frame takes in a full contest: 1366x768, „Wiele", 8 stations, the real model and the second opinion, 60 frames a second (T67.51).
/// `CW_FRAME_WAV` is the sound to play in real time (made when it is not there), `CW_FRAME_S` how many seconds of it.
#[test]
#[ignore = "a measurement in real time (release): prints the time of a frame, run with --ignored --nocapture"]
fn how_long_a_frame_takes() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    std::env::set_current_dir(root).unwrap();
    let dir = cw_testkit::temp_dir().join(format!("frame-time-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = std::env::var("CW_FRAME_WAV").unwrap_or(dir.join("f.wav").display().to_string());
    let seconds: f64 = std::env::var("CW_FRAME_S").map_or(60.0, |s| s.parse().unwrap());
    if !Path::new(&wav).exists() {
        let calls = ["SP9ABC", "DL1XYZ", "K5ZD", "OK1AAA", "G4BBB", "F5CCC"];
        let calls: Vec<String> = calls.iter().map(|c| c.to_string()).collect();
        let sound = soak_piece(SoakSound::Contest, 8, &calls, 7, 150.0);
        cw_sim::wav::write_wav_i16(Path::new(&wav), &sound, 8000).unwrap();
    }
    let mut s = Settings::default();
    s.normalize_workspaces();
    s.switch_workspace(crate::workspace::Workspace::Contest);
    s.my_call = "SP9XYZ".into();
    s.second_opinion = true;
    s.session_dir = dir.join("sessions").display().to_string();
    let mut app = CwApp::with_settings(s, dir.join("settings.json"));
    app.refresh_models();
    app.mode = crate::settings::ModeChoice::Multi;
    app.wav_path = wav;
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    ctx.enable_accesskit();
    let start = std::time::Instant::now();
    app.start_file();
    println!(
        "FRAME the start took {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
    // nanoseconds this thread has run on a processor
    let cpu = || -> f64 {
        let t = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
        let ns = t.split(' ').next().and_then(|x| x.parse::<f64>().ok());
        ns.unwrap_or(0.0) / 1e9
    };
    let (began, cpu0) = (std::time::Instant::now(), cpu());
    let mut times = Vec::new();
    while began.elapsed().as_secs_f64() < seconds {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1366.0, 768.0),
            )),
            time: Some(began.elapsed().as_secs_f64()),
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        let start = std::time::Instant::now();
        app.logic(&ctx, &mut frame);
        let mut out = ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
        let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        out.textures_delta.clear();
        times.push((ms, began.elapsed().as_secs_f64()));
        std::thread::sleep(std::time::Duration::from_secs_f64(
            (0.016_67 - ms / 1000.0).max(0.0),
        ));
    }
    let (cpu_s, wall) = (cpu() - cpu0, began.elapsed().as_secs_f64());
    for (name, from) in [("all", 0.0), ("after 5 s", 5.0)] {
        let mut v: Vec<f64> = (times.iter().filter(|t| t.1 >= from))
            .map(|t| t.0)
            .collect();
        v.sort_by(f64::total_cmp);
        let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
        let slow = v.iter().filter(|m| **m > 50.0).count();
        println!(
            "FRAME {name}: {} frames, median {:.2} ms, 99% {:.2} ms, largest {:.1} ms, over 50 ms {slow}",
            v.len(),
            at(0.5),
            at(0.99),
            at(1.0)
        );
    }
    println!(
        "FRAME thread {:.1} % of a processor, sound {:.0} s, channels {}, decoder {:?}",
        cpu_s / wall * 100.0,
        app.state.stream_time_s,
        app.state.channels.len(),
        app.effective_decoder()
    );
}
