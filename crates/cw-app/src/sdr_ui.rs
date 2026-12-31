//! The SDR source in the window (T44.10, M44, mode "Receiver"): starting and stopping it, the strip under the top bar (dial, bands,
//! state, recording), the "SDR" tab of the settings, and the rule that keeps the waterfall honest after the dial moves. The
//! logic that does not need a window is in `sdr.rs`.

use crate::app::CwApp;
use crate::making::Made;
use crate::opening::{Answer, Ask, Opened, Opening, What};
use crate::sdr::{self, DeviceLine, DialError, Fault, Row, SdrSettings};
use crate::settings_ui::field_label;
use crate::strings::{fill, s as txt};
use crate::topbar::{body_width, strip_line};
use cw_engine::EngineEvent;
use cw_sdr::LinkState;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How often the window looks for the answer of the search for receivers.
const SEARCH_POLL: Duration = Duration::from_millis(100);
/// How often it looks for the receiver that is being opened: the start of the Demo looks instantaneous.
pub(crate) const OPEN_POLL: Duration = Duration::from_millis(20);

/// The tone the signal under a click lands on after "Tune radio here" (the page's number too).
pub const SDR_LISTEN_TONE_HZ: f64 = 600.0;

/// Whether the tab says which receivers the search found (T44.38).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Found {
    /// Nothing to say.
    #[default]
    No,
    /// The answer came and has not been drawn yet.
    New,
    /// It was drawn in the frame with this number: a later frame without it means that the tab was closed.
    Drawn(u64),
}

/// What the window keeps for the SDR besides the settings and the run.
#[derive(Default)]
pub struct SdrUi {
    /// The text of the dial field; `None` = show the dial of the settings.
    pub dial_edit: Option<String>,
    /// What is wrong with the typed dial, or what to confirm.
    pub dial_note: Option<String>,
    /// Why the receiver refused the last change of its settings, until the next change.
    pub refused: Option<String>,
    /// The devices the helper listed at the last refresh.
    pub devices: Vec<DeviceLine>,
    /// Where the answer of the search for receivers comes; `None` = none runs.
    pub search: Option<mpsc::Receiver<sdr::DeviceList>>,
    /// The line with what the last search found.
    pub found: Found,
    /// How long the helper may take to greet (the tests; else [`cw_sdr::REPLY_WAIT`]).
    #[cfg(test)]
    pub hello_wait: Option<Duration>,
    /// Why the helper could not list them (the text for the person), or why the last start failed.
    pub note: Option<String>,
    /// The error of the window that is a fault of the SDR: its banner leads to the tab "SDR".
    pub fault: Option<String>,
    /// The driver setting typed (bias tee and the like); never stored, never applied at a start.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub driver_text: String,
    /// The confirmation of the driver setting.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub driver_ok: bool,
    /// Whether holes in the sound come so often that callsigns are missing ([`crate::lost`]).
    pub(crate) lost_watch: crate::lost::LostWatch,
}

/// The end of a strip of the receiver: how long its sound was lost (the frames in the tooltip) and, with `lossy`, that callsigns are missing for it.
/// It stands last, so that no button moves when it comes or goes.
pub(crate) fn lost_part(
    ui: &mut egui::Ui,
    theme: &crate::theme::Theme,
    frames: u64,
    rate: u32,
    lossy: bool,
) {
    let comma = crate::strings::lang().decimal_comma();
    let text = crate::lost::lost_text(frames, rate, comma);
    strip_line(ui, body_width(ui, &text));
    ui.colored_label(theme.warn, text)
        .on_hover_text(fill(txt().sdr_lost_tip, &[&frames.to_string()]));
    if lossy {
        // in a row of its own when the rest of this one is too short for it
        if ui.available_size_before_wrap().x < body_width(ui, txt().sdr_lossy) {
            crate::topbar::strip_row(ui);
        }
        let said = egui::RichText::new(txt().sdr_lossy).color(theme.warn);
        ui.add(egui::Label::new(said).wrap());
    }
}

/// The words for a fault of the SDR in the language of the window.
pub fn failure_text(fault: &Fault) -> String {
    match fault {
        Fault::NoHelper => txt().sdr_no_helper.to_string(),
        // what helps, and the technical words behind it
        Fault::Helper(why) => fill(txt().sdr_helper_failed, &[why]),
        Fault::NoDevice => txt().sdr_no_device.to_string(),
        Fault::NotSeen(name) => fill(txt().sdr_not_seen, &[name]),
        Fault::NotOpened { name, why } => fill(txt().sdr_not_opened, &[name, why]),
        Fault::GivenUp => String::new(),
        Fault::Said(text) | Fault::Other(text) => text.clone(),
    }
}

/// The name of a receiver as the window shows it: that of the device, or the Demo (its name is empty) in the language of now. The reception can
/// start before the language is set (`--sdr`, `--band`), and the language can change while it runs.
pub fn shown_name(device: &str) -> &str {
    if device.is_empty() {
        txt().sdr_demo
    } else {
        device
    }
}

/// The word for the state of the link.
pub fn link_text(s: LinkState) -> &'static str {
    match s {
        LinkState::Connecting => txt().sdr_link_connecting,
        LinkState::Running => txt().sdr_link_running,
        LinkState::NotResponding => txt().sdr_link_stuck,
        LinkState::Reconnecting => txt().sdr_link_reconnecting,
        LinkState::Ended => txt().sdr_link_ended,
    }
}

/// The colour of the status of the SDR in the bar ("name · rate · link"): the dim text colour of the other status chips while the
/// link runs (the simulator included: its name says "Demo"), the warning colour only when the link is not running (connecting,
/// not responding, reconnecting, ended). A state at rest in orange would weaken the warnings (U24, the same fault as the reminder).
pub fn status_colour(theme: &crate::theme::Theme, link: LinkState) -> egui::Color32 {
    if link == LinkState::Running {
        theme.text_dim
    } else {
        theme.warn
    }
}

/// Puts the frequency the person asked for before the reason of a refusal: a driver names the centre of the stream, which is another one.
pub fn name_frequency(a: &mut cw_sdr::CommandAnswer, asked_hz: f64) {
    if let Err(why) = &mut a.result {
        let comma = crate::strings::lang().decimal_comma();
        *why = format!("{} kHz: {why}", sdr::dial_text(asked_hz, comma));
    }
}

/// What a typed dial means, or the note to show.
pub fn read_dial(text: &str) -> Result<f64, String> {
    sdr::parse_dial(text).map_err(|e| match e {
        DialError::Empty | DialError::NotNumber | DialError::OutOfRange => {
            txt().sdr_dial_bad.to_string()
        }
        DialError::NeedsUnit(hz) => fill(txt().sdr_dial_unit, &[&format!("{hz:.0}")]),
    })
}

/// `Mbytes` of a frame count of raw IQ (`f32` pairs).
fn megabytes(frames: u64) -> u64 {
    frames * 8 / 1_000_000
}

/// What the window asks a receiver to be opened for.
pub(crate) enum OpenFor {
    /// The receiver mode: the engine reads its audio.
    Receiver,
    /// The band mode, with the folder of the CW model; none for a band of RTTY, which needs none.
    Band(Option<std::path::PathBuf>),
}

impl CwApp {
    /// Whether the signal comes live from a receiver (the sound card or the SDR) and not from a file.
    pub(crate) fn live_source(&self) -> bool {
        #[cfg(test)]
        if self.test_live {
            return true;
        }
        self.capture.is_some() || self.sdr.is_some()
    }

    /// Whether what is received is the Demo (T67.19): its stations are not on the air, so none of them is a spot.
    pub(crate) fn demo_receives(&self) -> bool {
        self.sdr.as_ref().is_some_and(|r| r.name.is_empty())
            || self.band.as_ref().is_some_and(|r| r.name.is_empty())
    }

    /// Opens the SDR source of the settings and starts the engine on it. A failure is the banner; nothing is left running. The receiver is opened
    /// on a thread of its own; [`CwApp::start_sdr_opened`] goes on with it.
    pub(crate) fn start_sdr(&mut self) {
        self.open_receiver(OpenFor::Receiver, true);
    }

    /// Asks for the receiver of the settings. [`CwApp::sdr_tick`] takes the answer.
    pub(crate) fn open_receiver(&mut self, what: OpenFor, realtime: bool) {
        self.error_closed = None;
        self.iq_offer = None;
        self.sdr_ui.dial_edit = None;
        self.sdr_ui.found = Found::No;
        // a start before this one is given up first
        self.opening = None;
        self.opening = Some(Opening::start(Ask {
            settings: self.extra.sdr.clone(),
            exe_dir: self.exe_dir.clone(),
            realtime,
            what: match what {
                OpenFor::Band(model) => What::Band(model, self.band_context().map(Box::new)),
                OpenFor::Receiver => {
                    What::Receiver(Box::new(self.engine_config(cw_sdr::rx::AUDIO_RATE)))
                }
            },
            before: self.ears.stop_for_another(),
            hello_wait: self.hello_wait(),
        }));
    }

    /// How long the helper may take to greet.
    fn hello_wait(&self) -> Duration {
        #[cfg(test)]
        if let Some(wait) = self.sdr_ui.hello_wait {
            return wait;
        }
        cw_sdr::REPLY_WAIT
    }

    /// Whether a receiver is being opened for the receiver mode.
    pub(crate) fn receiver_opens(&self) -> bool {
        self.opening.as_ref().is_some_and(|o| !o.band)
    }

    /// Whether a receiver is being opened for the band mode.
    pub(crate) fn band_opens(&self) -> bool {
        self.opening.as_ref().is_some_and(|o| o.band)
    }

    /// Whether the window says that a receiver is being opened. The Demo is there at once, so the state would only flicker.
    pub(crate) fn connecting(&self) -> bool {
        let real = |o: &Opening| o.asked.device != sdr::DEMO;
        self.opening.as_ref().is_some_and(real)
    }

    /// The state of the receiver while it brings nothing: it is being opened, does not respond or is opened again after a loss. The bars say it in
    /// place of the reception, whose last text and level are old. The Demo is there at once.
    pub(crate) fn link_lost(&self) -> Option<LinkState> {
        use LinkState::{Connecting, NotResponding, Reconnecting};
        if self.connecting() {
            return Some(Connecting);
        }
        let (link, name) = match (&self.sdr, &self.band) {
            (Some(run), _) => (run.status.link, &run.name),
            (None, Some(run)) => (self.band_ui.link?, &run.name),
            (None, None) => return None,
        };
        let lost = match link {
            Connecting => !name.is_empty(),
            state => matches!(state, NotResponding | Reconnecting),
        };
        lost.then_some(link)
    }

    /// Takes the receiver that was being opened and goes on with it. A start that the settings do not ask for any more is given up.
    fn opening_tick(&mut self, ctx: &egui::Context) {
        let Some(o) = &self.opening else { return };
        if !o.fits(&self.extra.sdr) {
            self.opening = None;
            return;
        }
        match o.take() {
            Some(answer) => self.start_opened(answer),
            None => ctx.request_repaint_after(OPEN_POLL),
        }
    }

    /// Waits for every start that is under way: before the window is there (`--sdr`, `--band`), and the tests.
    pub(crate) fn wait_for_start(&mut self) {
        if let Some(answer) = self.opening.as_ref().map(Opening::wait) {
            self.start_opened(answer);
        }
        self.wait_for_engine();
    }

