//! The status bar (T15.4): input, model, TNC, overruns and the two error fields.

use crate::app::CwApp;
use crate::rxstate::{rec_label, rx_state, rx_tip, rx_word, RxInputs, RxState};
use crate::settings::ModeChoice;
use crate::settings_ui::truncate_chars;
use crate::strings::{fill, s as txt};
use cw_engine::DecoderKind;
use cw_engine::FileControl;

/// Longest error text drawn in the bar; the tooltip carries all of it.
pub const ERROR_CHARS: usize = 70;
/// Longest text the bar repeats of what was copied, characters.
pub const COPIED_CHARS: usize = 60;
/// The word of the link to the repository (T39.68): a proper name, the same in every language.
pub const REPO_WORD: &str = "GitHub";
/// The free space on both sides of the link to the repository, points: that before the time.
pub const REPO_GAP: f32 = 16.0;

/// The peak (dBFS) above which the level is "too loud": the meter's advice is to keep the peaks below -6 dBFS (T39.46).
pub const LOUD_DBFS: f32 = -6.0;
/// The peak (dBFS) below which the level is "too quiet" once it has been so for [`QUIET_AFTER_S`] (T23.13).
pub const QUIET_DBFS: f32 = -40.0;
/// How long the peak stays below [`QUIET_DBFS`] before the word "too quiet" shows, seconds.
pub const QUIET_AFTER_S: f64 = 5.0;
/// The peak (dBFS) of a silent input: the meter's floor (T23.5).
pub const SILENT_DBFS: f32 = -100.0;
/// The highest peak (dBFS) that is shown while the program holds the level of the sound itself; below [`LOUD_DBFS`] (T44.38).
pub const HELD_MAX_DBFS: f32 = -7.0;

/// The peak as the meter and the words show it. The level control of a receiver is wide open until it has heard something, so its first samples are
/// at full scale whatever comes from the antenna: with `held` such a peak is not "too loud". The receiver has its own light for its input.
pub fn shown_peak(peak_dbfs: f32, held: bool) -> f32 {
    if held {
        peak_dbfs.min(HELD_MAX_DBFS)
    } else {
        peak_dbfs
    }
}

/// The level in words (T39.46).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelWord {
    /// No sound at all for [`QUIET_AFTER_S`] seconds.
    Silent,
    /// Too quiet for [`QUIET_AFTER_S`] seconds.
    Quiet,
    /// Neither too quiet nor too loud.
    Good,
    /// Peaks above [`LOUD_DBFS`], or the overload light.
    Loud,
}

/// When the input's peak was last above the quiet and the silent limits (the window's clock, seconds). The update loop keeps it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LevelClock {
    /// Last time the peak was at or above [`QUIET_DBFS`] (or nothing ran).
    pub above_quiet_s: f64,
    /// Last time the peak was above [`SILENT_DBFS`] (or nothing ran).
    pub above_silent_s: f64,
}

impl LevelClock {
    /// One frame at `now`: while nothing runs both clocks stay at `now`, so counting starts with the input.
    pub fn tick(&mut self, now: f64, running: bool, peak_dbfs: f32) {
        if !running || peak_dbfs >= QUIET_DBFS {
            self.above_quiet_s = now;
        }
        if !running || peak_dbfs > SILENT_DBFS {
            self.above_silent_s = now;
        }
    }
}

/// The level in words for a running input (`None` without a running input or in the first seconds of silence). Silence for [`QUIET_AFTER_S`] is
/// "no sound" (T67.38a: a cable that is out or the wrong input). Overload and peaks above
/// [`LOUD_DBFS`] are "too loud"; a peak below [`QUIET_DBFS`] for [`QUIET_AFTER_S`] is "too quiet"; otherwise "good".
pub fn level_word(
    running: bool,
    peak_dbfs: f32,
    over: bool,
    clock: &LevelClock,
    now: f64,
) -> Option<LevelWord> {
    if !running {
        return None;
    }
    if peak_dbfs <= SILENT_DBFS && !over {
        return (now - clock.above_silent_s >= QUIET_AFTER_S).then_some(LevelWord::Silent);
    }
    if over || peak_dbfs > LOUD_DBFS {
        return Some(LevelWord::Loud);
    }
    if peak_dbfs < QUIET_DBFS && now - clock.above_quiet_s >= QUIET_AFTER_S {
        return Some(LevelWord::Quiet);
    }
    Some(LevelWord::Good)
}

/// The state of the TNC port as the status bar and the bar say it (T39.46).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TncMark {
    /// The port is open: `● TNC COM16`.
    Open,
    /// The port is not open yet or the other side (N1MM) closed its end while the decoder runs: `◐ TNC COM16: waiting for N1MM`.
    /// Not an error: the decoding goes on and the port is retried by itself.
    Waiting,
    /// The port could not be opened while the decoder runs (an error): `✕ TNC COM16: closed`.
    ClosedWhileRunning,
    /// The port is closed and nothing runs: `○ TNC COM16`.
    Idle,
}

/// The TNC mark for the port's state; `running` is whether the decoder runs and the port was not disconnected on purpose;
/// `failed` is a failure of the port itself (it cannot be opened), not "the other side takes no text".
pub fn tnc_mark(open: bool, running: bool, failed: bool) -> TncMark {
    if open {
        TncMark::Open
    } else if !running {
        TncMark::Idle
    } else if failed {
        TncMark::ClosedWhileRunning
    } else {
        TncMark::Waiting
    }
}

/// The level word of the status bar (T51.9): the same as the compact bar's, except while the reception indicator says "overload"
/// (`▲ Overload` already tells what "level: too loud" would), so the footer does not say the same thing twice.
pub fn level_word_for_footer(rx: RxState, w: Option<LevelWord>) -> Option<LevelWord> {
    if rx == RxState::Overload {
        None
    } else {
        w
    }
}

