//! The making of an engine on a thread of its own (T44.42): the models and the lists of an engine take a quarter of a second and more, the
//! reading of an hour of sound seconds, and the window goes on meanwhile. The window takes what is ready in [`CwApp::making_tick`]; a start
//! that was given up ends in its thread and nobody waits for it.

use crate::app::{CwApp, FileOpen, FileResume};
use crate::job::Job;
use crate::sdr_ui::OPEN_POLL;
use crate::strings::{fill, s as txt};
use cw_audio::Capture;
use cw_engine::wav::{read_wav_until, wav_info, WavChannel};
use cw_engine::{
    AudioSource, Command, Engine, EngineConfig, EngineError, EngineEvent, FileSource, Worker,
};
use cw_iq::info::{probe_path, probe_path_as, IqFileInfo, OpenMode, Probe, Refusal, WavProblem};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The window says that a file is being read when it takes longer than this: a short one is there before the words could be read.
pub const LOADING_SAID_AFTER: Duration = Duration::from_millis(300);

/// An engine that is ready to run.
pub struct Made {
    /// What it was made from.
    pub cfg: EngineConfig,
    engine: Engine,
}

impl Made {
    /// Makes the engine: loads the models and the lists of `cfg`.
    pub fn new(cfg: EngineConfig) -> Result<Made, EngineError> {
        let engine = Engine::new(cfg.clone())?;
        Ok(Made { cfg, engine })
    }

    /// Runs it on `source`.
    pub fn run(
        self,
        source: Box<dyn AudioSource>,
    ) -> Result<(Worker, Receiver<EngineEvent>), EngineError> {
        Worker::with_engine(self.engine, self.cfg, source)
    }
}

type Making = Result<Box<Made>, EngineError>;

/// A start of the sound card whose engine is being made. The card is open already: its ring keeps the sound until the engine reads it.
pub struct LiveStart {
    /// `None`: the sound of a test.
    capture: Option<Capture>,
    source: Box<dyn AudioSource>,
    rate: u32,
    name: String,
    job: Job<Making>,
}

/// A file that is being read, with the engine that is made for it.
pub struct FileStart {
    how: FileOpen,
    path: String,
    /// The file goes on from here.
    resume: Option<FileResume>,
    job: Job<FileAnswer>,
    /// When it was asked for.
    since: Instant,
}

/// What the thread found in the file.
enum FileAnswer {
    /// Nobody wants it any more.
    GivenUp,
    /// An IQ recording.
    Iq(Box<IqFileInfo>),
    /// An IQ recording that does not open.
    Refused(Refusal),
    /// The decoder does not take its rate, Hz; the file can be opened as IQ.
    Rate(u32, bool),
    /// It cannot be read as sound.
    Unread {
        problem: Option<WavProblem>,
        why: String,
        iq_offer: bool,
    },
    /// Its sound, the rate, whether it can be opened as IQ, and the engine.
    Sound(Vec<f32>, u32, bool, Making),
}

impl FileStart {
    /// Starts to read the file at `path`; `cfg` is what its engine is made from, with the rate of the file.
    pub fn new(
        how: FileOpen,
        path: String,
        resume: Option<FileResume>,
        channel: WavChannel,
        cfg: EngineConfig,
    ) -> FileStart {
        let (file, offer) = (PathBuf::from(&path), resume.as_ref().map(|r| r.offer));
        let job = Job::start("file-open", move |place| {
            place.leave(read(
                &file,
                how,
                offer.unwrap_or(false),
                channel,
                cfg,
                &|| place.over(),
            ));
        });
        FileStart {
            how,
            path,
            resume,
            job,
            since: Instant::now(),
        }
    }
}

#[cfg(test)]
impl FileStart {
    /// A file at `path` that has been read for `ms` already and takes until it is given up.
    pub(crate) fn that_takes_long(path: &str, ms: u64) -> FileStart {
        FileStart {
            how: FileOpen::Auto,
            path: path.into(),
            resume: None,
            job: Job::start("file-long", |place| {
                while !place.over() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                place.leave(FileAnswer::GivenUp);
            }),
            since: Instant::now() - Duration::from_millis(ms),
        }
    }
}