    /// Goes on with the answer of the start that was under way.
    fn start_opened(&mut self, answer: Answer) {
        let Some(asked) = self.opening.take().map(|o| o.asked.clone()) else {
            return;
        };
        match answer {
            Ok(Opened::Receiver(source, run, made)) => self.start_sdr_opened(source, run, *made),
            Ok(Opened::Band(rx, name, model, context)) => {
                self.start_band_opened(rx, name, model, context);
            }
            Err(e) => self.sdr_fault(&e),
        }
        if self.sdr.is_none() && self.band.is_none() {
            return;
        }
        if asked.device == sdr::HELPER && !asked.label.is_empty() {
            self.extra.sdr.name.clone_from(&self.input_name);
        }
        // what is not locked can have been changed since the click
        let dial_hz = self.extra.sdr.dial_hz;
        if dial_hz != asked.dial_hz {
            match &mut self.sdr {
                Some(run) => run.set_dial(dial_hz, 0.0),
                None => self.band_set_centre(dial_hz),
            }
        }
        self.sdr_send_gain(&asked);
    }

    /// Says a fault of the start in the banner.
    fn sdr_fault(&mut self, fault: &Fault) {
        let text = failure_text(fault);
        // a missing model is no fault of the receiver
        self.sdr_ui.fault = (!matches!(fault, Fault::Other(_))).then(|| text.clone());
        self.ui_error = Some(text);
    }