/// The word of a level (`too quiet`, `good`, `too loud`) in the language of the window.
pub fn level_word_text(w: LevelWord) -> &'static str {
    match w {
        LevelWord::Silent => txt().level_silent,
        LevelWord::Quiet => txt().level_quiet,
        LevelWord::Good => txt().level_good,
        LevelWord::Loud => txt().level_loud,
    }
}

/// The place of the level in the status bar: `level: good`; without any sound the sentence alone says it.
pub fn level_place_text(w: LevelWord) -> String {
    match w {
        LevelWord::Silent => level_word_text(w).to_string(),
        _ => fill(txt().level_status, &[level_word_text(w)]),
    }
}

/// The advice that goes with a level word (too quiet and too loud only): what to turn (T39.46).
pub fn level_word_tip(w: LevelWord) -> Option<&'static str> {
    match w {
        LevelWord::Quiet => Some(txt().level_quiet_tip),
        LevelWord::Loud => Some(txt().level_loud_tip),
        LevelWord::Silent | LevelWord::Good => None,
    }
}

/// The TNC port as it is said in the status bar and the bar: `● TNC COM16`, `✕ TNC COM16: closed`, `○ TNC COM16` (T39.46).
pub fn tnc_label(mark: TncMark, port: &str) -> String {
    let name = fill(txt().tnc_status, &[port]);
    match mark {
        TncMark::Open => format!("● {name}"),
        TncMark::Waiting => format!("◐ {name}: {}", txt().tnc_waiting_word),
        TncMark::ClosedWhileRunning => format!("✕ {name}: {}", txt().tnc_closed_word),
        TncMark::Idle => format!("○ {name}"),
    }
}

/// Name of a model directory path for display (`cw-v1-s-v5`), or the classic label.
pub fn model_label(kind: &DecoderKind) -> String {
    match kind {
        DecoderKind::Neural { model_dir } => model_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        _ => txt().model_classic.to_string(),
    }
}

/// The left edge of the link to the repository (T39.68), `None` when there is no room for it: `used` is where the last row of the bar
/// ends, `limit` how far that row may go, `width` that of the word. The link never moves or cuts anything: it takes only what is left over.
pub fn repo_link_left(used: f32, limit: f32, width: f32) -> Option<f32> {
    let left = limit - width;
    (left >= used + REPO_GAP).then_some(left)
}

/// What the status bar leaves for the window to do after it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StatusBarOut {
    /// "Open as IQ" was clicked (the offer of a two-channel file that plays as audio, T43.2b).
    pub open_as_iq: bool,
    /// The place of the link to the repository, `None` without room for it: [`CwApp::repo_link`] draws it there (T39.68).
    pub repo: Option<egui::Rect>,
}