/// Reads the file and makes its engine. `offer`: a file that goes on can be opened as IQ.
fn read(
    path: &Path,
    how: FileOpen,
    offer: bool,
    channel: WavChannel,
    mut cfg: EngineConfig,
    over: &dyn Fn() -> bool,
) -> FileAnswer {
    // an IQ recording is not played: it opens in its own panel (T43.2); a file the IQ reader does not take goes on as audio.
    let probe = match how {
        // asked to open as audio, the file is not looked at (it is one the IQ reader took, so it can be offered back as IQ)
        FileOpen::AsAudio => Probe::Audio {
            problem: None,
            iq_offer: true,
        },
        // the file was read as audio before: it is not looked at again, and the offer it had is the one it keeps
        FileOpen::Resume => Probe::Audio {
            problem: None,
            iq_offer: offer,
        },
        FileOpen::Auto => probe_path(path),
        FileOpen::AsIq => probe_path_as(path, OpenMode::AsIq),
    };
    let (problem, iq_offer) = match probe {
        Probe::Iq { info } => return FileAnswer::Iq(info),
        Probe::Refused { refusal } => return FileAnswer::Refused(refusal),
        // what is wrong with the file as a WAV file, for the message when the audio reader cannot read it either
        Probe::Audio { problem, iq_offer } => (problem, iq_offer),
        Probe::HeaderTooLong => (None, false),
    };
    // the header says the rate before a byte of the data is read: a file of 2 GiB is not read to find that it cannot play
    if let Ok((rate, _)) = wav_info(path) {
        if !cw_core::limits::AUDIO_SAMPLE_RATES.contains(&rate) {
            return FileAnswer::Rate(rate, iq_offer);
        }
    }
    if over() {
        return FileAnswer::GivenUp;
    }
    let (samples, rate) = match read_wav_until(path, channel, over) {
        Ok(Some(x)) => x,
        Ok(None) => return FileAnswer::GivenUp,
        Err(e) => {
            return FileAnswer::Unread {
                problem,
                why: e.to_string(),
                iq_offer,
            }
        }
    };
    if over() {
        return FileAnswer::GivenUp;
    }
    cfg.sample_rate = rate;
    FileAnswer::Sound(samples, rate, iq_offer, Made::new(cfg).map(Box::new))
}

impl CwApp {
    /// The configuration of the engine that the settings ask for now.
    pub(crate) fn engine_config(&self, rate: u32) -> EngineConfig {
        let mut cfg = self.current_settings().to_engine_config(rate);
        cfg.decoder = self.effective_decoder();
        cfg.rtty = self.effective_rtty();
        cfg
    }

    /// Remembers `cfg` as what the engine that begins to run has.
    pub(crate) fn note_sent_config(&mut self, cfg: &EngineConfig) {
        self.rtty_sent = cfg.rtty.clone();
        self.afc_sent = cfg.afc;
        self.keyruns_sent = false;
        self.pileup_sent = false;
    }

    /// Tells the engine that has begun to run what was changed since `made`, the settings it was made from: nothing could be sent to it then.
    /// The switch of the receiver, the tuning of RTTY and AFC are told by [`CwApp::sync_engine`], which compares them with what was sent.
    pub(crate) fn catch_up(&mut self, made: &EngineConfig) {
        let now = self.engine_config(made.sample_rate);
        if now.mode != made.mode {
            self.send(Command::SetMode(now.mode));
        }
        if now.decoder != made.decoder {
            self.send(Command::SetDecoder(now.decoder));
        }
        if now.rtty == made.rtty && now.context != made.context {
            self.send_context();
        }
    }

    /// Whether a start is under way.
    pub(crate) fn starting(&self) -> bool {
        self.opening.is_some() || self.making.is_some() || self.reading.is_some()
    }

    /// The name of the file that is being read, once it takes longer than [`LOADING_SAID_AFTER`].
    pub(crate) fn loading(&self) -> Option<String> {
        let f = self.reading.as_ref()?;
        (f.since.elapsed() >= LOADING_SAID_AFTER).then(|| crate::app::file_name_of(&f.path))
    }