    /// Starts the engine on the opened receiver.
    fn start_sdr_opened(
        &mut self,
        source: Box<dyn cw_engine::AudioSource>,
        run: sdr::SdrRun,
        made: Made,
    ) {
        let rate = cw_sdr::rx::AUDIO_RATE;
        self.input_name = run.name.clone();
        self.note_sent_config(&made.cfg);
        let source = self.tap_source(source, rate);
        let cfg = made.cfg.clone();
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
                self.source_rate = Some(rate);
                self.start_session(rate);
                self.capture = None;
                self.sdr = Some(run);
                self.sdr_ui.note = None;
                self.sdr_ui.refused = None;
                self.iq_offer = None;
                self.ui_error = None;
                self.catch_up(&cfg);
            }
            Err(e) => {
                // no engine reads the tap: the monitor of the Learn area has nothing to play (as in the sound-card start)
                self.monitor = None;
                self.ui_error = Some(e.to_string());
            }
        }
    }

    /// Ends the SDR: closes the recording and drops the run (the engine's source, and with it the receiver and the helper, ends
    /// with the worker).
    pub(crate) fn stop_sdr(&mut self) {
        if let Some(run) = self.sdr.take() {
            run.handle.record_stop();
        }
    }

    /// The text of what stopped the SDR by itself (the source ended on an error), for the banner.
    pub(crate) fn sdr_end_note(&mut self) {
        if let Some(run) = &self.sdr {
            let e = run.handle.status(Instant::now()).error;
            if !e.is_empty() {
                self.sdr_fault(&e.into());
            }
        }
    }

    /// Once per frame: reads the state of the receiver four times a second and asks for the next frame in time.
    pub(crate) fn sdr_tick(&mut self, ctx: &egui::Context) {
        self.sdr_search_tick(ctx);
        self.opening_tick(ctx);
        self.making_tick(ctx);
        self.sdr_answers();
        let Some(run) = self.sdr.as_mut() else { return };
        run.poll(Instant::now(), false);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(sdr::POLL_S));
        // a recording that stopped on its own (a write error) says why and is forgotten
        if let Some(v) = &run.rec {
            let s = v.state();
            if !s.error.is_empty() {
                self.ui_error = Some(s.error);
                run.rec = None;
                run.handle.record_stop();
            }
        }
    }

    /// The receiver came back after an outage (T44.41): the clock of the text goes on from that hour, what was read before keeps its hours,
    /// and a line parts the two texts. Asked before every event of the engine, so no text of after the outage is seen before its hour.
    pub(crate) fn follow_outages(&mut self) {
        let Some(run) = self.sdr.as_mut() else { return };
        let points = run.take_back();
        let name = shown_name(&run.name).to_string();
        for p in points {
            let rate = f64::from(cw_sdr::rx::AUDIO_RATE);
            let t = self.state.session_start_s() + p.audio_index as f64 / rate;
            if let Some(clock) = &mut self.utc_anchor {
                clock.set(t, p.unix_s);
            }
            // (the point lies in the middle of the silence, the receiver was back at its end)
            let clock = self.clock_text(t + cw_sdr::rx::BACK_SILENCE_S / 2.0);
            self.state
                .note_outage(t, fill(txt().rx_divider, &[&name, &clock]));
        }
    }

    /// How long the receiver has been away now, for [`CwApp::ages`]; `wall_s` is any steady clock. After Stop the ages stand as they were seen last,
    /// until the next source runs.
    pub(crate) fn outage_step(&mut self, wall_s: f64) {
        if self.sdr.is_none() {
            self.outage = cw_engine::utc::Outage::default();
            if self.worker.is_some() {
                self.away_s = 0.0;
            }
            return;
        }
        let (lost, clock) = (self.link_lost().is_some(), self.utc_anchor.as_ref());
        self.away_s = (self.outage).look(lost, self.state.stream_time_s, wall_s, clock);
    }

    /// How old things of the sound are: by the clock, also across an outage of the receiver. Every age of the window comes from here.
    pub(crate) fn ages(&self) -> cw_engine::utc::Ages {
        cw_engine::utc::Ages::new(self.utc_anchor.as_ref(), self.away_s)
    }

    /// Takes the answer of the search for receivers, also with the settings closed. It never changes the chosen receiver.
    fn sdr_search_tick(&mut self, ctx: &egui::Context) {
        let Some(search) = &self.sdr_ui.search else {
            return;
        };
        let answer = match search.try_recv() {
            Ok(a) => a,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(SEARCH_POLL);
                return;
            }
            Err(e @ mpsc::TryRecvError::Disconnected) => Err(Fault::Said(e.to_string())),
        };
        self.sdr_ui.search = None;
        if answer.as_ref().is_ok_and(|list| !list.is_empty()) {
            self.sdr_ui.found = Found::New;
        }
        (self.sdr_ui.devices, self.sdr_ui.note) = match answer {
            Ok(list) if list.is_empty() => {
                let s = &self.extra.sdr;
                let fault = match s.receiver() {
                    name if s.device == sdr::HELPER && !name.is_empty() => {
                        Fault::NotSeen(name.to_string())
                    }
                    _ => Fault::NoDevice,
                };
                (list, Some(failure_text(&fault)))
            }
            Ok(list) => {
                let s = &mut self.extra.sdr;
                if let Some(d) = list.iter().find(|d| d.label == s.label) {
                    s.name.clone_from(&d.name);
                }
                (list, None)
            }
            Err(e) => (Vec::new(), Some(failure_text(&e))),
        };
    }

    /// Takes the answers of the receiver to the changes asked for. After a refused jump of the dial the dial of the window and the tones of
    /// the decoder go back to where the receiver is.
    fn sdr_answers(&mut self) {
        let Some(run) = self.sdr.as_mut() else { return };
        for mut a in run.take_answers() {
            let Some(run) = self.sdr.as_mut() else { return };
            let settings = run.handle.settings();
            if matches!(a.command, cw_sdr::Command::Retune(_)) && a.result.is_err() {
                let dial = run.handle.dial_hz();
                if dial == self.extra.sdr.dial_hz {
                    // received on the old centre after all, or a later jump is on its way with an answer of its own
                    continue;
                }
                name_frequency(&mut a, self.extra.sdr.dial_hz);
                self.extra.sdr.dial_hz = dial;
                let up = run.undo_moves();
                if up != 0.0 {
                    self.shift_spectrum(up);
                }
            }
            self.sdr_answer(&a, &settings);
        }
        // a retune carried out after it had been given up moves the dial without an answer
        if let Some(run) = self.sdr.as_ref().filter(|r| !r.retunes()) {
            self.extra.sdr.dial_hz = run.handle.dial_hz();
        }
    }

    /// One answer of the receiver, in both modes: a refusal is said to the person, and a control that still shows what was asked for
    /// shows what is in force (a driver may also take another gain than asked).
    pub(crate) fn sdr_answer(&mut self, a: &cw_sdr::CommandAnswer, now: &cw_sdr::Settings) {
        match a.command {
            cw_sdr::Command::Gain(g) if self.extra.sdr.gain_db == Some(g) => {
                self.extra.sdr.gain_db = now.gain_db;
            }
            cw_sdr::Command::Agc(on) if self.extra.sdr.device_agc == on => {
                self.extra.sdr.device_agc = now.agc;
            }
            _ => {}
        }
        self.sdr_ui.refused = match &a.result {
            Ok(()) => None,
            Err(why) => Some(fill(txt().sdr_page_failed, &[why])),
        };
    }

    /// Whether a row of the engine's spectrum goes to the picture. With an SDR a row whose audio is not entirely on one axis is left
    /// out, and the first row of a new axis clears the picture, so that no row of the waterfall is on an axis that is not its own.
    pub(crate) fn sdr_row_gate(&mut self, ev: &EngineEvent) -> bool {
        let EngineEvent::Spectrum { time_s, sound, .. } = ev else {
            return true;
        };
        let Some(run) = self.sdr.as_mut() else {
            return true;
        };
        match run.row(*time_s) {
            Row::Drop => {
                self.state.zoomed.hear(sound);
                false
            }
            Row::Accept { fresh, .. } => {
                if fresh {
                    let speed = self.extra.wf_speed_now();
                    self.state.waterfall = crate::waterfall::WfHistory::with_speed(speed);
                    self.state.tracks = cw_engine::waterfall::TrackFinder::default();
                    self.state.zoomed.moved = true;
                }
                true
            }
        }
    }

    /// Moves the dial (the strip, the band buttons, the field).
    pub(crate) fn sdr_set_dial(&mut self, dial_hz: f64) {
        self.sdr_move_dial(dial_hz, 0.0);
    }

    /// [`CwApp::sdr_set_dial`] by a caller that moves the tones of the decoder down by `shift` with it.
    pub(crate) fn sdr_move_dial(&mut self, dial_hz: f64, shift: f64) {
        if self.extra.sdr.mode == sdr::MODE_BAND {
            self.band_set_centre(dial_hz);
            self.sdr_ui.dial_edit = None;
            self.sdr_ui.dial_note = None;
            return;
        }
        self.extra.sdr.dial_hz = dial_hz;
        if let Some(run) = self.sdr.as_mut() {
            run.set_dial(dial_hz, shift);
            if !run.retunes() {
                // done at once; otherwise the words of an older refusal stay until the answer, so that the strip does not jump
                self.sdr_ui.refused = None;
            }
        }
        self.sdr_ui.dial_edit = None;
        self.sdr_ui.dial_note = None;
    }

    /// "Tune radio here" with an SDR in the receiver mode: the dial moves so that the signal under the click lands on the listening tone
    /// (`dial + tone - 600 Hz`, as the page does); the decoder's tracks and window follow by the same step, as after a radio tuning.
    /// Whether the dial was asked to move.
    pub(crate) fn sdr_tune_here(&mut self, audio_hz: f64) -> bool {
        let Some(run) = self.sdr.as_ref() else {
            return false;
        };
        if self.extra.sdr.mode == sdr::MODE_BAND {
            return false;
        }
        let step = audio_hz - SDR_LISTEN_TONE_HZ;
        let target = run.handle.dial_hz() + step;
        if !(100_000.0..=60_000_000.0).contains(&target) {
            self.rig_note = Some((txt().rig_refuse_range.to_string(), Instant::now()));
            return false;
        }
        self.sdr_move_dial(target, step);
        self.shift_spectrum(-step);
        true
    }

    /// Starts or stops the recording of the raw IQ stream.
    pub(crate) fn toggle_sdr_recording(&mut self) {
        let Some(run) = self.sdr.as_mut() else { return };
        if run.rec.is_some() {
            run.handle.record_stop();
            run.rec = None;
            return;
        }
        let dir = crate::recording::recordings_dir();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .ok();
        let mut xattr = std::collections::BTreeMap::new();
        xattr.insert("source".to_string(), "cw-app sdr".to_string());
        let cfg = cw_sdr::record::RecorderConfig {
            dir,
            sample_rate: run.rate,
            center_hz: run.status.settings.center_hz,
            start_unix: now,
            name: Box::new(|unix, center| {
                // YYYYMMDDTHHMMSSZ_<Hz>_iq.wav, the name the recorder of the project uses
                let stamp = crate::recording::utc_stamp(unix as u64).replace('-', "T");
                format!("{stamp}Z_{:.0}_iq.wav", center)
            }),
            xattr,
        };
        match run.handle.record_start(cfg) {
            Ok(v) => run.rec = Some(v),
            Err(e) => self.ui_error = Some(e),
        }
    }

    /// The strip under the top bar while an SDR runs: the dial and the bands, the radio frequency of the tuned tone, the state of the
    /// receiver, the overload light and the recording.
    pub(crate) fn sdr_strip(&mut self, ui: &mut egui::Ui) {
        let Some(run) = self.sdr.as_ref() else { return };
        let (status, rate, name, rec) = (
            run.status.clone(),
            run.rate,
            run.name.clone(),
            run.rec.as_ref().map(|v| v.state()),
        );
        let comma = crate::strings::lang().decimal_comma();
        let mut set: Option<f64> = None;
        let mut toggle_rec = false;
        ui.horizontal_wrapped(|ui| {
            // a label moves to the next row as a whole instead of breaking in the middle
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label(txt().sdr_dial);
            let shown = self
                .sdr_ui
                .dial_edit
                .clone()
                .unwrap_or_else(|| sdr::dial_text(self.extra.sdr.dial_hz, comma));
            let mut text = shown;
            let field = ui
                .add(egui::TextEdit::singleline(&mut text).desired_width(90.0))
                .on_hover_text(txt().sdr_dial_tip);
            if field.has_focus() || field.changed() {
                self.sdr_ui.dial_edit = Some(text.clone());
            }
            // Enter or a click elsewhere takes what was typed (the page does the same); Escape drops it
            if field.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                match read_dial(&text) {
                    Ok(hz) => set = Some(hz),
                    Err(note) => self.sdr_ui.dial_note = Some(note),
                }
            } else if field.lost_focus() {
                self.sdr_ui.dial_edit = None;
            }
            if ui
                .small_button("−")
                .on_hover_text("−1 kHz (PgDn, Shift: −10 kHz)")
                .clicked()
            {
                set = Some(self.extra.sdr.dial_hz - 1000.0);
            }
            if ui
                .small_button("+")
                .on_hover_text("+1 kHz (PgUp, Shift: +10 kHz)")
                .clicked()
            {
                set = Some(self.extra.sdr.dial_hz + 1000.0);
            }
            for (band, hz) in sdr::BANDS {
                if ui.small_button(band).clicked() {
                    set = Some(hz);
                }
            }
            if let Some(n) = &self.sdr_ui.dial_note {
                ui.colored_label(self.theme.warn, n);
            }
            let tone = self.decoded_tone_hz();
            let tone_rf = sdr::rf_of_tone(self.extra.sdr.dial_hz, tone);
            let text = fill(
                txt().sdr_rf,
                &[&format!("{tone:.0}"), &sdr::dial_text(tone_rf, comma)],
            );
            strip_line(ui, body_width(ui, &text));
            ui.label(text);
            let who = shown_name(&name);
            let colour = status_colour(&self.theme, status.link);
            let text = fill(
                txt().sdr_status,
                &[who, &format!("{}", rate / 1000), link_text(status.link)],
            );
            strip_line(ui, body_width(ui, &text));
            ui.colored_label(colour, text);
            if status.overload {
                ui.colored_label(self.theme.error, txt().overload)
                    .on_hover_text(txt().sdr_overload_tip);
            }
            let label = if rec.is_some() {
                txt().sdr_rec_stop
            } else {
                txt().sdr_rec
            };
            let pad = 2.0 * ui.spacing().button_padding.x;
            strip_line(ui, body_width(ui, label) + pad);
            if ui.button(label).on_hover_text(txt().sdr_rec_tip).clicked() {
                toggle_rec = true;
            }
            if let Some(r) = &rec {
                ui.label(fill(
                    txt().sdr_rec_state,
                    &[&megabytes(r.frames).to_string()],
                ));
            }
            // last, so that nothing moves aside for it; a long text of a driver goes on in the next row
            let lost = status.counters.lost_frames + status.counters.ring_drops;
            let holes = status.counters.overflows + status.counters.ring_drops;
            let lossy = self.sdr_ui.lost_watch.look(holes, self.state.stream_time_s);
            if lost > 0 {
                lost_part(ui, &self.theme, lost, rate, lossy);
            }
            if let Some(n) = &self.sdr_ui.refused {
                let text = egui::RichText::new(n).color(self.theme.warn);
                ui.add(egui::Label::new(text).wrap());
            }
        });
        if let Some(hz) = set {
            self.sdr_set_dial(hz);
        }
        if toggle_rec {
            self.toggle_sdr_recording();
        }
    }

    /// The name of the chosen receiver.
    pub(crate) fn sdr_device_name(&self) -> String {
        let (s, devices) = (&self.extra.sdr, &self.sdr_ui.devices);
        if s.device == sdr::DEMO {
            return txt().sdr_demo.to_string();
        }
        if s.label.is_empty() {
            let first = devices.first();
            return first.map_or_else(|| txt().sdr_src_sdr.to_string(), |d| d.name.clone());
        }
        let chosen = devices.iter().find(|d| d.label == s.label);
        chosen.map_or_else(|| s.receiver().to_string(), |d| d.name.clone())
    }

    /// Whether the chosen receiver is among those of the last search (with no choice the first of them is opened).
    fn sdr_chosen_is_listed(&self) -> bool {
        let s = &self.extra.sdr;
        let listed = |d: &DeviceLine| d.label == s.label;
        s.device == sdr::HELPER && (s.label.is_empty() || self.sdr_ui.devices.iter().any(listed))
    }

    /// What the last search found and what is still to do, in one line of the width there is; `None` when there is nothing to say (any more).
    /// `source`: the tab has the choice of the source, which picking a receiver does not change.
    fn found_line(&mut self, ui: &egui::Ui, source: bool) -> Option<String> {
        let frame = ui.ctx().cumulative_frame_nr();
        match self.sdr_ui.found {
            Found::No => return None,
            Found::Drawn(at) if frame > at + 1 => {
                self.sdr_ui.found = Found::No;
                return None;
            }
            _ => self.sdr_ui.found = Found::Drawn(frame),
        }
        let s = &self.extra.sdr;
        let names: Vec<&str> = (self.sdr_ui.devices.iter())
            .map(|d| d.name.as_str())
            .collect();
        let chosen = self.sdr_chosen_is_listed();
        let mut to_do = String::new();
        if !chosen {
            to_do = format!(" \u{b7} {}", txt().sdr_found_pick);
        }
        if source && !s.use_sdr {
            let set = fill(
                txt().sdr_found_source,
                &[txt().sdr_source, txt().sdr_src_sdr],
            );
            to_do = format!("{to_do} \u{b7} {set}");
        }
        let room = ui.available_width();
        let line = |what: &str| format!("{}{to_do}", fill(txt().sdr_found, &[what]));
        let fits = |t: &String| body_width(ui, t) <= room;
        let all = names.join(", ");
        // the names, else their number, or the one name without its end: a receiver is known by the maker and the model
        let shorter = (8..all.chars().count())
            .rev()
            .map(|n| {
                let start: String = all.chars().take(n).collect();
                format!("{}\u{2026}", start.trim_end())
            })
            .filter(|_| names.len() == 1);
        let mut tries = std::iter::once(all.clone())
            .chain((names.len() > 1).then(|| names.len().to_string()))
            .chain(shorter)
            .map(|what| line(&what));
        tries.find(fits).or_else(|| Some(line(&all)))
    }

    /// The choice of the receiver with the button that looks for them again, and what came of that. `locked`: why it cannot be changed now;
    /// `source` as in [`CwApp::found_line`].
    fn sdr_device_row(&mut self, ui: &mut egui::Ui, locked: Option<&str>, source: bool) {
        let before = (self.extra.sdr.device.clone(), self.extra.sdr.label.clone());
        ui.add_enabled_ui(locked.is_none(), |ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().sdr_receiver);
                let shown = self.sdr_device_name();
                egui::ComboBox::from_id_salt("sdr-device")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(self.extra.sdr.device == sdr::DEMO, txt().sdr_demo)
                            .clicked()
                        {
                            self.extra.sdr.device = sdr::DEMO.into();
                        }
                        for d in self.sdr_ui.devices.clone() {
                            let on = self.extra.sdr.device == sdr::HELPER
                                && self.extra.sdr.label == d.label;
                            if ui.selectable_label(on, &d.name).clicked() {
                                self.extra.sdr.device = sdr::HELPER.into();
                                self.extra.sdr.label = d.label.clone();
                                self.extra.sdr.name = d.name.clone();
                            }
                        }
                    });
                // the receiver is open while the decoder runs, and a second helper on it would fight for it: the whole row is locked
                let searching = self.sdr_ui.search.is_some();
                // during a search it only looks off: a disabled button would lose the focus and its place in the Tab order
                let button = ui.scope(|ui| {
                    if searching {
                        ui.multiply_opacity(ui.visuals().disabled_alpha());
                    }
                    ui.button(txt().refresh)
                });
                let mut refresh = button.inner;
                if let Some(why) = locked {
                    refresh = refresh.on_disabled_hover_text(why);
                }
                if refresh.clicked() && !searching {
                    self.sdr_ui.note = None;
                    self.sdr_ui.found = Found::No;
                    self.sdr_ui.search = Some(sdr::start_search(
                        &self.extra.sdr,
                        self.exe_dir.as_deref(),
                        self.hello_wait(),
                    ));
                    ui.ctx().request_repaint_after(SEARCH_POLL);
                }
                // its place is there always: neither the row nor the window gets wider when it turns
                let size = ui.text_style_height(&egui::TextStyle::Body);
                let (_, wheel) = ui.allocate_space(egui::Vec2::splat(size));
                if searching {
                    egui::Spinner::new().paint_at(ui, wheel);
                }
            });
        });
        // one line of its own for the words (beside the button they do not fit in most languages), there always, so that nothing below moves
        if self.sdr_ui.search.is_some() {
            ui.label(txt().sdr_searching);
        } else if let Some(n) = &self.sdr_ui.note {
            ui.colored_label(self.theme.warn, n);
        } else if let Some(found) = self.found_line(ui, source) {
            ui.add(egui::Label::new(found).truncate());
        } else {
            let line = ui.text_style_height(&egui::TextStyle::Body);
            ui.allocate_space(egui::vec2(0.0, line));
        }
        if before != (self.extra.sdr.device.clone(), self.extra.sdr.label.clone()) {
            self.ears_forget_clock();
            // the line goes when nothing is left to do: with the Demo, or when the source does not have to be set
            let s = &self.extra.sdr;
            if s.device == sdr::DEMO || !source || s.use_sdr {
                self.sdr_ui.found = Found::No;
            }
        }
    }

    /// The sample rate and the gain.
    fn sdr_rate_gain_rows(&mut self, ui: &mut egui::Ui, locked: bool) {
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().sdr_rate).on_hover_text(txt().sdr_rate_tip);
                for r in sdr::RATES {
                    ui.selectable_value(&mut self.extra.sdr.rate, r, format!("{}", r / 1000));
                }
                ui.label("kS/s");
            });
        });
        ui.horizontal(|ui| {
            field_label(ui, txt().sdr_gain);
            let mut set = self.extra.sdr.gain_db.is_some();
            if ui.checkbox(&mut set, "").changed() {
                self.extra.sdr.gain_db = set.then_some(30.0);
            }
            match self.extra.sdr.gain_db.as_mut() {
                Some(g) => {
                    ui.add(egui::Slider::new(g, 0.0..=60.0));
                }
                None => {
                    ui.weak(txt().sdr_gain_keep);
                }
            }
        });
    }

    /// The section of the SDR in the background on the tab "Radio" (FUNC2.12): the switch, the receiver, the state and its clock.
    pub(crate) fn ears_section(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.separator();
        ui.strong(txt().ears_title);
        let before = self.extra.sdr.clone();
        ui.checkbox(&mut self.extra.sdr.ears, txt().ears_enable)
            .on_hover_text(txt().ears_tip);
        let ink = |bad: bool| {
            if bad {
                self.theme.warn
            } else {
                self.theme.text_dim
            }
        };
        // a receiver of the whole band is a help in most contests: said beside the switch, as with the spots
        ui.colored_label(ink(self.extra.sdr.ears), txt().ears_category);
        let state = self.ears_state();
        if let Some(e) = &state {
            ui.colored_label(ink(e.bad), &e.text);
        }
        if self.extra.sdr.use_sdr {
            return;
        }
        // the receiver is open while it listens: a second helper on it would fight for it
        let locked = self.ears.run.is_some();
        if locked {
            ui.weak(txt().ears_locked);
        }
        self.sdr_device_row(ui, locked.then_some(txt().ears_locked), false);
        self.sdr_rate_gain_rows(ui, locked);
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().sdr_max_tracks);
                let band = self.extra.sdr.band_preference();
                if ui
                    .add(egui::Slider::new(&mut self.extra.sdr.max_tracks, 1..=32))
                    .changed()
                    && self.extra.sdr.band_max_tracks.is_none()
                {
                    self.extra.sdr.band_max_tracks = Some(band);
                }
            });
        });
        // nothing of the clock before there is something to compare
        let (clock, new) = self.ears_clock_text();
        if !new || self.ears.view.heard.is_some() {
            let ink = if new {
                self.theme.warn
            } else {
                self.theme.text_dim
            };
            ui.colored_label(ink, clock);
        }
        let forget = !new && {
            let b = ui.button(txt().ears_clock_forget);
            b.on_hover_text(txt().ears_clock_forget_tip).clicked()
        };
        if forget {
            self.ears_forget_clock();
        }
        if self.extra.sdr != before {
            self.extra.sdr = self.extra.sdr.clone().sanitized();
            self.sdr_send_gain(&before);
        }
    }

    /// A change of the gain or the AGC reaches the receiver that runs, in either mode or in the background.
    fn sdr_send_gain(&mut self, before: &SdrSettings) {
        let now = &self.extra.sdr;
        let gain = now
            .gain_db
            .filter(|_| now.gain_db != before.gain_db)
            .map(cw_sdr::Command::Gain);
        let agc =
            (now.device_agc != before.device_agc).then_some(cw_sdr::Command::Agc(now.device_agc));
        for c in gain.into_iter().chain(agc) {
            if let Some(run) = &self.sdr {
                run.handle.command(c.clone());
            }
            if let Some(run) = &self.band {
                run.command(c.clone());
            }
            if let Some(run) = &self.ears.run {
                run.command(c);
            }
        }
    }

    /// The tab "SDR" of the settings.
    pub(crate) fn tab_sdr(&mut self, ui: &mut egui::Ui) {
        let locked = self.receiving() || self.starting();
        let before = self.extra.sdr.clone();
        ui.horizontal(|ui| {
            field_label(ui, txt().sdr_source);
            let mut on = self.extra.sdr.use_sdr;
            ui.add_enabled_ui(!locked, |ui| {
                ui.selectable_value(&mut on, false, txt().sdr_src_card);
                ui.selectable_value(&mut on, true, txt().sdr_src_sdr);
            });
            if on && !self.extra.sdr.use_sdr && self.sdr_chosen_is_listed() {
                self.sdr_ui.found = Found::No;
            }
            self.extra.sdr.use_sdr = on;
        });
        if locked {
            ui.weak(txt().device_locked_tip);
        }
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().sdr_mode).on_hover_text(txt().sdr_mode_tip);
                let mode = &mut self.extra.sdr.mode;
                ui.selectable_value(
                    mode,
                    sdr::MODE_RECEIVER.to_string(),
                    txt().sdr_mode_receiver,
                );
                ui.selectable_value(mode, sdr::MODE_BAND.to_string(), txt().sdr_mode_band);
            });
            if self.extra.sdr.mode == sdr::MODE_BAND {
                ui.horizontal(|ui| {
                    let label = field_label(ui, txt().sdr_max_tracks);
                    let budget = cw_iq::capacity::Budget::band(cw_iq::capacity::local_cores());
                    let mut automatic = self.extra.sdr.band_preference() == 0;
                    let mut value = self.extra.sdr.band_limit();
                    let (auto, most) = (budget.default.to_string(), budget.max.to_string());
                    let tip = crate::strings::fill(txt().sdr_max_tracks_tip, &[&auto, &most]);
                    let check = ui.checkbox(&mut automatic, txt().wf_auto_label);
                    if check.on_hover_text(&tip).changed() {
                        self.extra.sdr.band_max_tracks = Some(if automatic { 0 } else { value });
                        value = self.extra.sdr.band_limit();
                    }
                    let slider = ui
                        .add_enabled(!automatic, egui::Slider::new(&mut value, 1..=budget.max))
                        .labelled_by(label.id);
                    // the slider is off while the number is automatic: that is when the question comes
                    if slider
                        .on_hover_text(&tip)
                        .on_disabled_hover_text(&tip)
                        .changed()
                    {
                        self.extra.sdr.band_max_tracks = Some(value);
                    }
                });
                ui.horizontal(|ui| {
                    field_label(ui, txt().tab_decoder);
                    // not `group::pick`: a click on the lit one is a choice too
                    let lit = usize::from(self.extra.sdr.band_rtty);
                    let mut group = crate::group::Group::new(Some(lit));
                    let mut chosen = None;
                    for (rtty, name) in [(false, "CW"), (true, "RTTY")] {
                        if group.button(ui, true, name).clicked() {
                            chosen = Some(rtty);
                        }
                    }
                    let arrow = group.arrow_choice(ui, &[true, true]).map(|i| i == 1);
                    if let Some(rtty) = chosen.or(arrow) {
                        self.choose_band_emission(rtty);
                    }
                });
            }
        });
        self.sdr_device_row(ui, locked.then_some(txt().device_locked_tip), true);
        // the dial
        ui.horizontal(|ui| {
            let band = self.extra.sdr.mode == sdr::MODE_BAND;
            ui.label(if band {
                txt().band_centre
            } else {
                txt().sdr_dial
            });
            let comma = crate::strings::lang().decimal_comma();
            let mut text = self
                .sdr_ui
                .dial_edit
                .clone()
                .unwrap_or_else(|| sdr::dial_text(self.extra.sdr.dial_hz, comma));
            let r = ui
                .add(egui::TextEdit::singleline(&mut text).desired_width(100.0))
                .on_hover_text(txt().sdr_dial_tip);
            if r.has_focus() || r.changed() {
                self.sdr_ui.dial_edit = Some(text.clone());
            }
            if r.lost_focus() {
                match read_dial(&text) {
                    Ok(hz) => self.sdr_set_dial(hz),
                    Err(note) => {
                        self.sdr_ui.dial_note = Some(note);
                        self.sdr_ui.dial_edit = None;
                    }
                }
            }
            if let Some(n) = &self.sdr_ui.dial_note {
                ui.colored_label(self.theme.warn, n);
            }
        });
        self.sdr_rate_gain_rows(ui, locked);
        // a live preference (not a change of the input device): it can be switched while the SDR runs, as on the page
        if self.extra.sdr.mode != sdr::MODE_BAND {
            // it needs a link to a radio: without one the box is greyed (the hover text says what it needs)
            let linked = self.rig.is_some();
            ui.add_enabled(
                linked,
                egui::Checkbox::new(&mut self.extra.sdr.follow_rig, txt().sdr_follow_rig),
            )
            .on_hover_text(txt().sdr_follow_rig_tip)
            .on_disabled_hover_text(txt().sdr_follow_rig_tip);
        }
        ui.checkbox(&mut self.extra.sdr.device_agc, txt().sdr_device_agc);
        ui.checkbox(&mut self.extra.sdr.audio_agc, txt().sdr_audio_agc);
        if let Some(n) = &self.sdr_ui.refused {
            ui.colored_label(self.theme.warn, n);
        }
        egui::CollapsingHeader::new(txt().advanced)
            .id_salt("sdr-advanced")
            .default_open(self.advanced_open)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    field_label(ui, txt().sdr_antenna);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.extra.sdr.antenna)
                            .desired_width(120.0),
                    );
                });
                // a path of the helper is a developer's override (debug builds only): a settings file must never name a program to run
                #[cfg(debug_assertions)]
                ui.horizontal(|ui| {
                    field_label(ui, txt().sdr_helper);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.extra.sdr.helper_path)
                            .hint_text(txt().sdr_helper_default)
                            .desired_width(260.0),
                    );
                });
                // the driver setting (bias tee) has no effect yet (the helper takes none): it is not shown in a release, so that no
                // switch says "switch it on" and does nothing (T44.14); it comes back with the helper that takes it (T44.8)
                #[cfg(debug_assertions)]
                {
                    ui.separator();
                    ui.label(txt().sdr_driver_head);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sdr_ui.driver_text)
                            .hint_text("key=value")
                            .desired_width(200.0),
                    );
                    ui.colored_label(self.theme.warn, txt().sdr_driver_warn);
                    ui.checkbox(&mut self.sdr_ui.driver_ok, txt().sdr_driver_confirm);
                    ui.weak(txt().sdr_driver_later);
                }
            });
        if self.extra.sdr != before {
            self.extra.sdr = self.extra.sdr.clone().sanitized();
        }
        // a change of the gain or the AGC reaches a running receiver
        self.sdr_send_gain(&before);
    }
}