impl CwApp {
    /// Name of the current channel mode for the bar and the status bar.
    pub(crate) fn mode_label(&self) -> &'static str {
        // an open IQ file and the band mode of the SDR have the many-signals view only (the single-signal and RTTY modes are inactive there)
        // (after Stop too, while its last table is on the screen)
        if self.band_shown() {
            return txt().sdr_mode_band;
        }
        if self.mode_is_fixed() {
            return txt().mode_multi;
        }
        if self.extra.rtty_enabled {
            return txt().mode_rtty;
        }
        match self.mode {
            ModeChoice::Single => txt().mode_single,
            ModeChoice::Multi => txt().mode_multi,
        }
    }

    /// The RTTY receiver as the status bar and the compact bar say it (rate, shift, polarity, mark tone).
    pub(crate) fn rtty_status(&self) -> String {
        rtty_status_text(
            self.extra.rtty.baud,
            self.extra.rtty.shift_hz,
            self.extra.rtty.reverse,
            self.extra.rtty.mark_hz(),
            crate::strings::lang(),
        )
    }

    /// The decoder in the status bar: its model, that of the band mode while the band is received (T67.19) and while its last table is shown.
    pub(crate) fn decoder_shown(&self) -> DecoderKind {
        let of_the_band = self
            .band_shown()
            .then(|| self.model_path(crate::settings::DecoderChoice::NeuralSmall))
            .flatten();
        match of_the_band {
            Some(model_dir) => DecoderKind::Neural { model_dir },
            None => self.effective_decoder(),
        }
    }

    /// Whether a neural decoder reads CW ([`CwApp::decoder_shown`]): the context works with no other one.
    pub(crate) fn neural_shown(&self) -> bool {
        (!self.band_shown() || !self.band_ui.rtty)
            && matches!(self.decoder_shown(), DecoderKind::Neural { .. })
    }

    /// "AFC on" or "AFC off" in CW; `None` in RTTY, whose receiver has no AFC, and in the band mode, which follows every signal by itself.
    pub(crate) fn afc_status_text(&self) -> Option<&'static str> {
        if self.extra.rtty_enabled || self.band_shown() {
            None
        } else if self.extra.afc {
            Some(txt().afc_on)
        } else {
            Some(txt().afc_off)
        }
    }

    /// Whether the program holds the level of the sound itself: a receiver with its level control on.
    pub(crate) fn level_held(&self) -> bool {
        self.sdr.as_ref().is_some_and(|run| run.agc)
    }

    /// The peak of the sound for the meter and the words, dBFS ([`shown_peak`]).
    pub(crate) fn peak_now(&self) -> f32 {
        shown_peak(self.state.input_peak_dbfs, self.level_held())
    }

    /// The level in words now (T39.46): `None` without a running input. A file may be silent for as long as it likes: no input is to blame.
    /// A receiver that brings nothing has no level: the last one is old.
    pub(crate) fn level_word_now(&self) -> Option<LevelWord> {
        if self.link_lost().is_some() {
            return None;
        }
        let running = self.worker.is_some() && self.state.stream_time_s > 0.0;
        level_word(
            running,
            self.peak_now(),
            self.overload_now(),
            &self.level_clock,
            self.ui_time_s,
        )
        .filter(|w| *w != LevelWord::Silent || self.live_source())
    }

    /// The colour of a level word: too quiet is a warning, too loud the error, good the text colour.
    pub(crate) fn level_word_colour(&self, w: LevelWord) -> egui::Color32 {
        match w {
            LevelWord::Silent | LevelWord::Quiet => self.theme.warn,
            LevelWord::Good => self.theme.text,
            LevelWord::Loud => self.theme.error,
        }
    }

    /// What the reception-state indicator reads now (T51.2).
    pub(crate) fn rx_inputs(&self) -> RxInputs {
        let band = self.band.is_some();
        // an IQ file of the wide view that is decoded or played runs without an engine worker (the page: `app.iqRun`)
        let iq = self
            .wide
            .as_ref()
            .is_some_and(|w| w.bar.running() || w.bar.playing);
        // a receiver that is being opened: no sound, and the text in the window is that of an earlier session
        let connecting = self.connecting();
        // the same for a file that is being read while nothing else runs
        let loads = !self.receiving() && self.loading().is_some();
        let running = self.worker.is_some() || band || iq || connecting || loads;
        // the same for one that does not respond or was lost: its last text says nothing about now
        let lost = self.link_lost().is_some();
        RxInputs {
            running,
            file: running && !band && !connecting && !loads && !self.live_source(),
            overload: !lost && (self.overload_now() || (band && self.band_ui.overload)),
            // the band scanner decodes in a thread of its own and feeds no stream time to the window: the stream time and the
            // characters in the window are those of an earlier session, so they say nothing about the band
            quiet_s: if band { 0.0 } else { self.state.quiet_for_s() },
            started: !lost && !loads && (band || self.state.session_begun()),
        }
    }

    /// The tooltip of the reception state: what the state means, or which receiver is being opened or was lost.
    pub(crate) fn rx_tip_shown(&self, rx: RxState) -> String {
        let Some(link) = self.link_lost() else {
            return match self.loading() {
                Some(name) => fill(txt().file_loading_text, &[&name]),
                None => rx_tip(rx).to_string(),
            };
        };
        let name = match (&self.sdr, &self.band) {
            (Some(run), _) => run.name.clone(),
            (None, Some(run)) => run.name.clone(),
            (None, None) => self.sdr_device_name(),
        };
        if name == txt().sdr_src_sdr {
            // no receiver was chosen: its name comes with it
            return txt().sdr_opening.to_string();
        }
        let rate = (self.extra.sdr.rate / 1000).to_string();
        let link = crate::sdr_ui::link_text(link);
        fill(txt().sdr_status, &[&name, &rate, link])
    }

    /// The word of the reception state in the bar: a file that is paused says so, as the page's state does (T55.6), and a receiver that is being
    /// opened or brings nothing too (T44.38). A long file that is being read is said in its place, or beside it while something is received (T44.42).
    pub(crate) fn rx_word_shown(&self, rx: RxState) -> String {
        let word = self.rx_word_now(rx);
        match self.loading() {
            Some(_) if self.receiving() || self.connecting() => {
                format!("{word} \u{b7} {}", txt().file_loading)
            }
            Some(_) => txt().file_loading.to_string(),
            None => word.to_string(),
        }
    }

    fn rx_word_now(&self, rx: RxState) -> &'static str {
        if let Some(link) = self.link_lost() {
            crate::sdr_ui::link_text(link)
        } else if rx == RxState::File && self.file_ctl.as_ref().is_some_and(FileControl::is_paused)
        {
            txt().file_pause
        } else {
            rx_word(rx)
        }
    }

    /// The colour of a reception state: the palette's state colours, the symbol and the word say it too.
    pub(crate) fn rx_colour(&self, s: RxState) -> egui::Color32 {
        match s {
            RxState::Stopped => self.theme.text_dim,
            RxState::File => self.theme.text,
            RxState::Overload => self.theme.error,
            RxState::Waiting => self.theme.warn,
            RxState::Receiving => self.theme.ok,
        }
    }

    /// Whether the text goes to a TNC port: only that of one CW signal does; the band mode sends nothing there (T67.19).
    pub(crate) fn tnc_shown(&self) -> bool {
        let single = self.mode == ModeChoice::Single && !self.extra.rtty_enabled;
        !self.extra.tnc_port.trim().is_empty() && single && self.band.is_none()
    }

    /// The TNC port now: its label and colour (T39.46). A port the user disconnected is not an error.
    pub(crate) fn tnc_state_now(&self) -> (String, egui::Color32) {
        let port = self.extra.tnc_port.trim();
        let running = self.worker.is_some() && !self.tnc_disconnected;
        let failed = self.tnc_error.is_some() && !self.tnc.soft_error();
        let mark = tnc_mark(self.tnc.is_open(), running, failed);
        let colour = match mark {
            TncMark::Open => self.theme.ok,
            TncMark::Waiting => self.theme.warn,
            TncMark::ClosedWhileRunning => self.theme.error,
            TncMark::Idle => self.theme.text_dim,
        };
        (tnc_label(mark, port), colour)
    }

    /// "Time: 12,3 s": the place in the file that plays (or the running time of the capture), with the decimal mark of
    /// the language (L5-3, L5-12). A file started over an earlier capture counts from its own start.
    pub(crate) fn time_status_text(&self) -> String {
        // an open IQ file: the place of its cursor (the file's time), not the time of the window's session
        let t = match self.wide.as_ref().filter(|_| self.wide_view_shown()) {
            // the band mode decodes in a thread of its own: the time of its stream
            _ if self.band_shown() => self.band_ui.time_s,
            Some(w) => w.wf.cursor_s,
            // a file that was jumped in (a seek, or a start past its beginning): the place in the file; else the time of the session
            None if self.file_ctl.as_ref().is_some_and(FileControl::jumped) => {
                self.file_ctl.as_ref().map_or(0.0, FileControl::position_s)
            }
            // a file that waits for Start after Stop: its place, as the bar of the file shows it (T57.1, D4)
            None if self.worker.is_none()
                && self.file_resume.as_ref().is_some_and(|r| !r.ended()) =>
            {
                self.file_resume
                    .as_ref()
                    .map_or(0.0, |r| r.frame as f64 / f64::from(r.rate.max(1)))
            }
            None => self.state.session_time_s(),
        };
        fill(
            txt().time,
            &[&crate::settings_ui::decimal_text_in(
                t,
                1,
                crate::strings::lang(),
            )],
        )
    }

    /// The level in words, with its gap before it and the advice on hover.
    fn level_word_ui(&self, ui: &mut egui::Ui, word: LevelWord) {
        crate::topbar::bar_gap(ui);
        let r = ui.colored_label(self.level_word_colour(word), level_place_text(word));
        if let Some(tip) = level_word_tip(word) {
            r.on_hover_text(tip);
        }
    }

    /// The place of the link to the repository (T39.68) at the right end of the last row of the bar, before the time when that is the row of the
    /// time; `None` when the row has no room for it. `last` is where the last row ends and its middle, `time` the middle of the row of the time and
    /// its width.
    fn repo_place(
        ui: &egui::Ui,
        bar: egui::Rect,
        last: (f32, f32),
        time: (f32, f32),
    ) -> Option<egui::Rect> {
        let height = ui.spacing().interact_size.y;
        let first_row = (last.1 - time.0).abs() < height / 2.0;
        let limit = match first_row {
            true => bar.right() - time.1 - REPO_GAP,
            false => bar.right(),
        };
        let width = crate::topbar::body_width(ui, REPO_WORD);
        let left = repo_link_left(last.0, limit, width)?;
        Some(egui::Rect::from_center_size(
            egui::pos2(left + width / 2.0, last.1),
            egui::vec2(width, height),
        ))
    }

    /// Draws the link to the repository at the place that the status bar kept for it. The window calls it after everything else: `Tab` goes in the
    /// order of the drawing, the bar is drawn before the text and the cards, and the link is to be the last stop.
    pub(crate) fn repo_link(&self, ui: &mut egui::Ui, place: Option<egui::Rect>) {
        let Some(place) = place else {
            return;
        };
        let tip = txt().repo_link_tip;
        let link = egui::Hyperlink::from_label_and_url(REPO_WORD, crate::about::REPO_URL);
        // (a child of its own: the layout of the window does not move for it)
        let link = ui
            .new_child(egui::UiBuilder::new().max_rect(place))
            .put(place, link)
            .on_hover_text(tip);
        link.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, tip));
    }

    /// Draws the status bar, but for the link to the repository: its place is in the answer.
    pub(crate) fn status_bar(&self, ui: &mut egui::Ui) -> StatusBarOut {
        let mut open_as_iq = false;
        // the time stands at the right edge, as the page's (V4); what is left of it never goes over it: what does not fit in one row goes on
        // in the next one, whole
        let time = self.time_status_text();
        let time_ink = ui.visuals().text_color();
        let time_font = egui::TextStyle::Body.resolve(ui.style());
        let time_w = crate::topbar::body_width(ui, &time);
        let bar = ui.available_rect_before_wrap();
        let mut time_y = bar.top() + ui.spacing().interact_size.y / 2.0;
        let left = egui::vec2(
            (bar.width() - time_w - 16.0).max(0.0),
            ui.spacing().interact_size.y,
        );
        let rows = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
        let row = ui.allocate_ui_with_layout(left, rows, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut left_clip = ui.clip_rect();
            left_clip.max.x = left_clip
                .max
                .x
                .min(bar.left() + left.x)
                .max(left_clip.min.x);
            ui.set_clip_rect(left_clip);
            // the reception state first and always (T51.2), the recording beside it while one runs
            let rx = rx_state(&self.rx_inputs());
            // the symbol is drawn at one size for all five states (T51.9: the half circle is painted)
            let state = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let colour = self.rx_colour(rx);
                let tip = self.rx_tip_shown(rx);
                crate::rxstate::symbol_ui(ui, rx, colour, 13.0).on_hover_text(&tip);
                ui.label(
                    egui::RichText::new(self.rx_word_shown(rx))
                        .color(colour)
                        .size(13.0),
                )
                .on_hover_text(&tip);
            });
            time_y = state.response.rect.center().y;
            let word = level_word_for_footer(rx, self.level_word_now());
            // without any sound that is the first thing to know, and the end of the row is cut in a narrow window
            if word == Some(LevelWord::Silent) {
                self.level_word_ui(ui, LevelWord::Silent);
            }
            // the error colour, as on the page: the recording colour is a fill (the record button) and reads under 4.5 : 1 as
            // small text on the footer of the dark palette
            if let Some(t) = self.state.recording_s {
                ui.colored_label(self.theme.error, rec_label(t));
            } else if self.rec_path.is_some() {
                ui.colored_label(self.theme.error, rec_label(0.0));
            }
            // the note stands first, so that on a narrow window, where the right end of the bar is cut, it is not the part
            // that goes; it is on for six seconds only
            // the same for what came of an action on the radio (FUNC2.7): the answer to a key must be seen
            let rig_note = self.rig_note_text();
            if let Some((note, tone)) = &rig_note {
                crate::topbar::bar_gap(ui);
                let colour = tone.colour(&self.theme);
                ui.label(
                    egui::RichText::new(note)
                        .color(colour)
                        .background_color(colour.gamma_multiply(0.18)),
                );
            }
            if let Some(note) = self.rtty_note_text() {
                crate::topbar::bar_gap(ui);
                // the note stands off the other segments of the bar: the warning colour on a tint of it, so that it is seen
                // on every palette (the night included)
                ui.label(
                    egui::RichText::new(note)
                        .color(self.theme.warn)
                        .background_color(self.theme.warn.gamma_multiply(0.18)),
                );
                ui.ctx().request_repaint_after(crate::app::RTTY_NOTE_SHOWN);
            }
            if let (Some(open), false) = (&self.iq_file, self.receiving()) {
                crate::topbar::bar_gap(ui);
                ui.label(fill(
                    txt().iq_status,
                    &[
                        &open.info.name,
                        &crate::iq_file::local(&open.info.rate_text),
                    ],
                ));
            }
            // the strip under the bar says what the SDR is; its 8 kHz audio is not the rate of any device
            if let Some(rate) = self.source_rate.filter(|_| self.sdr.is_none()) {
                crate::topbar::bar_gap(ui);
                ui.label(fill(
                    txt().input_label,
                    &[&self.input_name, &rate.to_string()],
                ));
                // the card's rate is the card's to change: a file that plays at 96 kHz has no such advice
                if self.capture.is_some() && cw_audio::rate_is_high(rate) {
                    let hint = fill(txt().rate_hint, &[&rate.to_string()]);
                    ui.colored_label(self.theme.warn, truncate_chars(&hint, ERROR_CHARS))
                        .on_hover_text(hint);
                }
            }
            // a file with two channels plays as its left channel; it may be an IQ recording without the marks of a recorder
            // (the offer stays after the file has played to its end)
            if self.iq_offer.is_some() {
                crate::topbar::bar_gap(ui);
                if ui
                    .small_button(txt().iq_open_as_iq)
                    .on_hover_text(txt().iq_open_as_iq_tip)
                    .clicked()
                {
                    open_as_iq = true;
                }
            }
            crate::topbar::bar_gap(ui);
            // stays when the banner is closed: without it a stopped decoder looks like a quiet band
            if let Some(e) = &self.state.decoder_failed {
                ui.colored_label(self.theme.error, txt().state_decoder_failed)
                    .on_hover_text(format!("{}\n{e}", txt().decoder_failed_note));
                crate::topbar::bar_gap(ui);
            }
            if self.band_shown() && self.band_ui.rtty {
                ui.label(txt().mode_rtty);
            } else if self.rtty_receives() && !self.band_shown() {
                ui.label(self.rtty_status());
            } else {
                ui.label(fill(
                    txt().model_label,
                    &[&model_label(&self.decoder_shown())],
                ));
            }
            crate::topbar::bar_gap(ui);
            ui.label(fill(txt().status_mode, &[self.mode_label()]));
            // automatic tuning: always said in CW, on or off; not in RTTY (its receiver has no AFC)
            if let Some(afc) = self.afc_status_text() {
                crate::topbar::bar_gap(ui);
                ui.label(afc);
            }
            // the rules of the contest forbid decoders: early in the row, so that a narrow window does not cut it off
            if self.decoder_forbidden() {
                crate::topbar::bar_gap(ui);
                ui.colored_label(self.theme.error, txt().rule_forbidden_status);
            }
            // the radio's frequency (T40.5): in the warning colour when it is stale or the link is down
            let rig = self.rig_status_text();
            if !rig.is_empty() && rig_note.is_none() {
                crate::topbar::bar_gap(ui);
                let bad = self.rig_reading().is_none_or(|r| r.stale());
                let tx = self
                    .rig_reading()
                    .is_some_and(|r| r.state.ptt == Some(true));
                let colour = if bad || tx {
                    self.theme.warn
                } else {
                    ui.visuals().text_color()
                };
                ui.colored_label(colour, rig);
            }
            if self.tnc_shown() {
                crate::topbar::bar_gap(ui);
                let (label, colour) = self.tnc_state_now();
                let r = ui.colored_label(colour, label);
                if let Some(tip) = self.tnc_wait_hover().filter(|_| self.tnc_waiting()) {
                    r.on_hover_text(tip);
                }
            }
            // the level in words beside the meter's state (T39.46), with the advice on hover
            if let Some(w) = word.filter(|w| *w != LevelWord::Silent) {
                self.level_word_ui(ui, w);
            }
            // the SDR in the background (FUNC2.12), only where its stations go to the card: the band it hears, or that it does not
            let ears = self.ears_state().filter(|e| e.now && rig_note.is_none());
            if let Some(e) = ears {
                crate::topbar::bar_gap(ui);
                let colour = if e.bad {
                    self.theme.warn
                } else {
                    self.theme.text_dim
                };
                let r = ui.colored_label(colour, format!("{}: {}", txt().ears_title, e.short));
                let clock = self.ears_clock_text().0;
                r.on_hover_text(if self.ears_lost() {
                    e.text
                } else {
                    format!("{}\n{clock}", e.text)
                });
            }
            // the counters of the packets of N1MM (FUNC2.3), for a while after one was refused
            if let Some(t) = self.n1mm_bar_text() {
                crate::topbar::bar_gap(ui);
                ui.label(t);
            }
            // the spot server for a logger (M41): clients and spots sent, or why it is silent; short, after the warnings that matter more
            // (the level, the TNC); the whole sentence is the hover text
            if let (Some(t), Some(full)) = (self.spots_bar_text(), self.spots_status_text()) {
                crate::topbar::bar_gap(ui);
                let colour = self
                    .spots_colour()
                    .unwrap_or_else(|| ui.visuals().text_color());
                ui.colored_label(colour, t).on_hover_text(full);
            }
            if let Some(c) = &self.capture {
                let n = c.overruns();
                if n > 0 {
                    crate::topbar::bar_gap(ui);
                    let s = (n as f64 / f64::from(c.sample_rate().max(1))).max(0.1);
                    let s = crate::settings_ui::decimal_text(s, 1);
                    let r = ui.colored_label(self.theme.warn, fill(txt().overruns, &[&s]));
                    // what costs the most processor time and can be left out (T67.30)
                    if self.extra.second_opinion && self.second_off_reason().is_none() {
                        r.on_hover_text(txt().overruns_tip);
                    }
                }
            }
            // the marks are those of the text of one session; the table of the band has none
            if let Some(note) = self.marks_note().filter(|_| !self.band_shown()) {
                crate::topbar::bar_gap(ui);
                ui.colored_label(self.theme.text_dim, self.marks_status_text())
                    .on_hover_text(note);
            }
            if let Some(w) = self.rule_warning() {
                crate::topbar::bar_gap(ui);
                ui.colored_label(self.theme.warn, w);
            }
            if let Some(note) = self.mark_notice_text() {
                crate::topbar::bar_gap(ui);
                ui.colored_label(self.theme.ok, note);
            }
            if let Some((call, _)) = &self.copied {
                crate::topbar::bar_gap(ui);
                let (colour, text) = match call.is_empty() {
                    true => (self.theme.warn, txt().copied_none.to_string()),
                    // a note may be long and of many lines: its start says which one it was (T67.51)
                    false => {
                        let line = call.split_whitespace().collect::<Vec<_>>().join(" ");
                        let line = crate::settings_ui::truncate_chars(&line, COPIED_CHARS);
                        (self.theme.ok, fill(txt().copied_call, &[&line]))
                    }
                };
                ui.colored_label(colour, text);
            }
            // the errors of the start are the banner over the picture (T39.44), not text here
            let end = ui.cursor();
            (end.min.x, end.center().y)
        });
        let (used, row_y) = row.inner;
        let repo = Self::repo_place(ui, bar, (used, row_y), (time_y, time_w));
        ui.painter().text(
            egui::pos2(bar.right(), time_y),
            egui::Align2::RIGHT_CENTER,
            time,
            time_font,
            time_ink,
        );
        StatusBarOut { open_as_iq, repo }
    }
}