    /// What a card without contents says of a start that is under way and before which nothing is received; `None`: there is none.
    pub(crate) fn start_words(&self) -> Option<&'static str> {
        if self.connecting() {
            return Some(crate::sdr_ui::link_text(cw_sdr::LinkState::Connecting));
        }
        let begins = self.starting() && !self.receiving();
        begins.then(|| match self.loading() {
            Some(_) => txt().file_loading,
            None => txt().stations_none,
        })
    }

    /// Gives up every start that is under way, without waiting for it; false when there is none.
    pub(crate) fn give_up_starts(&mut self) -> bool {
        let any = self.starting();
        self.opening = None;
        self.making = None;
        self.reading = None;
        any
    }

    /// Whether the sound card is received or about to be.
    pub(crate) fn captures(&self) -> bool {
        self.making.is_some() || (self.worker.is_some() && self.capture.is_some())
    }

    /// Makes the engine for a sound that comes live; [`CwApp::live_ready`] goes on with it.
    pub(crate) fn make_engine(
        &mut self,
        capture: Option<Capture>,
        source: Box<dyn AudioSource>,
        rate: u32,
        name: String,
    ) {
        self.ui_error = None;
        // a new engine: the live picture (FUNC8.5)
        self.back_live();
        let cfg = self.engine_config(rate);
        self.making = Some(LiveStart {
            capture,
            source,
            rate,
            name,
            job: Job::start("engine-make", move |place| {
                place.leave(Made::new(cfg).map(Box::new));
            }),
        });
    }

    /// Takes what is ready of the starts of the sound card and of a file.
    pub(crate) fn making_tick(&mut self, ctx: &egui::Context) {
        if let Some(made) = self.making.as_ref().and_then(|m| m.job.take()) {
            self.live_ready(made);
        }
        if let Some(answer) = self.reading.as_ref().and_then(|f| f.job.take()) {
            self.file_ready(answer);
        }
        if self.making.is_some() || self.reading.is_some() {
            ctx.request_repaint_after(OPEN_POLL);
        }
    }

    /// Waits for the starts of [`CwApp::making_tick`].
    pub(crate) fn wait_for_engine(&mut self) {
        if let Some(made) = self.making.as_ref().map(|m| m.job.wait()) {
            self.live_ready(made);
        }
        if let Some(answer) = self.reading.as_ref().map(|f| f.job.wait()) {
            self.file_ready(answer);
        }
    }

    /// Receives the sound card with the engine that was made for it.
    fn live_ready(&mut self, made: Result<Making, String>) {
        let Some(start) = self.making.take() else {
            return;
        };
        self.input_name = start.name;
        let made = match made.unwrap_or_else(|why| Err(EngineError::Thread(why))) {
            Ok(made) => made,
            Err(e) => {
                self.monitor = None;
                self.ui_error = Some(e.to_string());
                return;
            }
        };
        self.note_sent_config(&made.cfg);
        let cfg = made.cfg.clone();
        let source = self.tap_source(start.source, start.rate);
        match made.run(source) {
            Ok((worker, events)) => {
                self.wide_detach();
                self.state = self.fresh_state();
                self.forget_session_before();
                self.replay.new_times();
                self.configure_alerts();
                self.utc_anchor = crate::app::system_unix_s().map(Into::into);
                self.note_sent_mode();
                self.worker = Some(worker);
                self.events = Some(events);
                self.source_rate = Some(start.rate);
                self.start_session(start.rate);
                #[cfg(test)]
                if start.capture.is_none() {
                    self.test_live = true;
                }
                self.capture = start.capture;
                self.iq_offer = None;
                // the older text of the window is gone: the level check of the tutorial leaves nothing behind
                if let Some(t) = self.tutorial.as_mut().filter(|t| t.checking) {
                    t.was_empty = true;
                }
                self.catch_up(&cfg);
            }
            Err(e) => {
                self.monitor = None;
                self.ui_error = Some(e.to_string());
            }
        }
    }

    /// Goes on with the file that was read.
    fn file_ready(&mut self, answer: Result<FileAnswer, String>) {
        let Some(FileStart {
            how, path, resume, ..
        }) = self.reading.take()
        else {
            return;
        };
        let name = crate::app::file_name_of(&path);
        // every file starts without the offer of the one before: it comes back only for the file that is opened now
        self.iq_offer = None;
        // a two-channel file that does not play as audio (not closed, a rate the decoder does not take, a card that does not
        // start) can still be opened as IQ: the offer stays, unless an IQ file is open (then the panel is the way back)
        let no_panel = self.iq_file.is_none();
        let offer = |can: bool| can.then(|| PathBuf::from(&path));
        let (samples, rate, can, made) = match answer {
            Ok(FileAnswer::Sound(samples, rate, can, made)) => (samples, rate, can, made),
            Ok(FileAnswer::GivenUp) => return,
            Ok(FileAnswer::Iq(info)) => {
                // (what the window said about this drop stays)
                let said = self.ui_error.take();
                self.open_iq_file(*info, PathBuf::from(&path));
                self.ui_error = said;
                if let Some(open) = self.iq_file.as_mut().filter(|_| how == FileOpen::AsIq) {
                    // the next thing to do is the frequency (the field is there when the file does not say it)
                    open.focus_center = open.info.center_hz.is_none();
                }
                return;
            }
            Ok(FileAnswer::Refused(refusal)) => {
                self.ui_error = Some(format!(
                    "{name}: {}",
                    crate::iq_file::refusal_text(&refusal)
                ));
                return;
            }
            Ok(FileAnswer::Rate(rate, can)) => {
                let why = fill(txt().wav_rate, &[&rate.to_string()]);
                self.ui_error = Some(fill(txt().wav_failed, &[&name, &why]));
                self.iq_offer = offer(can && no_panel);
                return;
            }
            Ok(FileAnswer::Unread {
                problem,
                why,
                iq_offer,
            }) => {
                let why =
                    crate::iq_file::wav_reason(problem, why.trim_start_matches("wav error: "));
                self.ui_error = Some(fill(txt().wav_failed, &[&name, &why]));
                self.iq_offer = offer(iq_offer && no_panel);
                return;
            }
            Err(why) => {
                self.ui_error = Some(fill(txt().wav_failed, &[&name, &why]));
                return;
            }
        };
        // the bar of the stopped file may have been moved since the click
        let resume = resume.map(|r| match self.file_resume.take() {
            Some(now) if now.path == r.path => now,
            _ => r,
        });
        // a file opened over a sound-card capture stops the capture and plays on; the text, the chips and the exchange
        // stay, and a line says where the file starts
        // (a second file opened while such a file plays, or after it, keeps that text too: L5-4)
        let over_capture = (self.worker.is_some() && self.live_source())
            || self.state.has_earlier_session()
            || resume.is_some();
        // (the band mode too: its view would cover the text of the file; and a receiver that is being opened)
        self.give_up_starts();
        if self.receiving() {
            self.stop();
        }
        self.input_name = txt().input_file.into();
        let made = match made {
            Ok(made) => made,
            Err(e) => return self.file_did_not_start(&e, offer(can && no_panel), resume),
        };
        self.note_sent_config(&made.cfg);
        let cfg = made.cfg.clone();
        let start_frame = resume
            .as_ref()
            .map_or(0, |r| usize::try_from(r.frame).unwrap_or(0));
        let (source, control) = FileSource::with_control(samples, rate, true, start_frame);
        let source = self.film_source(Box::new(source), rate, true);
        let (worker, events) = match made.run(source) {
            Ok(x) => x,
            Err(e) => return self.file_did_not_start(&e, offer(can && no_panel), resume),
        };
        if over_capture {
            // the file starts where the wall clock is now on the time axis of the capture (the idle time between
            // the two is in it), so its UTC times are right
            let wall_pos = self
                .utc_anchor
                .as_ref()
                .zip(crate::app::system_unix_s())
                .map_or(0.0, |(clock, now)| clock.stream_time(now));
            let at = self.state.begin_session_not_before(wall_pos);
            self.clear_undo = None;
            // the file that goes on from where it stopped is the same text: no line says it starts
            if resume.is_none() {
                self.state.dividers.push(crate::state::Divider {
                    t_s: at,
                    text: fill(txt().file_divider, &[&name]),
                });
            }
        } else {
            self.state = self.fresh_state();
            self.forget_session_before();
            self.replay.new_times();
        }
        self.film_begin();
        self.wide_detach();
        self.configure_alerts();
        // the text of an earlier capture keeps its UTC times (the capture's clock goes on: a file plays in
        // real time); a file alone has no wall clock
        if !over_capture {
            self.utc_anchor = None;
        }
        self.file_ctl = Some(control);
        self.file_resume = None;
        self.note_sent_mode();
        // the keyboard goes on to Start (the button that was clicked is gone with the panel)
        self.focus_start |= how == FileOpen::AsAudio;
        self.iq_file = None;
        self.iq_offer = offer(can);
        self.played_path = path;
        self.worker = Some(worker);
        self.events = Some(events);
        self.capture = None;
        self.source_rate = Some(rate);
        self.catch_up(&cfg);
    }

    /// The engine refused the file: the offer of the file and its place stay, as for a file that cannot be read.
    fn file_did_not_start(
        &mut self,
        e: &EngineError,
        offer: Option<PathBuf>,
        resume: Option<FileResume>,
    ) {
        self.ui_error = Some(e.to_string());
        self.iq_offer = offer;
        self.file_resume = resume;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rxstate::{rx_state, RxState};
    use crate::settings::Settings;

    fn app(dir: &str, settings: Settings) -> CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-making-{}-{dir}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        CwApp::with_settings(settings, d.join("settings.json"))
    }

    /// T44.42, points 2 and 4: a long file that is being read is said in every place that said "stopped" or "press Start", and a short one nowhere.
    #[test]
    fn a_long_file_that_is_being_read_is_said_in_every_place_of_the_state() {
        let mut app = app("said", Settings::default());
        let word = |app: &CwApp| app.rx_word_shown(rx_state(&app.rx_inputs()));
        let stopped = word(&app);
        assert_eq!(app.start_words(), None);
        assert!(app.stopped_bar_text(false).0.contains("Ctrl"));
        app.reading = Some(FileStart::that_takes_long("/x/long.wav", 0));
        assert_eq!((app.loading(), word(&app)), (None, stopped));
        // the shortcut would give it up, and nothing asks for Start
        assert!(!app.stopped_bar_text(false).0.contains("Ctrl"));
        assert_eq!(app.start_words(), Some(txt().stations_none));
        app.reading = Some(FileStart::that_takes_long("/x/long.wav", 400));
        assert_eq!(app.loading().as_deref(), Some("long.wav"));
        assert_eq!(rx_state(&app.rx_inputs()), RxState::Waiting);
        assert_eq!(word(&app), txt().file_loading);
        assert_eq!(app.bar_state_now(), crate::compact::BarState::Running);
        assert_eq!(
            app.bar_running_text().map(|t| t.0).as_deref(),
            Some(txt().file_loading)
        );
        assert_eq!(app.start_words(), Some(txt().file_loading));
        let line = app.empty_text_line().unwrap();
        assert_eq!(line, fill(txt().file_loading_text, &["long.wav"]));
        assert_eq!(app.rx_tip_shown(RxState::Waiting), line);
        assert!(!app.empty_text_warns());
    }

    /// While something is received the words stand beside its state.
    #[test]
    fn a_long_file_stands_beside_the_state_of_what_is_received_meanwhile() {
        let mut app = app("beside", Settings::default());
        let mut cfg = Settings::default().to_engine_config(8000);
        cfg.decoder = cw_engine::DecoderKind::Classic;
        let silence = crate::demo::DemoSource::with_rate(vec![0.0; 80_000], 1.0, 8000);
        app.worker = Some(Worker::spawn(cfg, Box::new(silence)).unwrap().0);
        app.test_live = true;
        let before = app.rx_word_shown(rx_state(&app.rx_inputs()));
        app.reading = Some(FileStart::that_takes_long("long.wav", 400));
        let now = app.rx_word_shown(rx_state(&app.rx_inputs()));
        assert_eq!(now, format!("{before} \u{b7} {}", txt().file_loading));
        assert_eq!(app.start_words(), None);
    }

    /// T44.42, point 3: closing the file of the bar gives up one that is still being read.
    #[test]
    fn closing_the_file_gives_up_its_reading() {
        let mut app = app("closed", Settings::default());
        app.reading = Some(FileStart::that_takes_long("long.wav", 400));
        app.file_resume = Some(FileResume {
            path: "long.wav".into(),
            frame: 100,
            total: 1000,
            rate: 8000,
            offer: false,
        });
        app.close_waiting_file();
        assert!(app.file_resume.is_none() && !app.starting());
        app.reading = Some(FileStart::that_takes_long("long.wav", 400));
        app.close_iq_file();
        assert!(!app.starting());
    }
}