/// Whether the settings ask for the SDR; with another source nothing of the SDR is touched (threshold U1c).
pub fn sdr_wanted(s: &SdrSettings) -> bool {
    s.use_sdr && s.mode != sdr::MODE_BAND
}

/// Whether the settings ask for the band mode of the SDR.
pub fn band_wanted(s: &SdrSettings) -> bool {
    s.use_sdr && s.mode == sdr::MODE_BAND
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::settings::Settings;
    use crate::statusbar::LevelWord;
    use std::cell::Cell;
    use std::time::Duration;

    /// U24/U12: the status of the SDR at rest is not a warning in any palette and stays readable (4.5:1); every state of the link
    /// that is not running keeps the warning colour.
    #[test]
    fn the_sdr_status_at_rest_is_not_a_warning_in_any_palette() {
        use crate::theme::{contrast_ratio, Theme};
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let c = status_colour(&t, LinkState::Running);
            let r = contrast_ratio(c, t.bg_panel);
            eprintln!("sdr status at rest: {r:.2}:1 (dark={})", t.dark);
            assert_ne!(c, t.warn);
            assert!(r >= 4.5, "{c:?} on {:?}", t.bg_panel);
            for s in [
                LinkState::Connecting,
                LinkState::NotResponding,
                LinkState::Reconnecting,
                LinkState::Ended,
            ] {
                assert_eq!(status_colour(&t, s), t.warn);
            }
        }
    }

    pub(crate) fn app_in(dir: &str, settings: Settings) -> CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-sdr-{}-{dir}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        CwApp::with_settings(settings, d.join("settings.json"))
    }

    pub(crate) fn sdr_settings() -> Settings {
        let mut s = Settings::default();
        s.sdr.use_sdr = true;
        s
    }

    fn pump(app: &mut CwApp, ms: u64) {
        let ctx = egui::Context::default();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(ms) {
            app.drain_while_hidden(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_sdr_starts_feeds_the_picture_follows_the_dial_and_stops_clean() {
        let mut app = app_in("life", sdr_settings());
        app.start();
        app.wait_for_start();
        assert!(app.worker.is_some(), "{:?}", app.ui_error);
        assert!(app.sdr.is_some() && app.capture.is_none());
        assert!(app.live_source());
        let t0 = Instant::now();
        while app.state.waterfall.version() == 0 && t0.elapsed() < Duration::from_secs(10) {
            pump(&mut app, 50);
        }
        assert!(
            app.state.waterfall.version() > 0,
            "no row reached the picture"
        );
        let before = app.state.waterfall.version();
        // the dial moves: the picture starts over on the new axis (its history is new), the rows go on
        app.sdr_set_dial(7_031_000.0);
        let t1 = Instant::now();
        while app.sdr.as_ref().unwrap().picture_dial_hz() != Some(7_031_000.0)
            && t1.elapsed() < Duration::from_secs(10)
        {
            pump(&mut app, 50);
        }
        let run = app.sdr.as_ref().unwrap();
        assert_eq!(run.picture_dial_hz(), Some(7_031_000.0));
        assert!(run.rows_dropped >= 1, "no row straddled the change");
        assert!(
            app.state.waterfall.version() < before + 500,
            "the picture was not started over"
        );
        app.stop();
        assert!(app.worker.is_none() && app.sdr.is_none() && !app.live_source());
        assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    }

    /// T44.41: the cable of the receiver falls out for 5 s in the middle of what a station sends. What was read before keeps its hour, the text after it
    /// begins a paragraph with the hour of the clock, a line parts the two, and the journal and the spots have the same hours.
    #[test]
    fn the_hours_after_an_outage_of_the_receiver_are_those_of_the_clock() {
        const AWAY: Duration = Duration::from_secs(5);
        let rate = 96_000;
        let mut settings = sdr_settings();
        settings.decoder_single = "classic".into();
        settings.decoder_multi = "classic".into();
        let mut app = app_in("outage", settings);
        let dir = cw_testkit::temp_dir().join(format!("cw-app-outage-log-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        app.extra.session_log = true;
        app.extra.session_dir = dir.to_str().unwrap().into();
        let dial = app.extra.sdr.dial_hz;
        let center = cw_sdr::rx::center_for(dial);
        let runs = cw_sdr::morse_runs("CQ DE DL1ABC DL1ABC K", 30.0, 1.0, rate).unwrap();
        let (mut opened, mut free) = (0, None);
        let factory: cw_sdr::DeviceFactory = Box::new(move || {
            opened += 1;
            let at = *free.get_or_insert_with(|| Instant::now() + Duration::from_secs(9) + AWAY);
            if opened > 1 && Instant::now() < at {
                return Err(cw_sdr::DeviceError::Disconnected);
            }
            let faults = cw_sdr::SimFaults {
                disconnect_at: (opened == 1).then_some(9 * u64::from(rate)),
                ..cw_sdr::SimFaults::default()
            };
            let scene = cw_sdr::SimScene {
                seed: 5,
                noise: 0.01,
                tones: vec![cw_sdr::SimTone {
                    rf_hz: dial + 600.0,
                    amp: 0.3,
                    on_frames: 0,
                    off_frames: 0,
                    runs: runs.clone(),
                }],
                rates: vec![rate],
            };
            Ok(Box::new(
                cw_sdr::SimDevice::new(scene, faults).realtime(true),
            ))
        });
        let of = cw_sdr::Settings {
            center_hz: center,
            sample_rate: rate,
            gain_db: None,
            agc: false,
            antenna: None,
        };
        let cfg = cw_sdr::ReceiverConfig {
            reconnect_min: Duration::from_millis(100),
            reconnect_max: Duration::from_millis(100),
            ..cw_sdr::ReceiverConfig::default()
        };
        let rx = cw_sdr::Receiver::spawn(factory, of, cfg).unwrap();
        let source = cw_sdr::rx::SdrAudioSource::new(rx, dial, true).unwrap();
        let run = sdr::SdrRun::new(source.handle(), "Test".into(), rate, dial, true);
        let made = Made::new(app.engine_config(cw_sdr::rx::AUDIO_RATE)).unwrap();
        app.start_sdr_opened(Box::new(source), run, made);
        assert!(app.worker.is_some(), "{:?}", app.ui_error);
        let start = app.utc_anchor.clone().unwrap().at(0.0);
        // (hour by the clock of the window, wall clock) when each new letter is seen
        let (mut seen, mut lag) = (0, Vec::new());
        // how much an age of the window is off the clock of the computer, for a moment at 2 s of the sound
        let mut off: Vec<(f64, f64)> = Vec::new();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(24) {
            pump(&mut app, 50);
            app.drain_events();
            let now = app.state.stream_time_s;
            if now > 3.0 {
                let clock = app.utc_anchor.as_ref().unwrap();
                let age = crate::app::system_unix_s().unwrap() - clock.at(2.0);
                off.push((t0.elapsed().as_secs_f64(), app.ages().of(2.0, now) - age));
            }
            let letters: Vec<f64> = (app.state.channels.iter())
                .flat_map(|c| c.chars.iter().map(|x| x.time_s))
                .collect();
            if letters.len() > seen {
                seen = letters.len();
                let t = letters.into_iter().fold(0.0, f64::max);
                let hour = app.utc_anchor.as_ref().unwrap().at(t);
                lag.push((t, crate::app::system_unix_s().unwrap() - hour));
            }
        }
        let clock = app.utc_anchor.clone().unwrap();
        let back = clock.next_break(0.0).expect("the receiver came back");
        assert!(off.len() > 100, "{}", off.len());
        assert!(off.iter().all(|(_, d)| d.abs() < 1.8), "{off:?}");
        assert_eq!(clock.at(3.0), start + 3.0, "an old hour stays");
        assert!(
            clock.at(back + 1.0) - (start + back + 1.0) > 0.5,
            "{clock:?}"
        );
        let old = lag.iter().filter(|(t, _)| *t < back).count();
        assert!(old > 3 && lag.len() - old > 3, "{lag:?}");
        // the letters come after they were sent: what is late is the decoder, the same before and after; the letter that the outage cut
        // comes when there is sound again and keeps the hour at which it was sent
        let late = |t: f64| {
            if t > back - 2.5 && t < back {
                AWAY.as_secs_f64()
            } else {
                0.0
            }
        };
        assert!(
            lag.iter().all(|(t, l)| (-0.5..2.0 + late(*t)).contains(l)),
            "{lag:?}"
        );
        assert_eq!(app.state.dividers.len(), 1);
        assert!(app.state.dividers[0].text.contains("Test"));
        app.stop();
        let log = std::fs::read_dir(&dir)
            .unwrap()
            .flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap())
            .map(|f| f.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "jsonl"))
            .unwrap();
        let log = std::io::BufReader::new(std::fs::File::open(log).unwrap());
        let records = cw_engine::eventlog::read_log(log).unwrap();
        let anchors = cw_engine::eventlog::anchors(&records);
        for t in [3.0, back + 3.0] {
            let unix = cw_engine::eventlog::stream_to_unix(&anchors, t).unwrap();
            assert!((unix - clock.at(t)).abs() < 0.6, "{t} {unix} {clock:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// T44.41: Stop while the receiver is away does not make anything on the screen younger; the next source counts from its own start.
    #[test]
    fn stop_while_the_receiver_is_away_keeps_the_ages() {
        let mut app = app_in("stop-away", sdr_settings());
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        pump(&mut app, 300);
        assert_eq!(app.away_s, 0.0);
        app.away_s = 36.0;
        let seen = app.ages().of(0.0, app.state.stream_time_s);
        app.stop();
        pump(&mut app, 100);
        let after = app.ages().of(0.0, app.state.stream_time_s);
        // (the sound that was on its way still came in)
        assert!((0.0..2.0).contains(&(after - seen)), "{seen} {after}");
        assert_eq!(app.away_s, 36.0);
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        pump(&mut app, 100);
        assert_eq!(app.away_s, 0.0, "the same receiver is here again");
        app.away_s = 36.0;
        app.sdr = None; // what runs now is no receiver
        app.outage_step(1.0);
        assert_eq!(app.away_s, 0.0);
        app.stop();
    }

    /// Runs frames of the window until the receiver has answered `n` changes (the answers are taken in `sdr_tick`).
    fn answered(app: &mut CwApp, n: usize) {
        let ctx = egui::Context::default();
        let t0 = Instant::now();
        while app.sdr.as_ref().unwrap().handle.answers_after(0).len() < n {
            assert!(t0.elapsed() < Duration::from_secs(10), "no answer");
            pump(app, 20);
        }
        app.sdr_tick(&ctx);
    }

    #[test]
    fn a_refused_dial_is_said_and_the_window_goes_back_to_the_one_received() {
        let mut app = app_in("refused", sdr_settings());
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        let dial = app.extra.sdr.dial_hz;
        let tone = app.freq_hz;
        // a station heard before the jump: the engine closes its channel when the tones leave the band, and finds it again after the refusal
        let (channel, freq_hz, time_s) = (900, 700.0, 0.0);
        app.apply_event(EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s,
        });
        let mut said = cw_core::token::encode("CQ CQ DE DL5QSL DL5QSL K").unwrap();
        said.push(cw_core::token::SPACE);
        for (i, token) in said.into_iter().enumerate() {
            let ch = cw_core::decoder::DecodedChar::new(token, 1.0 + 0.1 * i as f64, 0.9);
            app.apply_event(EngineEvent::Char { channel, ch });
        }
        // the Demo receives up to 30 MHz: a jump that takes the tones along, as "Tune radio here" does
        let step = 50.0e6 - dial;
        app.sdr_tune_here(step + SDR_LISTEN_TONE_HZ);
        assert_eq!(app.extra.sdr.dial_hz, 50.0e6);
        let time_s = 5.0;
        app.apply_event(EngineEvent::ChannelClosed { channel, time_s });
        answered(&mut app, 1);
        app.apply_event(EngineEvent::ChannelOpened {
            channel: 901,
            freq_hz,
            time_s,
        });
        let labels = app.channel_call_labels();
        assert!(
            labels.contains(&(901, "CQ DL5QSL".to_string())),
            "{labels:?}"
        );
        assert_eq!(app.extra.sdr.dial_hz, dial);
        assert_eq!(app.sdr.as_ref().unwrap().handle.dial_hz(), dial);
        assert!((app.freq_hz - tone).abs() < 1e-3 && (app.sent_freq_hz - tone).abs() < 1e-3);
        let said = app.sdr_ui.refused.clone().expect("the refusal is said");
        assert!(said.contains("out of range"), "{said}");
        assert!(said.contains("50000"), "the frequency asked for: {said}");
        // a change that is accepted takes the words away, not before its answer
        app.sdr_set_dial(14_030_000.0);
        assert!(app.sdr_ui.refused.is_some());
        answered(&mut app, 2);
        assert!(app.sdr_ui.refused.is_none());
        assert_eq!(app.extra.sdr.dial_hz, 14_030_000.0);
        app.stop();
        // a refusal is not why the receiver ended
        assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    }

    #[test]
    fn the_gain_and_the_agc_of_the_window_become_those_in_force() {
        let mut app = app_in("inforce", sdr_settings());
        let now = cw_sdr::Settings {
            center_hz: 7.0e6,
            sample_rate: 96_000,
            gain_db: Some(20.0),
            agc: false,
            antenna: None,
        };
        let answer = |command, result: Result<(), &str>| cw_sdr::CommandAnswer {
            id: 1,
            command,
            result: result.map_err(str::to_string),
        };
        // refused, or taken with another value: the slider shows what the receiver has
        app.extra.sdr.gain_db = Some(35.0);
        app.sdr_answer(&answer(cw_sdr::Command::Gain(35.0), Ok(())), &now);
        assert_eq!(app.extra.sdr.gain_db, Some(20.0));
        app.extra.sdr.device_agc = true;
        app.sdr_answer(&answer(cw_sdr::Command::Agc(true), Err("none")), &now);
        assert!(!app.extra.sdr.device_agc);
        assert!(app.sdr_ui.refused.as_deref().unwrap().ends_with("none"));
        // an answer to an older position of a slider that is still moving does not pull it back
        app.extra.sdr.gain_db = Some(31.0);
        app.sdr_answer(&answer(cw_sdr::Command::Gain(30.0), Ok(())), &now);
        assert_eq!(app.extra.sdr.gain_db, Some(31.0));
    }

    /// A rigctld stand-in: the frequency (the answer to `f`) can be changed through the shared cell, the PTT is off.
    fn radio_stand_in(freq: std::sync::Arc<std::sync::Mutex<String>>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            l.set_nonblocking(true).unwrap();
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                let Ok((mut c, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                c.set_nonblocking(false).unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let reply = match line.trim_end() {
                        "f" => format!("{}\n", freq.lock().unwrap()),
                        "m" => "CW\n500\n".to_string(),
                        "t" => "0\n".to_string(),
                        _ => "RPRT -1\n".to_string(),
                    };
                    if c.write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        addr
    }

    #[test]
    fn an_sdr_gives_the_window_its_own_exact_frequency_as_a_source() {
        let mut app = app_in("qrg", sdr_settings());
        // no radio at all: the reading is the SDR's, a tone's radio frequency is the dial plus the tone
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        let dial = app.sdr.as_ref().unwrap().handle.dial_hz();
        let r = app.rig_reading().expect("a reading from the SDR");
        assert!(!r.stale() && r.typed);
        assert!((r.state.freq_hz - (dial + SDR_LISTEN_TONE_HZ)).abs() < 1e-6);
        let rf = cw_rig::audio_to_rf(&r.state, 750.0, &app.rig_convention()).unwrap();
        assert!((rf - (dial + 750.0)).abs() < 1e-6, "{rf}");
        assert!(app.rig_status_text().contains("SDR"));
        // the band mode has no single dial: the SDR is no source of the window then
        app.extra.sdr.mode = sdr::MODE_BAND.into();
        assert!(app.rig_reading().is_none());
        app.extra.sdr.mode = sdr::MODE_RECEIVER.into();
        app.stop();
        assert!(app.rig_reading().is_none());
    }

    #[test]
    fn the_dial_follows_the_radio_and_the_tracks_move_with_it() {
        let freq = std::sync::Arc::new(std::sync::Mutex::new("7030000".to_string()));
        let mut s = sdr_settings();
        s.rig_source = "rigctld".into();
        s.rig_addr = radio_stand_in(freq.clone());
        s.sdr.follow_rig = true;
        let mut app = app_in("follow", s);
        let ctx = egui::Context::default();
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        // the signal of the radio (CW display, pitch 600 as the default) lands at the listening tone: dial = displayed - 600
        let t0 = Instant::now();
        let want = |app: &CwApp| app.sdr.as_ref().unwrap().handle.dial_hz();
        while (want(&app) - 7_029_400.0).abs() > 0.5 && t0.elapsed() < Duration::from_secs(10) {
            app.sync_rig(&ctx);
            pump(&mut app, 50);
        }
        assert!((want(&app) - 7_029_400.0).abs() < 0.5, "{}", want(&app));
        // the PTT of the radio is read, the reading of the window keeps the SDR's frequency
        let r = app.rig_reading().unwrap();
        assert!((r.state.freq_hz - 7_030_000.0).abs() < 0.5);
        assert_eq!(r.state.ptt, Some(false));
        assert!(!r.typed, "the PTT is read live from a radio");
        // the operator turns the knob: the dial goes after it
        *freq.lock().unwrap() = "7031500".to_string();
        let t1 = Instant::now();
        while (want(&app) - 7_030_900.0).abs() > 0.5 && t1.elapsed() < Duration::from_secs(10) {
            app.sync_rig(&ctx);
            pump(&mut app, 50);
        }
        assert!((want(&app) - 7_030_900.0).abs() < 0.5, "{}", want(&app));
        // back from a station (FUNC2.13): in the mode "One" the window listens at the listening tone, not where the station went
        app.freq_hz = 900.0;
        app.sent_freq_hz = 900.0;
        app.mode = crate::settings::ModeChoice::Single;
        *freq.lock().unwrap() = "7031000".to_string();
        app.arrived_home(7_031_000.0);
        assert!(app.relisten);
        let t0 = Instant::now();
        while app.relisten && t0.elapsed() < Duration::from_secs(10) {
            app.sync_rig(&ctx);
            pump(&mut app, 50);
        }
        assert!((app.freq_hz - SDR_LISTEN_TONE_HZ).abs() < 1e-9);
        // between two moves of the radio the operator's own dial stays
        app.sdr_set_dial(7_033_000.0);
        pump(&mut app, 600);
        app.sync_rig(&ctx);
        assert!((want(&app) - 7_033_000.0).abs() < 0.5, "{}", want(&app));
        // the setting off: the dial stays where the operator put it
        app.extra.sdr.follow_rig = false;
        *freq.lock().unwrap() = "7040000".to_string();
        pump(&mut app, 600);
        app.sync_rig(&ctx);
        assert!((want(&app) - 7_033_000.0).abs() < 0.5);
        app.stop();
    }

    /// FUNC2.7: the dial of the SDR moves under a station that was read: the key does not send the radio to where the station is not.
    #[test]
    fn the_key_does_not_go_by_a_dial_that_moved_after_the_station_was_read() {
        let freq = std::sync::Arc::new(std::sync::Mutex::new("7030000".to_string()));
        let mut s = sdr_settings();
        s.rig_source = "rigctld".into();
        s.rig_addr = radio_stand_in(freq);
        s.rig_tune = true;
        let mut app = app_in("tune-next-sdr", s);
        let ctx = egui::Context::default();
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        app.sdr_set_dial(7_029_400.0);
        let t0 = Instant::now();
        while app.radio_reading().is_none() && t0.elapsed() < Duration::from_secs(5) {
            app.sync_rig(&ctx);
            pump(&mut app, 50);
        }
        // the engine of the simulated receiver writes to the board too: only the station of the test is asked for
        app.state.radar_on = true;
        app.state
            .radar
            .on_opened(900, 640.0, app.state.stream_time_s);
        let mut t = app.state.stream_time_s;
        for c in "CQ TEST DL1ABC TEST ".chars() {
            let token = match c {
                ' ' => cw_core::token::SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            let ch = crate::state::tests::ch(token, t);
            app.state.radar.on_char(900, &ch);
            t += 0.05;
        }
        app.state.stream_time_s = t;
        app.radar_frame();
        app.next_drawn = None; // it is on the screen for a while
        assert_eq!(app.state.sap.queue().view().next_station(), Some(900));
        let why = |app: &mut CwApp| {
            app.rig_tune_next(true);
            app.rig_note.take().map(|n| n.0)
        };
        app.sdr_set_dial(7_030_400.0);
        assert_eq!(why(&mut app).as_deref(), Some(txt().rig_refuse_heard));
        // back where it was read: 7029.4 + 0.64 kHz
        app.sdr_set_dial(7_029_400.0);
        assert_eq!(why(&mut app), None);
        let p = app.rig_pending.expect("asked for");
        assert!((p.plan.target_hz - 7_030_040.0).abs() < 1e-6, "{p:?}");
        assert!(
            p.plan.shift_audio_hz.abs() < 1e-9,
            "the tones are the SDR's"
        );
        app.stop();
    }

    #[test]
    fn a_missing_helper_is_a_message_and_nothing_runs() {
        let mut s = sdr_settings();
        s.sdr.device = sdr::HELPER.into();
        s.sdr.helper_path = "/nonexistent/cw-sdr-soapy".into();
        let mut app = app_in("nohelper", s);
        app.start();
        app.wait_for_start();
        assert!(app.worker.is_none() && app.sdr.is_none());
        assert_eq!(app.ui_error.as_deref(), Some(txt().sdr_no_helper));
    }

    #[test]
    fn with_another_source_the_helper_is_never_looked_for() {
        // U1c: the settings window, with the SDR tab open, a whole session of a file: no look for the helper, no process
        let mut app = app_in("untouched", Settings::default());
        sdr::HELPER_TOUCHES.with(|c| c.set(0));
        app.settings_open = true;
        app.settings_tab = crate::settings_ui::SettingsTab::Sdr;
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.main_layout(ui, app.effective_decoder());
            });
            out.textures_delta.clear();
        }
        let wav = cw_testkit::temp_dir().join(format!("cw-app-sdr-u1c-{}.wav", std::process::id()));
        cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 8000], 8000).unwrap();
        app.wav_path = wav.to_str().unwrap().into();
        app.start_file();
        app.wait_for_engine();
        pump(&mut app, 200);
        app.stop();
        std::fs::remove_file(&wav).ok();
        assert_eq!(sdr::HELPER_TOUCHES.with(Cell::get), 0);
        assert!(app.sdr_ui.search.is_none());
        assert!(app.sdr.is_none());
    }

    #[test]
    fn the_overload_light_of_the_sdr_is_the_overload_of_the_window() {
        let mut app = app_in("overload", sdr_settings());
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        // a full-scale tone is not what the demo makes (its tones are weak), so the light is lit by the state
        assert!(!app.overload_now());
        // the level control is wide open until it has heard something: its first peak at full scale is no overload and not too loud
        let word = |app: &CwApp| app.level_word_now();
        (app.state.stream_time_s, app.state.overload_until_s) = (1.0, 3.0);
        app.state.input_peak_dbfs = 0.0;
        assert!(app.level_held() && !app.overload_now());
        assert_eq!(word(&app), Some(LevelWord::Good));
        // without the level control the sound is as loud as the input
        app.sdr.as_mut().unwrap().agc = false;
        assert!(app.overload_now());
        assert_eq!(word(&app), Some(LevelWord::Loud));
        app.sdr.as_mut().unwrap().agc = true;
        app.sdr.as_mut().unwrap().status.overload = true;
        assert!(app.overload_now());
        // a receiver that is gone is not overdriven: its link says what is the matter
        app.sdr.as_mut().unwrap().status.link = LinkState::Reconnecting;
        assert!(!app.overload_now());
        app.stop();
    }

    #[test]
    fn the_strip_and_the_tab_draw_for_a_running_sdr() {
        let mut app = app_in("draw", sdr_settings());
        app.start();
        app.wait_for_start();
        pump(&mut app, 300);
        app.settings_open = true;
        app.settings_tab = crate::settings_ui::SettingsTab::Sdr;
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.main_layout(ui, app.effective_decoder());
        });
        out.textures_delta.clear();
        app.stop();
    }

    /// T67.33b: the strip names the Demo in the language of the window, also when that changes while it runs (with `--sdr` the reception starts
    /// before the language is set).
    #[test]
    fn the_strip_names_the_demo_in_the_language_of_the_window() {
        use crate::strings::{with_lang, Lang};
        let mut app = app_in("demo-name", sdr_settings());
        with_lang(Lang::Pl, || {
            app.start();
            app.wait_for_start();
        });
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        for l in [Lang::Pl, Lang::En, Lang::De] {
            let texts = with_lang(l, || {
                crate::band_ui::texts_of(1600.0, |ui| app.sdr_strip(ui))
            });
            let name = l.strings().sdr_demo;
            assert!(texts.iter().any(|t| t.contains(name)), "{l:?}: {texts:?}");
        }
        app.stop();
    }

    /// T67.33b: the frequency of the status bar is the one of the signal that is decoded, as the strip and the reading say, not the dial
    /// and a tone of 600 Hz.
    #[test]
    fn the_status_bar_says_the_frequency_of_the_decoded_tone() {
        let mut app = app_in("qrg-tone", sdr_settings());
        app.start();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        let dial = app.sdr.as_ref().unwrap().handle.dial_hz();
        for tone in [600.0, 700.0, 850.0] {
            app.freq_hz = tone;
            let said = app.rig_status_text();
            let rf = crate::rig::khz_text(sdr::rf_of_tone(dial, tone));
            assert!(said.contains(&rf), "{tone}: {said}, not {rf}");
        }
        // with several signals the field of the tone is off: its old value is nobody's
        app.mode = crate::settings::ModeChoice::Multi;
        assert!((app.decoded_tone_hz() - SDR_LISTEN_TONE_HZ).abs() < 1e-9);
        let said = app.rig_status_text();
        let rf = crate::rig::khz_text(sdr::rf_of_tone(dial, SDR_LISTEN_TONE_HZ));
        assert!(said.contains(&rf), "{said}, not {rf}");
        app.mode = crate::settings::ModeChoice::Single;
        // in RTTY it is the mark, in the strip too (the page has it in both)
        app.extra.rtty_enabled = true;
        let mark = app.extra.rtty.mark_hz();
        assert_eq!(app.decoded_tone_hz(), mark);
        let rf = sdr::rf_of_tone(dial, mark);
        let said = app.rig_status_text();
        assert!(said.contains(&crate::rig::khz_text(rf)), "{said}");
        let strip = crate::band_ui::texts_of(1600.0, |ui| app.sdr_strip(ui));
        let rf = sdr::dial_text(rf, crate::strings::lang().decimal_comma());
        assert!(strip.iter().any(|t| t.contains(&rf)), "{strip:?}, not {rf}");
        app.stop();
    }

    /// T44.37: the search for receivers, with a stand-in helper that answers only when the test lets it.
    #[cfg(unix)]
    mod search {
        /// T44.38: the start of a receiver, with the same stand-in.
        mod start;

        use super::*;
        use crate::strings::{with_lang, Lang};
        use cw_sdr::proto::{encode_text, DeviceEntry, FrameKind, Hello, Reply, PROTO};
        use std::path::{Path, PathBuf};

        /// How long a test waits for what must come (the lock of the helpers is one for all the tests that run at once).
        const LONG: Duration = Duration::from_secs(60);

        /// The stand-in: notes its start in `started` and a second one beside it in `overlap`; lists its devices once `gate`
        /// exists. While `hold-hello` or `hold-open` exists it does not greet or does not open.
        const SCRIPT: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
echo x >> started
[ -e running ] && kill -0 "$(cat running)" 2>/dev/null && echo x >> overlap
echo $$ > running
i=0
while [ -e hold-hello ] && [ $i -lt 2400 ]; do sleep 0.05; i=$((i+1)); done
cat hello.bin
while read -r line; do
  case "$line" in
    *'"list"'*)
      i=0
      while [ ! -e gate ] && [ $i -lt 2400 ]; do sleep 0.05; i=$((i+1)); done
      cat list.bin ;;
    *'"open"'*)
      i=0
      while [ -e hold-open ] && [ $i -lt 2400 ]; do sleep 0.05; i=$((i+1)); done
      cat opened.bin
      [ -e frames.bin ] && cat frames.bin ;;
    *) cat ok.bin ;;
  esac