/// A number as it is written, without trailing zeros, with the decimal mark of the language (a comma in
/// Polish): `45,45`, `50`, `2252,5`.
pub fn number_text(n: f64, lang: crate::strings::Lang) -> String {
    let text = format!("{n}");
    if lang.decimal_comma() {
        text.replace('.', ",")
    } else {
        text
    }
}

/// The RTTY receiver in the status bar: `45,45 Bd · 170 Hz · NOR · Mark 2125 Hz` (the decimal comma in Polish;
/// `REV` for the reversed polarity). The page has the same function in `web/app.js`.
pub fn rtty_status_text(
    baud: f64,
    shift_hz: f64,
    reverse: bool,
    mark_hz: f64,
    lang: crate::strings::Lang,
) -> String {
    let number = |n: f64| number_text(n, lang);
    fill(
        lang.strings().status_rtty_baud,
        &[
            &number(baud),
            &number(shift_hz),
            if reverse { "REV" } else { "NOR" },
            &number(mark_hz),
        ],
    )
}

/// Both tones of the RTTY pair: `Mark 2125 Hz · Space 2295 Hz` (the decimal comma in Polish). The same sentence
/// is under the switches of the Decoder tab on the page.
pub fn rtty_tones_text(cfg: &cw_rtty::RttyConfig) -> String {
    let number = |n: f64| number_text(n, crate::strings::lang());
    fill(
        txt().rtty_tones,
        &[&number(cfg.mark_hz()), &number(cfg.space_hz())],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_rtty_status_names_rate_shift_polarity_and_mark() {
        use crate::strings::Lang;
        assert_eq!(
            rtty_status_text(45.45, 170.0, false, 2125.0, Lang::Pl),
            "45,45 Bd · 170 Hz · NOR · Mark 2125 Hz"
        );
        assert_eq!(
            rtty_status_text(45.45, 170.0, false, 2125.0, Lang::En),
            "45.45 Bd · 170 Hz · NOR · Mark 2125 Hz"
        );
        assert_eq!(
            rtty_status_text(50.0, 85.0, true, 2252.5, Lang::En),
            "50 Bd · 85 Hz · REV · Mark 2252.5 Hz"
        );
        assert_eq!(
            rtty_status_text(50.0, 85.0, true, 2252.5, Lang::Pl),
            "50 Bd · 85 Hz · REV · Mark 2252,5 Hz"
        );
    }

    #[test]
    fn numbers_have_the_decimal_mark_of_the_language() {
        use crate::strings::Lang;
        assert_eq!(number_text(45.45, Lang::Pl), "45,45");
        assert_eq!(number_text(45.45, Lang::En), "45.45");
        assert_eq!(number_text(50.0, Lang::Pl), "50");
    }

    #[test]
    fn the_tones_text_names_mark_and_space_for_both_polarities() {
        let mut c = cw_rtty::RttyConfig::default();
        assert!(rtty_tones_text(&c).contains("2125") && rtty_tones_text(&c).contains("2295"));
        assert!(rtty_tones_text(&c).starts_with("Mark 2125"));
        c.reverse = true;
        assert!(
            rtty_tones_text(&c).starts_with("Mark 2295"),
            "{}",
            rtty_tones_text(&c)
        );
    }

    #[test]
    fn the_status_bar_says_whether_the_afc_is_on_in_cw_and_nothing_in_rtty() {
        let mut app = crate::app::CwApp::with_settings(
            crate::settings::Settings::default(),
            cw_testkit::temp_dir().join(format!("cw-afc-status-{}.json", std::process::id())),
        );
        app.extra.afc = true;
        assert_eq!(app.afc_status_text(), Some(txt().afc_on));
        app.extra.afc = false;
        assert_eq!(app.afc_status_text(), Some(txt().afc_off));
        // not in RTTY (its receiver has no AFC), whatever the CW setting; back in CW it shows again
        app.extra.rtty_enabled = true;
        assert_eq!(app.afc_status_text(), None);
        app.extra.afc = true;
        assert_eq!(app.afc_status_text(), None);
        app.extra.rtty_enabled = false;
        assert_eq!(app.afc_status_text(), Some(txt().afc_on));
        assert_ne!(txt().afc_on, txt().afc_off);
    }

    #[test]
    fn the_level_is_said_in_words_only_while_an_input_runs() {
        let mut clock = LevelClock::default();
        clock.tick(0.0, true, -50.0);
        // nothing runs, or the input is silent for a moment: no word; silent for five seconds (T67.38a): no sound
        assert_eq!(level_word(false, -20.0, false, &clock, 9.0), None);
        assert_eq!(level_word(false, SILENT_DBFS, false, &clock, 9.0), None);
        assert_eq!(level_word(true, SILENT_DBFS, false, &clock, 4.9), None);
        assert_eq!(
            level_word(true, SILENT_DBFS, false, &clock, 5.0),
            Some(LevelWord::Silent)
        );
        // the overload light and peaks above -6 dBFS are too loud, at once
        assert_eq!(
            level_word(true, -3.0, false, &clock, 0.1),
            Some(LevelWord::Loud)
        );
        assert_eq!(
            level_word(true, -50.0, true, &clock, 0.1),
            Some(LevelWord::Loud)
        );
        // a good level is good; a low one is too quiet only after five seconds
        assert_eq!(
            level_word(true, -20.0, false, &clock, 0.1),
            Some(LevelWord::Good)
        );
        assert_eq!(
            level_word(true, -50.0, false, &clock, 4.9),
            Some(LevelWord::Good)
        );
        assert_eq!(
            level_word(true, -50.0, false, &clock, 5.0),
            Some(LevelWord::Quiet)
        );
    }

    #[test]
    fn a_peak_of_the_level_control_is_not_too_loud() {
        assert!((shown_peak(0.0, false)).abs() < 1e-6);
        assert!((shown_peak(0.0, true) - HELD_MAX_DBFS).abs() < 1e-6);
        assert!((shown_peak(-20.0, true) + 20.0).abs() < 1e-6);
        let clock = LevelClock::default();
        assert_eq!(
            level_word(true, shown_peak(0.0, true), false, &clock, 0.1),
            Some(LevelWord::Good)
        );
    }

    #[test]
    fn the_quiet_clock_restarts_when_the_level_comes_up_or_nothing_runs() {
        let mut clock = LevelClock::default();
        clock.tick(1.0, true, -50.0);
        assert_eq!(clock.above_quiet_s, 0.0, "below -40 dBFS: the clock stays");
        assert_eq!(
            clock.above_silent_s, 1.0,
            "above -100 dBFS: the silence clock runs"
        );
        clock.tick(2.0, true, -20.0);
        assert_eq!(clock.above_quiet_s, 2.0);
        clock.tick(3.0, false, -20.0);
        assert_eq!(
            clock.above_silent_s, 3.0,
            "nothing runs: both clocks follow the time"
        );
        assert_eq!(clock.above_quiet_s, 3.0);
    }

    #[test]
    fn the_tnc_mark_is_open_closed_while_running_or_idle() {
        assert_eq!(tnc_mark(true, true, false), TncMark::Open);
        assert_eq!(tnc_mark(true, false, false), TncMark::Open);
        assert_eq!(tnc_mark(false, true, true), TncMark::ClosedWhileRunning);
        assert_eq!(tnc_mark(false, true, false), TncMark::Waiting);
        assert_eq!(tnc_mark(false, false, true), TncMark::Idle);
        assert_eq!(tnc_mark(false, false, false), TncMark::Idle);
        assert_eq!(
            tnc_label(TncMark::Waiting, "COM16"),
            format!(
                "◐ {}: {}",
                fill(txt().tnc_status, &["COM16"]),
                txt().tnc_waiting_word
            )
        );
        let name = fill(txt().tnc_status, &["COM16"]);
        assert_eq!(tnc_label(TncMark::Open, "COM16"), format!("● {name}"));
        assert_eq!(tnc_label(TncMark::Idle, "COM16"), format!("○ {name}"));
        assert_eq!(
            tnc_label(TncMark::ClosedWhileRunning, "COM16"),
            format!("✕ {name}: {}", txt().tnc_closed_word)
        );
    }

    #[test]
    fn only_too_quiet_and_too_loud_have_an_advice() {
        assert!(level_word_tip(LevelWord::Quiet).is_some());
        // T51.9: the footer does not say "overload" twice; the compact bar (no indicator) keeps the word
        assert_eq!(
            level_word_for_footer(RxState::Overload, Some(LevelWord::Loud)),
            None
        );
        assert_eq!(
            level_word_for_footer(RxState::Receiving, Some(LevelWord::Loud)),
            Some(LevelWord::Loud)
        );
        assert_eq!(
            level_word_for_footer(RxState::Waiting, Some(LevelWord::Quiet)),
            Some(LevelWord::Quiet)
        );
        assert!(level_word_tip(LevelWord::Loud).is_some());
        assert!(level_word_tip(LevelWord::Good).is_none());
    }

    #[test]
    fn model_label_is_the_directory_name() {
        let k = DecoderKind::Neural {
            model_dir: PathBuf::from("models/cw-v1-s-v7"),
        };
        assert_eq!(model_label(&k), "cw-v1-s-v7");
        assert_eq!(model_label(&DecoderKind::Classic), txt().model_classic);
    }

    /// The texts of the bar with their places, the address that a click on the link opens, and the names of the links for a screen reader.
    fn bar_drawn(
        app: &crate::app::CwApp,
        width: f32,
        click: bool,
    ) -> (Vec<(String, egui::Rect)>, Vec<String>, Vec<String>) {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.enable_accesskit();
        let mut texts: Vec<(String, egui::Rect)> = Vec::new();
        let mut opened = Vec::new();
        let mut names = Vec::new();
        for pass in 0..4 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 90.0),
                )),
                ..Default::default()
            };
            let link = texts
                .iter()
                .find(|(t, _)| t == REPO_WORD)
                .map(|(_, r)| r.center());
            if let (true, Some(pos)) = (click && pass > 0, link) {
                input.events.push(egui::Event::PointerMoved(pos));
                if pass > 1 {
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: pass == 2,
                        modifiers: egui::Modifiers::default(),
                    });
                }
            }
            let mut out = ctx.run_ui(input, |ui| {
                let bar = app.status_bar(ui);
                app.repo_link(ui, bar.repo);
            });
            out.textures_delta.clear();
            opened.extend(out.platform_output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::OpenUrl(u) => Some(u.url.clone()),
                _ => None,
            }));
            names = (out.platform_output.accesskit_update.iter())
                .flat_map(|t| &t.nodes)
                .filter(|(_, n)| n.role() == egui::accesskit::Role::Link)
                .filter_map(|(_, n)| n.label().map(str::to_string))
                .collect();
            texts = (out.shapes.iter())
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
        }
        (texts, opened, names)
    }

    fn app_with_a_full_bar(name: &str) -> crate::app::CwApp {
        let mut app = crate::app::CwApp::with_settings(
            crate::settings::Settings::default(),
            cw_testkit::temp_dir().join(format!("cw-{name}-{}.json", std::process::id())),
        );
        app.source_rate = Some(48_000);
        app.input_name = "Microphone (USB Audio CODEC)".into();
        app
    }

    #[test]
    fn the_link_to_the_repository_takes_only_room_that_is_left_over() {
        assert_eq!(repo_link_left(100.0, 200.0, 40.0), Some(160.0));
        assert_eq!(
            repo_link_left(144.0, 200.0, 40.0),
            Some(160.0),
            "the gap just fits"
        );
        assert_eq!(repo_link_left(145.0, 200.0, 40.0), None);
    }

    /// T39.68: the link stands at the usual size of the window in every language, opens the address of the About tab and has the name of its hover text.
    #[test]
    fn the_status_bar_has_the_link_to_the_repository_in_every_language() {
        let app = app_with_a_full_bar("repo-link");
        for lang in crate::strings::Lang::ALL {
            crate::strings::with_lang(lang, || {
                let (texts, opened, names) = bar_drawn(&app, 1100.0, true);
                assert!(
                    texts.iter().any(|(t, _)| t == REPO_WORD),
                    "{lang:?}: {texts:?}"
                );
                assert_eq!(opened, [crate::about::REPO_URL], "{lang:?}");
                assert_eq!(names, [txt().repo_link_tip], "{lang:?}");
                assert!(
                    txt().repo_link_tip.starts_with(REPO_WORD),
                    "{lang:?}: the name begins with the word that is seen"
                );
            });
        }
    }

    /// T39.68: whatever the width, the link lies over nothing, begins no row of its own, and every other text stands where it stands without it.
    #[test]
    fn the_link_to_the_repository_moves_nothing_and_gives_way() {
        let app = app_with_a_full_bar("repo-link-widths");
        let (mut shown, mut left_out) = (0, 0);
        for width in (300..1400).step_by(7) {
            let width = width as f32;
            let (texts, _, _) = bar_drawn(&app, width, false);
            let Some((_, link)) = texts.iter().find(|(t, _)| t == REPO_WORD) else {
                left_out += 1;
                continue;
            };
            shown += 1;
            assert!(link.right() <= width, "{width}: {link:?}");
            let others: Vec<_> = texts.iter().filter(|(t, _)| t != REPO_WORD).collect();
            for (t, r) in &others {
                assert!(
                    !r.expand2(egui::vec2(4.0, 0.0)).intersects(*link),
                    "{width}: over {t}"
                );
            }
            assert!(
                others
                    .iter()
                    .any(|(_, r)| (r.center().y - link.center().y).abs() < 4.0),
                "{width}: a row of its own"
            );
            // the time is at the right edge as before
            let time = app.time_status_text();
            let right = others
                .iter()
                .find(|(t, _)| *t == time)
                .map(|(_, r)| r.right());
            assert!(
                right.is_some_and(|r| r > width - 12.0),
                "{width}: {right:?}"
            );
        }
        assert!(shown > 50 && left_out > 0, "{shown} {left_out}");
    }

    /// T39.68: `Tab` comes to the link after everything else of the window, the text and the cards too, though the bar is drawn before them.
    #[test]
    fn the_link_to_the_repository_is_the_last_stop_of_the_window() {
        let mut app = app_with_a_full_bar("repo-link-last");
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.enable_accesskit();
        let mut stops: Vec<String> = Vec::new();
        for pass in 0..80 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 700.0),
                )),
                ..Default::default()
            };
            if pass > 3 {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: Some(egui::Key::Tab),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut out = ctx.run_ui(input, |ui| {
                let eff = app.effective_decoder();
                app.main_layout(ui, eff);
            });
            out.textures_delta.clear();
            let focused = ctx.memory(|m| m.focused()).map(|id| id.accesskit_id());
            let name = (out.platform_output.accesskit_update.iter())
                .flat_map(|t| &t.nodes)
                .find(|(id, _)| Some(*id) == focused)
                .map(|(_, n)| n.label().unwrap_or_default().to_string());
            stops.extend(name);
        }
        let link = stops.iter().position(|t| t == txt().repo_link_tip);
        let link = link.unwrap_or_else(|| panic!("no stop at the link: {stops:?}"));
        assert!(link > 10, "{stops:?}");
        // the next stops are those of the beginning again
        assert_eq!(stops[link + 1..link + 5], stops[..4], "{stops:?}");
    }
}