done
rm running
"#;

        struct StandIn(PathBuf);

        impl StandIn {
            fn new(name: &str, answer: Reply) -> StandIn {
                let d = cw_testkit::temp_dir()
                    .join(format!("cw-app-search-{}-{name}", std::process::id()));
                std::fs::remove_dir_all(&d).ok();
                std::fs::create_dir_all(&d).unwrap();
                let frame = |file: &str, kind, text: String| {
                    let mut b = Vec::new();
                    encode_text(&mut b, kind, &text);
                    std::fs::write(d.join(file), b).unwrap();
                };
                let hello = Hello {
                    proto: PROTO.into(),
                    helper: "stand-in".into(),
                };
                let json = |r: &Reply| serde_json::to_string(r).unwrap();
                frame(
                    "hello.bin",
                    FrameKind::Hello,
                    serde_json::to_string(&hello).unwrap(),
                );
                let settings = cw_sdr::Settings {
                    center_hz: sdr::center_for(sdr::DEFAULT_DIAL_HZ),
                    sample_rate: 96_000,
                    gain_db: None,
                    agc: false,
                    antenna: None,
                };
                let opened = Reply::Opened {
                    name: "Stand-in A".into(),
                    settings,
                };
                frame("list.bin", FrameKind::Reply, json(&answer));
                frame("opened.bin", FrameKind::Reply, json(&opened));
                frame(
                    "ok.bin",
                    FrameKind::Reply,
                    json(&Reply::Ok { settings: None }),
                );
                // written by another process: a file this one has open for writing could not be started while another test forks
                let done = std::process::Command::new("sh")
                    .args([
                        "-c",
                        r#"printf '%s' "$1" > "$2" && chmod +x "$2""#,
                        "sh",
                        SCRIPT,
                    ])
                    .arg(d.join("helper"))
                    .status()
                    .unwrap();
                assert!(done.success());
                StandIn(d)
            }

            fn helper(&self) -> String {
                self.0.join("helper").to_str().unwrap().into()
            }

            fn hold(&self, what: &str) {
                std::fs::write(self.0.join(format!("hold-{what}")), "").unwrap();
            }

            fn let_go(&self, what: &str) {
                std::fs::remove_file(self.0.join(format!("hold-{what}"))).unwrap();
            }

            /// The stand-in answers with a fault: `what` = `list` or `opened`. The answer it had is in `good.bin`.
            fn fault(&self, what: &str, message: &str) {
                let message = message.into();
                let text = serde_json::to_string(&Reply::Error { message }).unwrap();
                let mut b = Vec::new();
                encode_text(&mut b, FrameKind::Reply, &text);
                let file = self.0.join(format!("{what}.bin"));
                std::fs::rename(&file, self.0.join("good.bin")).unwrap();
                std::fs::write(file, b).unwrap();
            }

            /// The stand-in gives a second of samples after it has opened, and then nothing.
            fn gives_samples(&self) {
                let block = [(0.1, 0.0); 4096];
                let mut b = Vec::new();
                for n in 0..24 {
                    let format = cw_sdr::proto::SampleFormat::Cs16;
                    cw_sdr::proto::encode_data(&mut b, n * 4096, format, &block);
                }
                std::fs::write(self.0.join("frames.bin"), b).unwrap();
            }

            /// The receiver is pulled out: the helper that runs ends without a word.
            fn unplug(&self) {
                let pid = std::fs::read_to_string(self.0.join("running")).unwrap();
                let done = std::process::Command::new("sh")
                    .args(["-c", r#"kill -9 "$1""#, "sh", pid.trim()])
                    .status()
                    .unwrap();
                assert!(done.success());
            }

            /// Whether the helper that was started last is gone.
            fn gone(&self) -> bool {
                let Ok(pid) = std::fs::read_to_string(self.0.join("running")) else {
                    return true;
                };
                !Path::new("/proc").join(pid.trim()).exists()
            }

            fn let_answer(&self) {
                std::fs::write(self.0.join("gate"), "").unwrap();
            }

            fn count(&self, file: &str) -> usize {
                std::fs::read_to_string(self.0.join(file)).map_or(0, |t| t.lines().count())
            }
        }

        fn two_devices() -> Reply {
            let dev = |x: &str| DeviceEntry {
                label: format!("stand:{x}"),
                name: format!("Stand-in {x}"),
            };
            Reply::List {
                devices: vec![dev("A"), dev("B")],
            }
        }

        /// The window with the SDR tab of the settings open.
        struct Window {
            app: CwApp,
            ctx: egui::Context,
            size: egui::Vec2,
            texts: Vec<(String, egui::Rect)>,
            /// The texts drawn paler than usual.
            pale: Vec<String>,
        }

        impl Window {
            fn new(name: &str, helper: &StandIn) -> Window {
                let mut s = sdr_settings();
                s.sdr.device = sdr::HELPER.into();
                s.sdr.helper_path = helper.helper();
                let mut app = app_in(&format!("search-{name}"), s);
                app.settings_open = true;
                app.settings_tab = crate::settings_ui::SettingsTab::Sdr;
                let ctx = egui::Context::default();
                crate::glyphs::install(&ctx);
                let mut w = Window {
                    app,
                    ctx,
                    size: egui::vec2(1000.0, 900.0),
                    texts: Vec::new(),
                    pale: Vec::new(),
                };
                w.frames(3);
                w
            }

            fn frame(&mut self, events: Vec<egui::Event>) {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                    events,
                    ..Default::default()
                };
                let app = &mut self.app;
                let mut out = self.ctx.run_ui(input, |ui| {
                    app.drain_while_hidden(ui.ctx());
                    app.main_layout(ui, app.effective_decoder());
                });
                out.textures_delta.clear();
                self.pale = (out.shapes.iter())
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t)
                            if t.fallback_color != egui::Color32::PLACEHOLDER
                                && !t.fallback_color.is_opaque() =>
                        {
                            Some(t.galley.text().to_string())
                        }
                        _ => None,
                    })
                    .collect();
                self.texts = (out.shapes.iter())
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => {
                            let cut = if t.galley.elided { " (cut)" } else { "" };
                            Some((
                                format!("{}{cut}", t.galley.text()),
                                t.visual_bounding_rect(),
                            ))
                        }
                        _ => None,
                    })
                    .collect();
            }

            fn frames(&mut self, n: usize) {
                for _ in 0..n {
                    self.frame(Vec::new());
                }
            }

            /// Where a text of the settings is drawn (the last one: the settings are over the window).
            fn at(&self, text: &str) -> Option<egui::Rect> {
                let found = self.texts.iter().rev().find(|(t, _)| t == text);
                found.map(|(_, r)| *r)
            }

            fn click(&mut self, text: &str) {
                let pos = self
                    .at(text)
                    .unwrap_or_else(|| panic!("{text}: {:?}", self.texts));
                let pos = pos.center();
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                };
                self.frame(vec![egui::Event::PointerMoved(pos)]);
                self.frame(vec![button(true)]);
                self.frame(vec![button(false)]);
            }

            fn until(&mut self, what: &str, done: impl Fn(&CwApp) -> bool) {
                let t0 = Instant::now();
                while !done(&self.app) {
                    assert!(t0.elapsed() < LONG, "{what}");
                    self.frame(Vec::new());
                    std::thread::sleep(Duration::from_millis(5));
                }
                self.frames(2);
            }

            fn until_answered(&mut self) {
                self.until("no answer of the search", |a| a.sdr_ui.search.is_none());
            }
        }

        fn wait_for(what: &str, done: impl Fn() -> bool) {
            let t0 = Instant::now();
            while !done() {
                assert!(t0.elapsed() < LONG, "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// T44.36: the check box and the slider of the number of decoders say on hover what Auto is on this computer and the most.
        #[test]
        fn the_number_of_decoders_of_the_band_explains_itself() {
            let budget = cw_iq::capacity::Budget::band(cw_iq::capacity::local_cores());
            let (auto, most) = (budget.default.to_string(), budget.max.to_string());
            let helper = StandIn::new("tip", two_devices());
            let mut w = Window::new("tip", &helper);
            w.app.extra.sdr.mode = sdr::MODE_BAND.into();
            w.ctx.all_styles_mut(|s| {
                s.interaction.tooltip_delay = 0.0;
                s.interaction.show_tooltips_only_when_still = false;
            });
            w.frames(3);
            let tip = crate::strings::fill(txt().sdr_max_tracks_tip, &[&auto, &most]);
            let said = |w: &Window| w.texts.iter().any(|(t, _)| *t == tip);
            assert!(!said(&w));
            // the check box, then the slider beside it, which is off while the number is automatic
            let check = w.at(txt().wf_auto_label).unwrap();
            let slider = egui::pos2(check.right() + 30.0, check.center().y);
            for pos in [check.center(), slider] {
                w.frame(vec![egui::Event::PointerMoved(egui::pos2(2.0, 2.0))]);
                w.frames(3);
                assert!(!said(&w), "{pos:?}");
                w.frame(vec![egui::Event::PointerMoved(pos)]);
                w.frames(3);
                assert!(said(&w), "{pos:?}: {:?}", w.texts);
            }
        }

        #[test]
        fn the_window_works_while_receivers_are_looked_for() {
            let helper = StandIn::new("works", two_devices());
            let mut w = Window::new("works", &helper);
            w.app.sdr_ui.note = Some("an old note".into());
            w.frames(1);
            assert!(w.at("an old note").is_some());
            let chosen = w.app.extra.sdr.clone();
            // the helper answers only after `let_answer`, so a click that waited for it would come back without a search
            w.click(txt().refresh);
            assert!(w.app.sdr_ui.search.is_some() && w.app.sdr_ui.devices.is_empty());
            w.frames(1);
            assert!(w.at(txt().sdr_searching).is_some(), "{:?}", w.texts);
            assert!(w.at("an old note").is_none());
            wait_for("the helper did not start", || helper.count("started") == 1);
            // the button is off, the rest of the tab is not
            w.click(txt().refresh);
            w.click("192");
            assert_eq!(w.app.extra.sdr.rate, 192_000);
            assert!(w.app.sdr_ui.search.is_some());
            helper.let_answer();
            w.until_answered();
            let names = |a: &CwApp| -> Vec<String> {
                a.sdr_ui.devices.iter().map(|d| d.name.clone()).collect()
            };
            assert_eq!(names(&w.app), ["Stand-in A", "Stand-in B"]);
            assert!(w.app.sdr_ui.note.is_none() && w.at(txt().sdr_searching).is_none());
            assert_eq!(helper.count("started"), 1, "the second click started one");
            // the chosen receiver is the one from before
            let now = &w.app.extra.sdr;
            assert_eq!((&now.device, &now.label), (&chosen.device, &chosen.label));
            // a second search after the first
            w.click(txt().refresh);
            assert!(w.app.sdr_ui.search.is_some());
            w.until_answered();
            assert_eq!(names(&w.app).len(), 2);
            assert_eq!(helper.count("started"), 2);
            assert_eq!(helper.count("overlap"), 0);
        }

        /// The keyboard stays on the button: a search neither takes the focus away nor starts a second one.
        #[test]
        fn the_button_keeps_the_focus_during_a_search() {
            let helper = StandIn::new("focus", two_devices());
            let mut w = Window::new("focus", &helper);
            let key = |pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            };
            let enter = |w: &mut Window| {
                w.frame(vec![key(true)]);
                w.frame(vec![key(false)]);
            };
            let focus = |w: &Window| w.ctx.memory(|m| m.focused());
            // the first search, by the mouse, tells which widget the button is
            helper.let_answer();
            w.click(txt().refresh);
            let hit = w.ctx.viewport(|v| v.interact_widgets.clicked);
            let id = hit.expect("the button was clicked");
            w.until_answered();
            std::fs::remove_file(helper.0.join("gate")).unwrap();
            w.ctx.memory_mut(|m| m.request_focus(id));
            w.frames(2);
            assert_eq!(focus(&w), Some(id));
            enter(&mut w);
            assert!(w.app.sdr_ui.search.is_some());
            w.frames(2);
            assert_eq!(focus(&w), Some(id), "the search took the focus");
            let pale = |w: &Window| w.pale.iter().any(|t| t == txt().refresh);
            assert!(pale(&w), "the button does not look off");
            wait_for("the helper did not start", || helper.count("started") == 2);
            enter(&mut w);
            w.click(txt().refresh);
            assert_eq!(focus(&w), Some(id));
            helper.let_answer();
            w.until_answered();
            assert_eq!(helper.count("started"), 2, "a press started a second one");
            assert!(!pale(&w));
            assert_eq!(focus(&w), Some(id));
            enter(&mut w);
            assert!(
                w.app.sdr_ui.search.is_some(),
                "Enter starts the next search"
            );
            w.until_answered();
            assert_eq!(helper.count("started"), 3);
        }

        #[test]
        fn no_receiver_and_a_failure_are_said_as_before() {
            let none = Reply::List {
                devices: Vec::new(),
            };
            let bad = Reply::Error {
                message: "the driver is broken".into(),
            };
            for (name, answer, said) in [
                ("none", none, txt().sdr_no_device),
                ("bad", bad, "the driver is broken"),
            ] {
                let helper = StandIn::new(name, answer);
                helper.let_answer();
                let mut w = Window::new(name, &helper);
                w.app.sdr_ui.devices = vec![DeviceLine {
                    label: "old".into(),
                    name: "old".into(),
                }];
                w.click(txt().refresh);
                w.until_answered();
                let note = w.app.sdr_ui.note.clone().unwrap();
                assert!(note.contains(said), "{note}");
                assert!(w.app.sdr_ui.devices.is_empty());
            }
            let helper = StandIn::new("gone", two_devices());
            let mut w = Window::new("gone", &helper);
            w.app.extra.sdr.helper_path = "/nonexistent/helper".into();
            w.click(txt().refresh);
            w.until_answered();
            assert_eq!(w.app.sdr_ui.note.as_deref(), Some(txt().sdr_no_helper));
        }

        #[test]
        fn the_answer_is_taken_with_the_settings_closed() {
            let helper = StandIn::new("closed", two_devices());
            let mut w = Window::new("closed", &helper);
            w.click(txt().refresh);
            w.app.settings_open = false;
            w.frames(2);
            assert!(w.app.sdr_ui.search.is_some());
            helper.let_answer();
            w.until_answered();
            assert_eq!(w.app.sdr_ui.devices.len(), 2);
        }

        #[test]
        fn a_start_during_the_search_waits_for_it_and_works() {
            let helper = StandIn::new("start", two_devices());
            let mut w = Window::new("start", &helper);
            w.click(txt().refresh);
            wait_for("the helper did not start", || helper.count("started") == 1);
            let gate = helper.0.join("gate");
            let later = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                std::fs::write(gate, "").unwrap();
            });
            w.app.start();
            w.app.wait_for_start();
            later.join().unwrap();
            assert!(w.app.sdr.is_some(), "{:?}", w.app.ui_error);
            assert_eq!(w.app.input_name, "Stand-in A");
            w.until_answered();
            assert_eq!(w.app.sdr_ui.devices.len(), 2);
            assert_eq!(helper.count("started"), 2);
            assert_eq!(helper.count("overlap"), 0, "two helpers at a time");
            // while the receiver is open the button is off and says why
            let started = helper.count("started");
            w.click(txt().refresh);
            assert!(w.app.sdr_ui.search.is_none());
            w.ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
            let tip = |w: &Window| {
                let tips = w.texts.iter().filter(|(t, _)| t == txt().device_locked_tip);
                tips.count()
            };
            let row = tip(&w);
            w.until("no tip", |_| true);
            w.frames(3);
            assert!(tip(&w) >= row.max(1), "{:?}", w.texts);
            assert_eq!(helper.count("started"), started);
            w.app.stop();
        }

        /// The search moves nothing and widens nothing, in every language, also where a scaled screen leaves few points.
        #[test]
        fn the_search_does_not_move_the_settings() {
            let helper = StandIn::new("still", two_devices());
            for lang in Lang::ALL {
                with_lang(lang, || {
                    let mut w = Window::new("still", &helper);
                    let long = "SDRplay Dev0 RSP1A 2105012345 (USB 3.0)";
                    for size in [egui::vec2(1366.0, 768.0), egui::vec2(780.0, 439.0)] {
                        for (device, label) in [(sdr::DEMO, ""), (sdr::HELPER, long)] {
                            w.size = size;
                            w.app.extra.sdr.device = device.into();
                            w.app.extra.sdr.label = label.into();
                            w.frames(4);
                            let id = egui::Id::unique("settings-modal-rect");
                            let place = |w: &Window| {
                                let modal = w.ctx.data(|d| d.get_temp::<egui::Rect>(id));
                                let texts = [txt().refresh, txt().sdr_dial].map(|s| w.at(s));
                                [modal, texts[0], texts[1]].map(Option::unwrap)
                            };
                            let before = place(&w);
                            let (_answer, search) = mpsc::channel();
                            w.app.sdr_ui.search = Some(search);
                            w.frames(4);
                            for (now, old) in place(&w).into_iter().zip(before) {
                                let moved =
                                    (now.min - old.min).length() + (now.max - old.max).length();
                                assert!(
                                    moved < 0.5,
                                    "{lang:?} {size:?} {device}: {old:?} to {now:?}"
                                );
                            }
                            // the words are there and whole
                            assert!(w.at(txt().sdr_searching).is_some(), "{lang:?} {size:?}");
                            w.app.sdr_ui.search = None;
                        }
                    }
                });
            }
        }

        #[test]
        fn a_search_is_counted_as_a_look_for_the_helper() {
            sdr::HELPER_TOUCHES.with(|c| c.set(0));
            let gone = Path::new("/nonexistent-dir");
            let answer = sdr::start_search(&SdrSettings::default(), Some(gone), cw_sdr::REPLY_WAIT);
            assert_eq!(answer.recv().unwrap(), Err(Fault::NoHelper));
            assert_eq!(sdr::HELPER_TOUCHES.with(Cell::get), 1);
        }
    }
}
