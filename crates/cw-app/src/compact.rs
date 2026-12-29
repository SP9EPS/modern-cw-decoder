//! The bar mode (T15.12): a small always-on-top window above or below N1MM's entry window.
//! The mode machine is a pure function that lists the window commands to send; the drawing
//! only calls it.

use crate::app::CwApp;
use crate::settings::{Settings, MIN_WINDOW};
use crate::statusbar::LevelWord;
use crate::strings::{fill, s as txt};
use crate::textpanel::{classified_spans, layout_job, Policy, Span};
use crate::transcript::newest_text;

/// Smallest bar, points (width, height).
pub const MIN_COMPACT: (f32, f32) = (480.0, 80.0);
/// Default bar, points.
pub const DEFAULT_COMPACT: [f32; 2] = [900.0, 110.0];

/// Which window the program shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowMode {
    /// The full window.
    #[default]
    Full,
    /// The bar.
    Compact,
}

impl WindowMode {
    /// The other mode.
    pub fn toggled(self) -> WindowMode {
        match self {
            WindowMode::Full => WindowMode::Compact,
            WindowMode::Compact => WindowMode::Full,
        }
    }
}

/// A window command, kept apart from `egui` so the machine can be tested.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WinCmd {
    /// Title bar and frame on or off.
    Decorations(bool),
    /// Smallest inner size.
    MinSize(f32, f32),
    /// Inner size.
    Size(f32, f32),
    /// Outer position.
    Position(f32, f32),
    /// Always on top on or off.
    AlwaysOnTop(bool),
}

impl WinCmd {
    /// The viewport command that does this.
    pub fn to_viewport(self) -> egui::ViewportCommand {
        use egui::{ViewportCommand as C, WindowLevel};
        match self {
            WinCmd::Decorations(on) => C::Decorations(on),
            WinCmd::MinSize(w, h) => C::MinInnerSize(egui::vec2(w, h)),
            WinCmd::Size(w, h) => C::InnerSize(egui::vec2(w, h)),
            WinCmd::Position(x, y) => C::OuterPosition(egui::pos2(x, y)),
            WinCmd::AlwaysOnTop(on) => C::WindowLevel(if on {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            }),
        }
    }
}

/// The remembered geometry of both windows and the options of the bar.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowPrefs {
    /// Size of the bar.
    pub compact_size: [f32; 2],
    /// Last rectangle of the bar (x, y, width, height).
    pub compact_rect: Option<[f32; 4]>,
    /// Title bar on the bar.
    pub compact_decorations: bool,
    /// Last rectangle of the full window.
    pub full_rect: Option<[f32; 4]>,
    /// The full window stays on top too (`Ctrl+T`).
    pub always_on_top: bool,
}

impl WindowPrefs {
    /// The preferences held in the settings.
    pub fn of(s: &Settings) -> WindowPrefs {
        WindowPrefs {
            compact_size: s.compact_size,
            compact_rect: s.compact_window,
            compact_decorations: s.compact_decorations,
            full_rect: s.window,
            always_on_top: s.always_on_top,
        }
    }
}

/// The commands that switch the window to `to`. The bar goes on top and may lose its title bar;
/// the full window gets its frame back and the on-top option of its own. Each window returns to
/// its own size and, when known, its own place. There is no focus command: a window that jumps to
/// the front must not take the keyboard from N1MM.
pub fn commands_for(to: WindowMode, p: &WindowPrefs) -> Vec<WinCmd> {
    let mut v = Vec::new();
    match to {
        WindowMode::Compact => {
            v.push(WinCmd::MinSize(MIN_COMPACT.0, MIN_COMPACT.1));
            let (w, h) = match p.compact_rect {
                Some(r) => (r[2], r[3]),
                None => (p.compact_size[0], p.compact_size[1]),
            };
            v.push(WinCmd::Size(w.max(MIN_COMPACT.0), h.max(MIN_COMPACT.1)));
            v.push(WinCmd::Decorations(p.compact_decorations));
            if let Some(r) = p.compact_rect {
                v.push(WinCmd::Position(r[0], r[1]));
            }
            v.push(WinCmd::AlwaysOnTop(true));
        }
        WindowMode::Full => {
            v.push(WinCmd::Decorations(true));
            v.push(WinCmd::AlwaysOnTop(p.always_on_top));
            v.push(WinCmd::MinSize(MIN_WINDOW.0, MIN_WINDOW.1));
            if let Some(r) = p.full_rect {
                v.push(WinCmd::Size(r[2].max(MIN_WINDOW.0), r[3].max(MIN_WINDOW.1)));
                v.push(WinCmd::Position(r[0], r[1]));
            }
        }
    }
    v
}

/// How many monospace characters of `size` points fit in `width` points.
pub fn chars_that_fit(width: f32, size: f32) -> usize {
    // the advance of the monospace font is about 0.6 of its size
    ((width / (size * 0.6).max(1.0)).floor().max(0.0)) as usize
}

/// The last `n` characters of the spans (the first span is cut when the cut falls inside it).
pub fn tail_spans(spans: &[Span], n: usize) -> Vec<Span> {
    let total: usize = spans.iter().map(|s| s.text.chars().count()).sum();
    let mut skip = total.saturating_sub(n);
    let mut out = Vec::new();
    for s in spans {
        let len = s.text.chars().count();
        if skip >= len {
            skip -= len;
            continue;
        }
        let mut s = s.clone();
        if skip > 0 {
            s.text = s.text.chars().skip(skip).collect();
            skip = 0;
        }
        out.push(s);
    }
    out
}

/// How much room a line of the next station takes in the bar, with the gaps round it.
fn bar_line_w(ui: &egui::Ui, line: &str, pt: f32) -> f32 {
    let font = egui::FontId::monospace(pt);
    let galley = ui
        .painter()
        .layout_no_wrap(line.to_string(), font, egui::Color32::WHITE);
    galley.size().x + 3.0 * ui.spacing().item_spacing.x + 8.0
}

/// The line of an alarm in the first row of the bar: with the tone, and without it, as there is one signal in this window.
fn alarm_lines(title: &str, heard: &str, when: &str, freq_hz: f64) -> [String; 2] {
    let line = txt().alert_line;
    let short = line.rsplit_once("{}").map_or(line, |(short, _)| short);
    let full = fill(line, &[heard, when, &format!("{freq_hz:.0}")]);
    [full, fill(short.trim_end(), &[heard, when])].map(|x| format!("{title}  {x}"))
}

/// The first of `lines` that is not wider than `width`, and the size of its type: `size`, or as much less as the last line needs. `measure` = the width of a line
/// in type of `size`.
fn fit_line(
    lines: &[String],
    width: f32,
    size: f32,
    measure: impl Fn(&str) -> f32,
) -> (String, f32) {
    let line = lines
        .iter()
        .find(|line| measure(line) <= width)
        .or(lines.last());
    let line = line.cloned().unwrap_or_default();
    let w = measure(&line);
    // (a little less: the width of a letter does not grow evenly with its size)
    let size = if w > width {
        size * 0.98 * width / w
    } else {
        size
    };
    (line, size)
}

impl CwApp {
    /// What the bar of the compact window says while nothing runs: `IQ 7028 kHz` (or a short form of the name) when an IQ file is
    /// open, else the stopped state (the words before the shortcut when `short`, as the one-row bar has room for), and its colour.
    pub(crate) fn stopped_bar_text(&self, short: bool) -> (String, egui::Color32) {
        match &self.iq_file {
            Some(open) => (crate::iq_file::compact_label(open), self.theme.text),
            // (the shortcut would give up a start that is under way)
            None if short || self.starting() => {
                (short_state(txt().bar_stopped).to_string(), self.theme.warn)
            }
            None => (txt().bar_stopped.to_string(), self.theme.warn),
        }
    }

    /// The window preferences as they are now.
    fn window_prefs(&self) -> WindowPrefs {
        WindowPrefs::of(&self.extra)
    }

    /// Switches between the full window and the bar: remembers where the window being left is,
    /// then sends the commands of the new one.
    pub(crate) fn set_window_mode(&mut self, ctx: &egui::Context, to: WindowMode) {
        if to == self.window_mode {
            return;
        }
        if let Some(rect) = self.window_now {
            match self.window_mode {
                WindowMode::Full if crate::settings::window_usable(rect, None) => {
                    self.extra.window = Some(rect)
                }
                WindowMode::Compact if crate::settings::rect_usable(rect, MIN_COMPACT, None) => {
                    self.extra.compact_window = Some(rect)
                }
                _ => {}
            }
        }
        self.window_mode = to;
        for c in commands_for(to, &self.window_prefs()) {
            ctx.send_viewport_cmd(c.to_viewport());
        }
    }

    /// The state of the "on top" switch: `(pressed, can_be_changed)`. The bar is always on top
    /// (so it shows as pressed and `Ctrl+T` does not apply to it); the full window follows the
    /// setting.
    pub(crate) fn on_top_state(&self) -> (bool, bool) {
        on_top_state(self.window_mode, self.extra.always_on_top)
    }

    /// `Ctrl+T`: the full window stays on top or not.
    pub(crate) fn toggle_always_on_top(&mut self, ctx: &egui::Context) {
        self.extra.always_on_top = !self.extra.always_on_top;
        if self.window_mode == WindowMode::Full {
            ctx.send_viewport_cmd(WinCmd::AlwaysOnTop(self.extra.always_on_top).to_viewport());
        }
    }

    /// The lines of the bar with the next station of the queue (T50.10, P5; FUNC2.9), the longest first; none outside the
    /// Contest area (not in DX since 2026-12-21) and while the queue is empty. Runs the scoring of the frame, which nothing else does in the small window.
    pub(crate) fn bar_next_line(&mut self) -> Vec<String> {
        let f = self.radar_frame();
        if !f.on {
            return Vec::new();
        }
        self.bar_next_free = crate::next_ui::next_is_free(&f.sap);
        let freq = |r: &cw_lang::radar::RadarRow| self.station_place(r);
        let key = self.extra.rig_tune && self.rig_connected();
        let mut lines = crate::next_ui::bar_lines(&f.queue_rows, &f.sap, &freq, key);
        // without the SDR that should be there the band only looks empty (FUNC2.12)
        if self.ears_lost() {
            let off = txt().ears_card_off;
            // with everything, else with the name and the frequency only: the fault is worth more than the level
            let both = [lines.first(), lines.iter().rev().nth(1)];
            let mut with: Vec<String> = both
                .into_iter()
                .flatten()
                .map(|l| format!("{l}  · {off}"))
                .collect();
            if with.is_empty() {
                with.push(format!("· {off}"));
            }
            with.append(&mut lines);
            lines = with;
        }
        lines
    }

    /// What stands in the place of the tempo while something runs, when the tempo of one station says nothing: a decoder that
    /// stopped, a receiver that brings nothing, a long file that is being read, or the band mode (the signals found and decoded).
    pub(crate) fn bar_running_text(&self) -> Option<(String, egui::Color32)> {
        if self.state.decoder_failed.is_some() {
            return Some((txt().state_decoder_failed.to_string(), self.theme.error));
        }
        if self.link_lost().is_none() && self.loading().is_some() {
            return Some((txt().file_loading.to_string(), self.theme.warn));
        }
        let link = match (self.link_lost(), &self.band) {
            (Some(lost), _) => lost,
            (None, Some(_)) => (self.band_ui.link).unwrap_or(cw_sdr::LinkState::Connecting),
            (None, None) => return None,
        };
        if link != cw_sdr::LinkState::Running {
            return Some((crate::sdr_ui::link_text(link).to_string(), self.theme.warn));
        }
        let tracks = &self.band_ui.tracks;
        let decoding = tracks
            .iter()
            .filter(|t| t.state == crate::band::TrackState::Decoding)
            .count();
        let text = fill(
            txt().band_status,
            &[&self.band_ui.found.to_string(), &decoding.to_string()],
        );
        Some((text, self.theme.text))
    }

    /// The state place of the bar now (T39.43).
    pub(crate) fn bar_state_now(&self) -> BarState {
        if self.band.is_some() || self.link_lost().is_some() || self.loading().is_some() {
            // the band mode receives without the decoder of one station, whose level says nothing here
            return BarState::Running;
        }
        bar_state(
            self.worker.is_some(),
            self.state.input_peak_dbfs,
            self.ui_time_s - self.level_clock.above_silent_s,
        )
    }

    /// The newest paragraph with a text as spans, for the first row of the bar, and its decoder channel.
    fn newest_spans(&self, policy: &Policy) -> (Option<u32>, Vec<Span>) {
        let channels = &self.state.channels;
        let Some((view, complete, chars)) = newest_text(
            channels,
            self.utc_anchor.as_ref(),
            self.revised_shown(),
            self.state.alert.highlights(),
            &self.state.turns,
        ) else {
            return (None, Vec::new());
        };
        let ch = &channels[view];
        let mut spans = classified_spans(&chars, &ch.revisions, policy, complete);
        // the bar has no tooltips: it shows the text only, without the sign of what a second opinion took away
        spans.retain(|s| !s.gone);
        (Some(ch.id), spans)
    }

    /// Draws the bar: from 96 points of height two rows (the end of the current paragraph in the text size, then the state and the
    /// small items, T39.43), else one row: tempo and level on the left (small), the end of the current paragraph on the rest of the
    /// width (the newest characters at the right edge, the start is cut), the way back on the right.
    pub(crate) fn compact_ui(&mut self, ui: &mut egui::Ui) {
        // D-6 (CR38b-1): the flag says whether the exchange line is in the bar in this frame. It is cleared first, so a bar of two
        // rows (which draws no line) or a frame without the line leaves it false; the key X reads the flag of the last frame
        // drawn (it is read before this frame's bar, one frame behind, which the eye does not see).
        self.bar_exchange_shown = false;
        self.queue_shown = false;
        self.home_shown = false;
        let policy = Policy {
            uncertain_below: self.extra.uncertain_below,
            unreadable_below: self
                .extra
                .show_unreadable
                .then_some(self.extra.unreadable_below),
            alt: self.extra.alt_policy(),
        };
        // the band mode has no text of one station: the bar shows that of one signal, after its frequency (T67.33b)
        let band = self.band_shown().then(|| self.band_bar_text());
        let (at, spans) = match band {
            Some(shown) => {
                let (at, text) = shown.unzip();
                let span = text.map(|t| crate::learn_ui::plain_span(t, false));
                self.bar_channel = None;
                (at, span.into_iter().collect())
            }
            None => {
                let (channel, spans) = self.newest_spans(&policy);
                self.bar_channel = channel;
                (None, spans)
            }
        };
        let ctx = ui.ctx().clone();
        let window_h = ctx.content_rect().height();
        let size = bar_font_size(window_h);
        let state = self.bar_state_now();
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        let mut back = false;
        let mut drag = false;
        egui::CentralPanel::default_margins().show(ui, |ui| {
            let row_h = ui.available_height().max(1.0);
            // without a title bar the whole row is the handle (the widgets on top win)
            if !self.extra.compact_decorations {
                let r = ui.interact(
                    ui.available_rect_before_wrap(),
                    ui.auto_id_with("bar-handle"),
                    egui::Sense::drag(),
                );
                drag = r.drag_started();
            }
            self.bar_next = self.bar_next_line();
            if bar_rows(window_h) == 2 {
                self.bar_two_rows(ui, (at.as_deref(), &spans), size, state, focused, &mut back);
                return;
            }
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), row_h),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let right_w = ui
                        .ctx()
                        .data(|d| d.get_temp::<f32>(bar_right_id()))
                        .unwrap_or(150.0);
                    self.bar_left(ui, right_w);
                    ui.add_space(8.0);
                    let rest = ui.available_width();
                    ui.allocate_ui_with_layout(
                        egui::vec2(rest, row_h),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let on_top = egui::RichText::new(txt().on_top_label)
                                .size(BAR_SMALL_PT)
                                .strong()
                                .color(self.theme.call);
                            let r = ui.label(on_top).on_hover_text(txt().on_top_bar_tip);
                            crate::topbar::report(ui, "on-top", r.rect);
                            ui.add_space(4.0);
                            let r = ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(txt().compact_back_btn)
                                            .size(BAR_SMALL_PT),
                                    )
                                    .small(),
                                )
                                .on_hover_text(txt().compact_back_tip);
                            crate::topbar::report(ui, "window", r.rect);
                            if r.clicked() {
                                back = true;
                            }
                            ui.add_space(4.0);
                            // what the left part may not take (read by `bar_left` next frame)
                            let used = ui.min_rect().width();
                            ui.ctx().data_mut(|d| d.insert_temp(bar_right_id(), used));
                            self.bar_text(ui, at.as_deref(), &spans, size);
                        },
                    );
                },
            );
        });
        // the keyboard is with the bar: a frame round the whole window and its label (T39.43)
        if focused {
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("bar-keyboard-frame"),
            ))
            .rect_stroke(
                ctx.content_rect().shrink(1.0),
                0.0,
                egui::Stroke::new(2.0, self.theme.call),
                egui::StrokeKind::Inside,
            );
        }
        if drag {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if back {
            self.set_window_mode(&ctx, WindowMode::Full);
        }
        // Ctrl+Shift+B works in the bar too: its modal window must be drawn here, or it would stay open unseen and keep every
        // shortcut blocked (T61.1)
        self.mark_window_ui(&ctx);
    }

    /// The end of the decoded text at the right edge of the bar, as much of it as fits; of the band mode with the radio frequency `at` of
    /// its signal in front, in the colour of a callsign. The type is then smaller in a narrow bar, so that a callsign fits after the frequency.
    fn bar_text(&self, ui: &mut egui::Ui, at: Option<&str>, spans: &[Span], size: f32) {
        let theme = &self.theme;
        let painter = ui.painter().clone();
        let mut width = ui.available_width();
        let mut size = size;
        let mut head = None;
        if let Some(at) = at {
            size = size.min(width / (BAND_TEXT_CHARS * 0.6)).max(BAR_SMALL_PT);
            let font = egui::FontId::monospace(size);
            let galley = painter.layout_no_wrap(at.to_string(), font, theme.call);
            // the row runs from the right to the left: the text, the width of a character, the frequency
            ui.spacing_mut().item_spacing.x = size * 0.6;
            width -= galley.size().x + ui.spacing().item_spacing.x;
            head = Some(galley);
        }
        let shown = fit_tail(spans, width, size, |sp| {
            painter.layout_job(layout_job(sp, size, theme)).size().x
        });
        let empty = shown.iter().all(|s| s.text.trim().is_empty());
        let end: String = shown.iter().map(|s| s.text.as_str()).collect();
        let tail = match at {
            _ if empty => String::new(),
            Some(at) => format!("{at} {end}"),
            None => end,
        };
        ui.ctx().data_mut(|d| d.insert_temp(bar_tail_id(), tail));
        if empty {
            ui.label(egui::RichText::new(txt().no_text).color(theme.text_faint));
            return;
        }
        let r = ui.add(
            egui::Label::new(layout_job(&shown, size, theme)).wrap_mode(egui::TextWrapMode::Extend),
        );
        let mut rect = r.rect;
        if let Some(head) = head {
            rect = rect.union(ui.add(egui::Label::new(head)).rect);
        }
        crate::topbar::report(ui, "tail", rect);
    }

    /// What came of an action on the radio (FUNC2.7), in the place of the state of the bar for the few seconds it is shown: next to the
    /// logger there is no other place that says it. Whether there was something to say.
    fn bar_rig_note(&mut self, ui: &mut egui::Ui, right_w: f32, pt: f32) -> bool {
        let Some((note, tone)) = self.rig_note_text() else {
            return false;
        };
        let all = ui.available_width() - right_w - 16.0;
        // the note leaves room for the next station when both can stand there: without it the key would not work
        let next = self
            .bar_next
            .last()
            .map(|l| bar_line_w(ui, l, pt.min(BAR_KBD_PT)))
            .filter(|n| all - n >= 90.0);
        let home = self.bar_home_w(ui, all - 90.0, pt);
        let room = (all - next.unwrap_or(0.0) - home).max(60.0);
        let colour = tone.colour(&self.theme);
        let short = crate::settings_ui::truncate_chars(&note, chars_that_fit(room, pt).max(12));
        let r = ui.label(
            egui::RichText::new(short)
                .size(pt)
                .strong()
                .color(colour)
                .background_color(colour.gamma_multiply(0.18)),
        );
        crate::topbar::report(ui, "rig-note", r.on_hover_text(note).rect);
        self.bar_next_ui(ui, right_w, pt);
        true
    }

    /// The next station of the queue (T50.10, P5) when there is room for it left of the right part (`right_w` wide): the station that
    /// `Ctrl+Enter` tunes the radio to, so the key works only while the line is there (FUNC2.7).
    fn bar_next_ui(&mut self, ui: &mut egui::Ui, right_w: f32, pt: f32) {
        let mut room = ui.available_width() - right_w;
        // the way back of the radio keeps its room, after the next station: its key works only while it is there (FUNC2.13)
        let back = self.home_khz().map(|khz| {
            let short = format!("· {}", crate::home::home_text(Some(&khz)));
            (format!("{short}  {}", crate::home::HOME_KEY), short)
        });
        room -= self.bar_home_w(ui, room, pt);
        self.bar_station_ui(ui, room, pt);
        let Some((long, short)) = back else { return };
        let room = ui.available_width() - right_w;
        let Some(line) = [long, short]
            .into_iter()
            .find(|l| bar_line_w(ui, l, pt) <= room)
        else {
            return;
        };
        let text = egui::RichText::new(line).size(pt).monospace();
        let r = ui.label(text.color(self.theme.text));
        crate::topbar::report(ui, "home", r.on_hover_text(txt().sc_tune_back).rect);
        self.home_shown = true;
    }

    /// What the way back takes of `room` in its shortest form: nothing without one, or where it would push out the next station.
    fn bar_home_w(&self, ui: &egui::Ui, room: f32, pt: f32) -> f32 {
        let Some(khz) = self.home_khz() else {
            return 0.0;
        };
        let short = format!("· {}", crate::home::home_text(Some(&khz)));
        let home = bar_line_w(ui, &short, pt);
        let next = self.bar_next.last();
        let next = next.map_or(0.0, |l| bar_line_w(ui, l, pt.min(BAR_KBD_PT)));
        if home + next <= room {
            home
        } else {
            0.0
        }
    }

    /// The station of [`CwApp::bar_next_ui`] in at most `room` points.
    fn bar_station_ui(&mut self, ui: &mut egui::Ui, room: f32, pt: f32) {
        // the shortest line is tried in the smaller type too
        let short = self.bar_next.last().map(|l| (l, pt.min(BAR_KBD_PT)));
        let mut all = self.bar_next.iter().map(|l| (l, pt)).chain(short);
        let Some((line, pt)) = all.find(|(l, pt)| bar_line_w(ui, l, *pt) <= room) else {
            return;
        };
        let r = ui.label(egui::RichText::new(line).size(pt).monospace().color(
            if self.bar_next_free {
                self.theme.ok
            } else {
                self.theme.text
            },
        ));
        crate::topbar::report(ui, "next", r.on_hover_text(txt().sc_tune_next).rect);
        self.queue_shown = true;
    }

    /// The two rows of the bar (T39.43): the first is the end of the current paragraph in the text size (the alarm or the error
    /// replaces it, as in the one-row bar); the second has the state (tempo, stopped, no input), the meter and its word, the callsign,
    /// the TNC port, and the way back, the on-top label and the keyboard label on the right.
    fn bar_two_rows(
        &mut self,
        ui: &mut egui::Ui,
        (at, spans): (Option<&str>, &[Span]),
        size: f32,
        state: BarState,
        focused: bool,
        back: &mut bool,
    ) {
        let theme = self.theme;
        let row2 = BAR_ROW2_PT * 1.6;
        let row1 = (ui.available_height() - row2).max(1.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), row1),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if let Some(a) = self.state.alert.banner_at(self.ui_time_s) {
                    let title = crate::alert_ui::alert_title(a);
                    let when = self.alert_when(a, crate::recording::mmss(a.t_end));
                    let lines = alarm_lines(&title, &a.heard, &when, a.freq_hz);
                    let painter = ui.painter().clone();
                    let (line, size) = fit_line(&lines, ui.available_width(), size, |line| {
                        let font = egui::FontId::proportional(size);
                        let line = painter.layout_no_wrap(line.into(), font, theme.mycall_fg);
                        line.size().x
                    });
                    let r = ui.label(
                        egui::RichText::new(line)
                            .size(size)
                            .strong()
                            .color(theme.mycall_fg),
                    );
                    crate::topbar::report(ui, "banner", r.rect);
                    return;
                }
                // the error of the start is in the second row here (T39.58): the first row keeps the decoder's text
                self.bar_text(ui, at, spans, size);
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), row2),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let right_w = ui
                    .ctx()
                    .data(|d| d.get_temp::<f32>(bar_row2_right_id()))
                    .unwrap_or(260.0);
                let noted = self.bar_rig_note(ui, right_w, BAR_ROW2_PT);
                if !noted {
                    // an error of the start takes the state's place, shortened to a share of the row so that the
                    // callsign after it keeps its place; the whole text and the way to close it are on hover (T39.58)
                    if let Some(e) = self.bar_error() {
                        let line = e.line();
                        let budget =
                            chars_that_fit(ui.available_width() * ROW2_ERROR_SHARE, BAR_ROW2_PT);
                        let short = crate::settings_ui::truncate_chars(&line, budget.max(12));
                        let r = ui.label(
                            egui::RichText::new(format!("{short} · Esc"))
                                .size(BAR_ROW2_PT)
                                .strong()
                                .color(theme.error),
                        );
                        let tip = format!("{}\n{}", e.full_line(), txt().close_error_btn);
                        crate::topbar::report(ui, "error", r.on_hover_text(tip).rect);
                    } else {
                        // the state: the tempo while the decoder runs, else why it does not (warning colour)
                        let (text, colour) = match state {
                            BarState::Running => self.bar_running_text().unwrap_or_else(|| {
                                (
                                    format!("{} {}", self.current_wpm_text(), txt().wpm_unit),
                                    theme.text,
                                )
                            }),
                            BarState::Stopped => self.stopped_bar_text(false),
                            BarState::NoInput => (txt().bar_no_input.to_string(), theme.warn),
                        };
                        let r =
                            ui.colored_label(colour, egui::RichText::new(text).size(BAR_ROW2_PT));
                        crate::topbar::report(ui, "wpm", r.rect);
                    }
                    if self.band.is_none() {
                        let r = ui.scope(|ui| self.level_meter(ui));
                        crate::topbar::report(ui, "level", r.response.rect);
                    }
                    // (without any sound the place of the state says it, T67.38a)
                    let level = self.level_word_now().filter(|w| *w != LevelWord::Silent);
                    let level = level.map(|w| {
                        let word = crate::statusbar::level_word_text(w);
                        (w, fill(txt().level_status, &[word]))
                    });
                    // as in the one-row bar: the next station comes before the word of the level, which the meter says too
                    let taken = |t: &str| bar_line_w(ui, t, BAR_ROW2_PT);
                    let next = self.bar_next.last();
                    let next = next.map_or(0.0, |l| bar_line_w(ui, l, BAR_KBD_PT));
                    let gaps = 2.0 * ui.spacing().item_spacing.x + 8.0;
                    let call = taken(self.extra.my_call.trim()) - gaps;
                    let rest = ui.available_width() - right_w - call;
                    let level = level
                        .filter(|(_, t)| next == 0.0 || taken(t) + next <= rest || next > rest);
                    if let Some((w, text)) = level {
                        let r = ui.colored_label(
                            self.level_word_colour(w),
                            egui::RichText::new(text).size(BAR_ROW2_PT),
                        );
                        if let Some(tip) = crate::statusbar::level_word_tip(w) {
                            r.on_hover_text(tip);
                        }
                    }
                    self.my_call_widget_sized(ui, true, BAR_ROW2_PT);
                    if self.tnc_shown() {
                        let (text, colour) = self.tnc_state_now();
                        // short, so that it never runs into the buttons at the right (the whole text is on hover); in a language with
                        // longer words the room to them is the limit (T67.51)
                        let short = crate::settings_ui::truncate_chars(&text, BAR_TNC_CHARS);
                        let short = egui::RichText::new(short).size(BAR_ROW2_PT).color(colour);
                        let room = (ui.available_width() - right_w).max(0.0);
                        let r = ui.scope(|ui| {
                            ui.set_max_width(room);
                            ui.add(egui::Label::new(short).truncate())
                        });
                        let r = r.inner;
                        let r = match self.tnc_wait_hover() {
                            Some(tip) if self.tnc_waiting() => {
                                r.on_hover_text(format!("{text}\n{tip}"))
                            }
                            _ => r.on_hover_text(text),
                        };
                        crate::topbar::report(ui, "tnc", r.rect);
                    }
                    self.bar_next_ui(ui, right_w, BAR_ROW2_PT);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let r = ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(txt().compact_back_btn).size(BAR_ROW2_PT),
                            )
                            .small(),
                        )
                        .on_hover_text(txt().compact_back_tip);
                    crate::topbar::report(ui, "window", r.rect);
                    if r.clicked() {
                        *back = true;
                    }
                    ui.add_space(6.0);
                    let on_top = egui::RichText::new(txt().on_top_label)
                        .size(BAR_ROW2_PT)
                        .strong()
                        .color(theme.call);
                    let r = ui.label(on_top).on_hover_text(txt().on_top_bar_tip);
                    crate::topbar::report(ui, "on-top", r.rect);
                    if focused {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(txt().bar_keyboard)
                                .size(BAR_KBD_PT)
                                .color(theme.call),
                        );
                    }
                    // what the left part may not take (read next frame)
                    let used = ui.min_rect().width();
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(bar_row2_right_id(), used));
                });
            },
        );
    }

    /// The left part of the bar, small type: the banner while an alarm is current, else the
    /// tempo, the level, the callsign, and, when there is room left of the right part
    /// (`right_w` wide, T24.10), the exchange line (contest) and the state of the TNC port,
    /// in this order of importance. The callsign, the tempo and the level are always drawn.
    fn bar_left(&mut self, ui: &mut egui::Ui, right_w: f32) {
        // this row has room for one of them: an alarm goes before a note that came by itself
        let alarm = self.state.alert.banner_at(self.ui_time_s).is_some();
        if !(alarm && self.check_note_now().is_some())
            && self.bar_rig_note(ui, right_w, BAR_SMALL_PT)
        {
            return;
        }
        if let Some(a) = self.state.alert.banner_at(self.ui_time_s) {
            let r = ui.label(
                egui::RichText::new(crate::alert_ui::alert_title(a))
                    .size(BAR_SMALL_PT)
                    .strong()
                    .color(self.theme.mycall_fg),
            );
            crate::topbar::report(ui, "banner", r.rect);
            let r = ui.label(
                egui::RichText::new(fill(
                    txt().alert_line,
                    &[
                        &a.heard,
                        &self.alert_when(a, crate::recording::mmss(a.t_end)),
                        &format!("{:.0}", a.freq_hz),
                    ],
                ))
                .size(BAR_SMALL_PT)
                .monospace()
                .color(self.theme.mycall_fg),
            );
            crate::topbar::report(ui, "banner-line", r.rect);
            // the alarm takes the place of the state, not of the station the key goes to
            self.bar_next_ui(ui, right_w, BAR_SMALL_PT);
            return;
        }
        // an error of the start takes the place of the alarm banner (T39.44); the whole text on hover
        if let Some(e) = self.bar_error() {
            let line = e.line();
            let r = ui.label(
                egui::RichText::new(crate::settings_ui::truncate_chars(&line, BAR_ERROR_CHARS))
                    .size(BAR_SMALL_PT)
                    .strong()
                    .color(self.theme.error),
            );
            crate::topbar::report(ui, "error", r.on_hover_text(e.full_line()).rect);
            return;
        }
        // RTTY has no words per minute: the bar says rate, shift and mark tone instead
        // the state takes the place of the tempo while nothing runs or the input is silent (T39.43), in its short form
        let (speed, colour): (String, egui::Color32) = match self.bar_state_now() {
            // an IQ file that is open: the bar says so with its frequency, or a short form of its name (the panel has no room in this window)
            BarState::Stopped => self.stopped_bar_text(true),
            BarState::NoInput => (txt().bar_no_input.to_string(), self.theme.warn),
            BarState::Running if self.bar_running_text().is_some() => {
                self.bar_running_text().unwrap_or_default()
            }
            BarState::Running if self.extra.rtty_enabled => (self.rtty_status(), self.theme.text),
            BarState::Running => (
                format!("{} {}", self.current_wpm_text(), txt().wpm_unit),
                self.theme.text,
            ),
        };
        let r = ui.colored_label(colour, egui::RichText::new(speed).size(BAR_SMALL_PT));
        crate::topbar::report(ui, "wpm", r.rect);
        if self.band.is_none() {
            let r = ui.scope(|ui| self.level_meter(ui));
            crate::topbar::report(ui, "level", r.response.rect);
        }
        self.my_call_widget(ui, true);
        self.sync_exchange();
        // with the cards per channel the line is the one of the channel whose text stands beside it, with its frequency in front (RU6-12)
        let exch = (self.extra.workspace_kind() == crate::workspace::Workspace::Contest)
            .then(|| self.exchange_line_bar(self.bar_channel))
            .flatten();
        // room left for the optional items: the right part and a gap are kept free
        let mut room = ui.available_width() - right_w - 2.0 * ui.spacing().item_spacing.x - 8.0;
        // the station `Ctrl+Enter` goes to comes before the optional items, at least in its shortest form: without it the key refuses
        let next = self.bar_next.last();
        let next = next.map_or(0.0, |l| bar_line_w(ui, l, BAR_SMALL_PT));
        let home = self.bar_home_w(ui, room, BAR_SMALL_PT);
        if next <= room {
            room -= next + home;
        }
        let text_w = |ui: &egui::Ui, text: &str| {
            let font = egui::FontId::monospace(BAR_SMALL_PT);
            ui.painter()
                .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
                .size()
                .x
                + ui.spacing().item_spacing.x
        };
        // the exchange is shown once: not here when the text of the bar (the end of the newest
        // paragraph, drawn on the previous frame) already has it
        let tail: String = ui
            .ctx()
            .data(|d| d.get_temp::<String>(bar_tail_id()))
            .unwrap_or_default();
        let exch = exch.filter(|line| !tail_has_exchange(&tail, line));
        // the level in words, beside the meter (T39.46): an optional item, as the exchange line
        if let Some(w) = self.level_word_now().filter(|w| *w != LevelWord::Silent) {
            let text = fill(txt().level_status, &[crate::statusbar::level_word_text(w)]);
            if text_w(ui, &text) <= room {
                room -= text_w(ui, &text);
                let r = ui.colored_label(
                    self.level_word_colour(w),
                    egui::RichText::new(text).size(BAR_SMALL_PT),
                );
                if let Some(tip) = crate::statusbar::level_word_tip(w) {
                    r.on_hover_text(tip);
                }
            }
        }
        // the track of an IQ file that is listened to (T43.8): its frequency in the colour of its trace, so that the sound has a sign in
        // the small window too (an optional item, as the level)
        if let Some((text, tip)) = self
            .wide
            .as_ref()
            .and_then(crate::wide_wf_ui::WideUi::listen_badge)
        {
            let text = format!("\u{25b6} {text}");
            if text_w(ui, &text) <= room {
                room -= text_w(ui, &text);
                ui.colored_label(
                    crate::wide_wf_ui::LISTEN_COLOUR,
                    egui::RichText::new(text).size(BAR_SMALL_PT),
                )
                .on_hover_text(tip);
            }
        }
        if let Some(line) = exch {
            // a dot between the own callsign and the exchange: `SP9XYZ · S52AB: 5NN 15` is not one transmission
            let line = format!("· {line}");
            let w = text_w(ui, &line);
            if w <= room {
                room -= w;
                let job = crate::cards::line_job(
                    &line,
                    egui::FontId::monospace(BAR_SMALL_PT),
                    self.theme.text,
                    self.theme.zone_warn,
                );
                let areas = self.exchange_areas_of(self.bar_channel);
                let warning = crate::cards::bar_line_warning(&areas);
                let listed = self.listed_of(self.bar_channel);
                let once = self.once_of(self.bar_channel);
                let job = crate::cards::with_once(job, once.as_ref(), self.theme.by_ear());
                let by_ear = once.as_ref().map(|_| txt().card_by_ear);
                let warning = warning.as_deref().or(by_ear);
                let r = crate::listed::line_label(ui, job, &listed, warning, &self.theme);
                crate::topbar::report(ui, "exch", r.rect);
                self.bar_exchange_shown = true;
            }
        }
        let before = ui.available_width();
        self.bar_next_ui(ui, right_w, BAR_SMALL_PT);
        room -= before - ui.available_width();
        // the spot server (M41): a switch left on must be visible in the small window too; the short text when it fits, else the dot alone
        if let (Some(text), Some(full), Some(colour)) = (
            self.spots_bar_text(),
            self.spots_status_text(),
            self.spots_colour().or(Some(self.theme.text)),
        ) {
            let long = format!("\u{25cf} {text}");
            let w = text_w(ui, &long);
            let shown = if w <= room {
                room -= w;
                long
            } else {
                "\u{25cf}".to_string()
            };
            let r = ui.colored_label(colour, egui::RichText::new(shown).size(BAR_SMALL_PT));
            crate::topbar::report(ui, "spots", r.on_hover_text(full).rect);
        }
        if self.tnc_shown() {
            let (text, colour) = self.tnc_state_now();
            if text_w(ui, &text) <= room {
                let r = ui.colored_label(colour, egui::RichText::new(text).size(BAR_SMALL_PT));
                crate::topbar::report(ui, "tnc", r.rect);
            }
        }
    }
}

/// Size of the small items of the bar mode (tempo, callsign, exchange, TNC, "on top"), points: the
/// bar is read at a glance next to the logger, so none of it is smaller than this.
pub const BAR_SMALL_PT: f32 = 11.0;

/// The characters the bar has room for in the band mode at least: a frequency, a space and ten characters of the text (`DE SP9ABC`).
const BAND_TEXT_CHARS: f32 = 17.0;

/// Longest error text in the bar (its whole text is on hover; T39.44).
pub const BAR_ERROR_CHARS: usize = 60;

/// Longest TNC state in the top row of the compact window (`◐ TNC COM16: waiting for N1MM` fits); the rest is on hover.
pub const BAR_TNC_CHARS: usize = 30;

/// Memory key of the text the tail of the bar showed on the previous frame (the exchange line is
/// left out when the tail already shows it).
pub(crate) fn bar_tail_id() -> egui::Id {
    egui::Id::unique("compact-tail-text")
}

/// The same for the second row of the bar of two rows.
fn bar_row2_right_id() -> egui::Id {
    egui::Id::unique("compact-row2-right-width")
}

/// Memory key of the width of the right part of the bar mode, measured on the previous frame.
fn bar_right_id() -> egui::Id {
    egui::Id::unique("compact-right-width")
}

/// `(pressed, can_be_changed)` of the "on top" switch in a window mode (T24.4).
pub fn on_top_state(mode: WindowMode, always_on_top: bool) -> (bool, bool) {
    match mode {
        WindowMode::Compact => (true, false),
        WindowMode::Full => (always_on_top, true),
    }
}

/// Whether the full window is created on top: the remembered choice, except in the demo (its
/// window must not stay in front of the screenshots' owner) and when the bar is created first
/// (the bar is on top by itself).
pub fn starts_on_top(s: &Settings, demo: bool, compact: bool) -> bool {
    s.always_on_top && !demo && !compact
}

/// Whether the text of the bar already shows the exchange of the line (`DL1ABC 5NN 14 · słyszane 2×`:
/// the part before the count is looked for, ignoring the spacing).
pub fn tail_has_exchange(tail: &str, line: &str) -> bool {
    // the mark of a swap is not in the text of the bar: the line with it and the line without it are the same exchange (CR38b-8)
    let line = line
        .strip_prefix(crate::cards::BAR_SWAP_MARK)
        .unwrap_or(line);
    // the line has the colon of the sender (`DL1ABC: 5NN 14`), the text of the bar has the words as sent; a line of two areas
    // (`DL1ABC: 5NN 15 | S52AB: 5NN 14`) is in the text when both of its parts are
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let tail = squash(tail);
    let parts: Vec<String> = line
        .split(crate::cards::LINE_SEP)
        .filter(|p| p.trim() != crate::cards::LINE_EMPTY)
        .map(|p| {
            let core = p.split(" · ").next().unwrap_or(p);
            // a sender that is not known (`?: 5NN 14`) is not in the text either
            squash(
                &core
                    .strip_prefix("?: ")
                    .unwrap_or(core)
                    .replacen(": ", " ", 1),
            )
        })
        .collect();
    !parts.is_empty()
        && parts
            .iter()
            .all(|p| !p.is_empty() && tail.contains(p.as_str()))
}

/// The text size of the bar: the size from the settings, at most what the height of the row
/// holds (a line of text needs about 1.4 of its size).
pub fn bar_font_size(window_h: f32) -> f32 {
    (window_h * 0.4).clamp(18.0, 48.0)
}

/// Rows of the bar (T39.43): two from [`BAR_TWO_ROWS_H`] points of window height, else one.
pub fn bar_rows(window_h: f32) -> usize {
    if window_h >= BAR_TWO_ROWS_H {
        2
    } else {
        1
    }
}

/// The height from which the bar has two rows (points).
pub const BAR_TWO_ROWS_H: f32 = 96.0;

/// Size of the second row of the bar (the state, the meter, the callsign, the TNC port, the way back), points.
pub const BAR_ROW2_PT: f32 = 14.0;

/// Share of the second row of the two-row bar that an error of the start may take (T39.58).
pub const ROW2_ERROR_SHARE: f32 = 0.4;

/// Size of the keyboard label of the bar while the window has the focus, points.
pub const BAR_KBD_PT: f32 = 12.0;

/// Seconds without any input level after which the bar says "no input signal" (T23.5).
pub const NO_INPUT_AFTER_S: f64 = 5.0;

/// What the bar says in its state place (T39.43).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarState {
    /// The decoder runs: the tempo.
    Running,
    /// The decoder is stopped: `■ STOPPED · Ctrl+Shift+Enter`.
    Stopped,
    /// The decoder runs but the input has been silent for [`NO_INPUT_AFTER_S`]: `no input signal`.
    NoInput,
}

/// The state in one row of the bar: the words before the shortcut (`■ STOPPED · Ctrl+Shift+Enter` gives `■ STOPPED`).
pub fn short_state(text: &str) -> &str {
    text.split(" · ").next().unwrap_or(text)
}

/// The state place of the bar: stopped when nothing runs, no input when the level has been below -100 dBFS for
/// [`NO_INPUT_AFTER_S`] seconds (`quiet_for_s` is how long), else running.
pub fn bar_state(running: bool, peak_dbfs: f32, quiet_for_s: f64) -> BarState {
    if !running {
        BarState::Stopped
    } else if peak_dbfs <= crate::statusbar::SILENT_DBFS && quiet_for_s > NO_INPUT_AFTER_S {
        BarState::NoInput
    } else {
        BarState::Running
    }
}

/// The end of `spans` that fits in `width` points at `size`: starts from the estimate of
/// `chars_that_fit`, replaces line breaks by spaces and drops characters from the start while
/// `measure` (the real width of the spans in points) says the text is still too wide.
pub fn fit_tail(
    spans: &[Span],
    width: f32,
    size: f32,
    measure: impl Fn(&[Span]) -> f32,
) -> Vec<Span> {
    let flat: Vec<Span> = spans
        .iter()
        .map(|s| {
            let mut s = s.clone();
            s.text = s.text.replace('\n', " ");
            s
        })
        .collect();
    // the estimate may be too small for narrow fonts: allow it to grow, then trim by measure
    let start = chars_that_fit(width, size) + 4;
    let chars: Vec<char> = flat.iter().flat_map(|s| s.text.chars()).collect();
    let mut n = start;
    while n > 0 {
        // only the borders between words are measured: a table does this for every row of every picture
        if !cut_in_word(&chars, n) {
            let t = tail_spans(&flat, n);
            if measure(&t) <= width {
                return t;
            }
        }
        n -= 1;
    }
    // one run wider than the bar (RYRYRY…, a long noise run): no cut avoids a word, so the plain end of the text
    // with a "…" in front (L5-7), never an empty bar
    for n in (1..=start).rev() {
        let mut t = tail_spans(&flat, n);
        if let Some(first) = t.first() {
            let mut dots = first.clone();
            dots.text = "…".into();
            dots.hover = None;
            t.insert(0, dots);
        }
        if measure(&t) <= width {
            return t;
        }
    }
    Vec::new()
}

/// True when keeping the last `n` characters of `spans` cuts a word in two: the character before the cut and the
/// first one kept are both not white space. (A tail that starts with half a callsign reads as another callsign.)
#[cfg(test)]
fn cuts_a_word(spans: &[Span], n: usize) -> bool {
    let chars: Vec<char> = spans.iter().flat_map(|s| s.text.chars()).collect();
    cut_in_word(&chars, n)
}

/// [`cuts_a_word`] on the characters of the text.
fn cut_in_word(chars: &[char], n: usize) -> bool {
    let Some(cut) = chars.len().checked_sub(n).filter(|c| *c > 0) else {
        return false;
    };
    chars.get(cut).is_some_and(|c| !c.is_whitespace()) && !chars[cut - 1].is_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefs() -> WindowPrefs {
        WindowPrefs {
            compact_size: DEFAULT_COMPACT,
            compact_rect: None,
            compact_decorations: true,
            full_rect: None,
            always_on_top: false,
        }
    }

    fn has(v: &[WinCmd], c: WinCmd) -> bool {
        v.contains(&c)
    }

    #[test]
    fn the_bar_goes_on_top_at_its_size() {
        let v = commands_for(WindowMode::Compact, &prefs());
        assert!(has(&v, WinCmd::AlwaysOnTop(true)));
        assert!(has(&v, WinCmd::Size(900.0, 110.0)));
        assert!(has(&v, WinCmd::MinSize(480.0, 80.0)));
        assert!(has(&v, WinCmd::Decorations(true)));
        assert!(
            !v.iter().any(|c| matches!(c, WinCmd::Position(..))),
            "no place known yet"
        );
        // the minimum size comes before the size
        let min = v
            .iter()
            .position(|c| matches!(c, WinCmd::MinSize(..)))
            .unwrap();
        let size = v
            .iter()
            .position(|c| matches!(c, WinCmd::Size(..)))
            .unwrap();
        assert!(min < size);
    }

    #[test]
    fn the_bar_without_a_title_bar_and_at_its_remembered_place() {
        let p = WindowPrefs {
            compact_decorations: false,
            compact_rect: Some([10.0, 20.0, 700.0, 100.0]),
            ..prefs()
        };
        let v = commands_for(WindowMode::Compact, &p);
        assert!(has(&v, WinCmd::Decorations(false)));
        assert!(has(&v, WinCmd::Size(700.0, 100.0)));
        assert!(has(&v, WinCmd::Position(10.0, 20.0)));
        // a bar remembered smaller than the minimum is raised to it
        let tiny = WindowPrefs {
            compact_rect: Some([0.0, 0.0, 100.0, 20.0]),
            ..prefs()
        };
        assert!(has(
            &commands_for(WindowMode::Compact, &tiny),
            WinCmd::Size(480.0, 80.0)
        ));
    }

    #[test]
    fn the_full_window_gets_its_frame_level_and_place_back() {
        let v = commands_for(WindowMode::Full, &prefs());
        assert!(has(&v, WinCmd::Decorations(true)));
        assert!(has(&v, WinCmd::AlwaysOnTop(false)));
        assert!(has(&v, WinCmd::MinSize(640.0, 360.0)));
        let p = WindowPrefs {
            always_on_top: true,
            full_rect: Some([50.0, 60.0, 1100.0, 700.0]),
            ..prefs()
        };
        let v = commands_for(WindowMode::Full, &p);
        assert!(
            has(&v, WinCmd::AlwaysOnTop(true)),
            "the option of the full window"
        );
        assert!(has(&v, WinCmd::Size(1100.0, 700.0)));
        assert!(has(&v, WinCmd::Position(50.0, 60.0)));
    }

    #[test]
    fn the_two_geometries_are_independent() {
        let p = WindowPrefs {
            compact_rect: Some([1.0, 2.0, 800.0, 90.0]),
            full_rect: Some([300.0, 400.0, 1000.0, 600.0]),
            ..prefs()
        };
        let c = commands_for(WindowMode::Compact, &p);
        let f = commands_for(WindowMode::Full, &p);
        assert!(has(&c, WinCmd::Position(1.0, 2.0)) && !has(&c, WinCmd::Position(300.0, 400.0)));
        assert!(has(&f, WinCmd::Position(300.0, 400.0)) && !has(&f, WinCmd::Position(1.0, 2.0)));
    }

    #[test]
    fn the_mode_toggles_and_commands_map_to_viewport_commands() {
        assert_eq!(WindowMode::Full.toggled(), WindowMode::Compact);
        assert_eq!(WindowMode::Compact.toggled(), WindowMode::Full);
        assert!(matches!(
            WinCmd::AlwaysOnTop(true).to_viewport(),
            egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)
        ));
        assert!(matches!(
            WinCmd::AlwaysOnTop(false).to_viewport(),
            egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal)
        ));
        assert!(matches!(
            WinCmd::Size(1.0, 2.0).to_viewport(),
            egui::ViewportCommand::InnerSize(_)
        ));
    }

    fn span(t: &str) -> Span {
        Span {
            text: t.into(),
            low_confidence: false,
            changed: false,
            hover: None,
            warning: false,
            kind: cw_lang::words::WordKind::Plain,
            call: None,
            alarm: None,
            alt_mark: None,
            sup: false,
            gone: false,
            unsettled: false,
        }
    }

    #[test]
    fn the_tail_keeps_the_newest_characters_and_the_look_of_the_cut_span() {
        let mut a = span("CQ DE ");
        a.low_confidence = true;
        let spans = vec![a, span("SP9XYZ")];
        let t = tail_spans(&spans, 9);
        assert_eq!(
            t.iter().map(|s| s.text.as_str()).collect::<String>(),
            "DE SP9XYZ"
        );
        assert!(t[0].low_confidence, "the cut span keeps its look");
        assert_eq!(tail_spans(&spans, 100).len(), 2);
        assert_eq!(tail_spans(&spans, 6).len(), 1);
        assert!(tail_spans(&spans, 0).is_empty());
        assert!(tail_spans(&[], 5).is_empty());
        // multibyte text is cut by characters
        let z = tail_spans(&[span("żółć")], 2);
        assert_eq!(z[0].text, "łć");
    }

    #[test]
    fn how_many_characters_fit() {
        assert_eq!(chars_that_fit(900.0, 20.0), 75);
        assert_eq!(chars_that_fit(0.0, 20.0), 0);
        assert!(chars_that_fit(900.0, 48.0) < chars_that_fit(900.0, 12.0));
    }

    #[test]
    fn the_bar_text_fits_the_width_and_keeps_the_newest_characters() {
        let spans = vec![span("CQ TEST DE\nSP9XYZ SP9XYZ K")];
        // a fake font: 10 points per character
        let m = |sp: &[Span]| {
            sp.iter()
                .map(|s| s.text.chars().count() as f32 * 10.0)
                .sum()
        };
        let t = fit_tail(&spans, 100.0, 16.0, m);
        let txt: String = t.iter().map(|s| s.text.as_str()).collect();
        assert!(txt.chars().count() <= 10);
        assert!("CQ TEST DE SP9XYZ SP9XYZ K".ends_with(&txt));
        assert!(txt.ends_with(" K"));
        // wider than the text: the whole text, line break turned into a space
        let all = fit_tail(&spans, 1000.0, 16.0, m);
        assert_eq!(
            all.iter().map(|s| s.text.as_str()).collect::<String>(),
            "CQ TEST DE SP9XYZ SP9XYZ K"
        );
        // the cut never falls inside a word: "SP9XYZ" is not shown as "9XYZ" (9 characters would fit)
        let t = fit_tail(&spans, 90.0, 16.0, m);
        let txt: String = t.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(txt.trim_start(), "SP9XYZ K", "{txt:?}");
        assert!(!cuts_a_word(&spans, 8) && !cuts_a_word(&spans, 9) && cuts_a_word(&spans, 10));
        // a run wider than the bar has no place to cut: its end with an ellipsis, not an empty bar (L5-7)
        let run = vec![span("RYRYRYRYRYRYRYRYRYRYRYRYRYRYRY")];
        let t = fit_tail(&run, 200.0, 16.0, m);
        let txt: String = t.iter().map(|s| s.text.as_str()).collect();
        assert!(txt.starts_with('…') && txt.ends_with("RYRY"), "{txt:?}");
        assert_eq!(txt.chars().count(), 20, "{txt:?}");
        // no room at all: nothing
        assert!(fit_tail(&spans, 5.0, 16.0, m).is_empty());
        assert!(fit_tail(&[], 100.0, 16.0, m).is_empty());
    }

    #[test]
    fn the_bar_text_grows_with_the_window_height_between_18_and_48_points() {
        // 40 % of the height: 110 points give 44, 80 give 32 (T23.5); the limits hold at both ends
        assert!((bar_font_size(110.0) - 44.0).abs() < 1e-4);
        assert!((bar_font_size(80.0) - 32.0).abs() < 1e-4);
        assert!((bar_font_size(30.0) - 18.0).abs() < 1e-4);
        assert!((bar_font_size(400.0) - 48.0).abs() < 1e-4);
    }

    #[test]
    fn the_bar_has_two_rows_from_96_points_and_one_below() {
        assert_eq!(bar_rows(110.0), 2);
        assert_eq!(bar_rows(96.0), 2);
        assert_eq!(bar_rows(95.0), 1);
        assert_eq!(bar_rows(80.0), 1);
    }

    #[test]
    fn the_one_row_bar_drops_the_shortcut_from_the_state() {
        assert_eq!(short_state("■ STOPPED · Ctrl+Shift+Enter"), "■ STOPPED");
        assert_eq!(short_state("no input signal"), "no input signal");
    }

    #[test]
    fn the_state_place_says_stopped_no_input_or_running() {
        // nothing runs: stopped, whatever the level
        assert_eq!(bar_state(false, -20.0, 0.0), BarState::Stopped);
        // running with a signal: the tempo
        assert_eq!(bar_state(true, -20.0, 0.0), BarState::Running);
        // silent for less than five seconds: still running (the tempo)
        assert_eq!(bar_state(true, -120.0, 4.0), BarState::Running);
        // silent (below -100 dBFS) for more than five seconds: no input
        assert_eq!(bar_state(true, -120.0, 6.0), BarState::NoInput);
        // a quiet level above -100 dBFS is not "no input"
        assert_eq!(bar_state(true, -60.0, 6.0), BarState::Running);
    }

    #[test]
    fn the_on_top_switch_shows_the_state_of_each_window() {
        // the full window follows the setting and may be changed
        assert_eq!(on_top_state(WindowMode::Full, false), (false, true));
        assert_eq!(on_top_state(WindowMode::Full, true), (true, true));
        // the bar is always on top; the setting does not matter and cannot be changed there
        assert_eq!(on_top_state(WindowMode::Compact, false), (true, false));
        assert_eq!(on_top_state(WindowMode::Compact, true), (true, false));
    }

    #[test]
    fn the_remembered_on_top_state_is_applied_when_the_window_is_created() {
        let on = Settings {
            always_on_top: true,
            ..Settings::default()
        };
        assert!(starts_on_top(&on, false, false));
        assert!(!starts_on_top(&Settings::default(), false, false));
        assert!(!starts_on_top(&on, true, false), "not in the demo");
        assert!(
            !starts_on_top(&on, false, true),
            "the bar is on top by itself"
        );
    }

    /// Lays the bar mode out headlessly at this width, for a few frames; the rectangles that
    /// the bar reported, and the window.
    fn bar_rects(
        app: &mut crate::app::CwApp,
        ctx: &egui::Context,
        width: f32,
    ) -> Vec<(&'static str, egui::Rect)> {
        bar_rects_h(app, ctx, width, MIN_COMPACT.1)
    }

    /// [`bar_rects`] at any height (the two-row bar needs 96 points and more).
    fn bar_rects_h(
        app: &mut crate::app::CwApp,
        ctx: &egui::Context,
        width: f32,
        height: f32,
    ) -> Vec<(&'static str, egui::Rect)> {
        let mut rects = Vec::new();
        for _ in 0..4 {
            ctx.data_mut(|d| {
                d.remove::<Vec<(&'static str, egui::Rect)>>(crate::topbar::rects_id());
            });
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, height),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.compact_ui(ui));
            out.textures_delta.clear();
            rects = ctx
                .data(|d| d.get_temp::<Vec<(&'static str, egui::Rect)>>(crate::topbar::rects_id()))
                .unwrap_or_default();
        }
        rects
    }

    #[test]
    fn the_bar_mode_never_overlaps_down_to_its_minimum_width() {
        use cw_engine::EngineEvent;
        let d = cw_testkit::temp_dir().join(format!("cw-app-compact-rects-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut settings = Settings {
            my_call: "SP9XYZ/QRP".into(),
            tnc_port: "COM16".into(),
            ..Settings::default()
        };
        settings.switch_workspace(crate::workspace::Workspace::Contest);
        let mut app = crate::app::CwApp::with_settings(settings, d.join("settings.json"));
        app.decoder_by_mode = [crate::models::DecoderChoice::Classic; 2];
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        crate::theme::Theme::apply(&ctx, crate::theme::ThemeChoice::Dark);
        // an exchange in the line of the bar
        app.state.apply(EngineEvent::Status {
            stream_time_s: 1.0,
            channels: vec![cw_engine::ChannelInfo {
                channel: 0,
                freq_hz: 600.0,
                wpm: Some(25.0),
                key_silence_s: None,
                snr_db: None,
            }],
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
        for (i, c) in "DL1ABC 5NN 14 ".chars().enumerate() {
            app.state.apply(EngineEvent::Char {
                channel: 0,
                ch: cw_core::decoder::DecodedChar::new(
                    if c == ' ' {
                        cw_core::token::SPACE
                    } else {
                        cw_core::token::encode(&c.to_string()).unwrap()[0]
                    },
                    2.0 + 0.1 * i as f64,
                    0.9,
                ),
            });
        }
        let mut seen_exch = false;
        for width in [480.0, 520.0, 560.0, 640.0, 720.0, 900.0, 1200.0] {
            let rects = bar_rects(&mut app, &ctx, width);
            let screen =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, MIN_COMPACT.1));
            for (n, r) in &rects {
                assert!(
                    screen.expand(0.5).contains_rect(*r),
                    "@{width}: {n} {r:?} leaves the window"
                );
            }
            for (i, (a, ra)) in rects.iter().enumerate() {
                for (b, rb) in &rects[i + 1..] {
                    let both = ra.intersect(*rb);
                    assert!(
                        both.width() <= 0.1 || both.height() <= 0.1,
                        "@{width}: {a} {ra:?} overlaps {b} {rb:?}"
                    );
                }
            }
            for must in ["wpm", "level", "call", "window", "on-top"] {
                assert!(
                    rects.iter().any(|(n, _)| *n == must),
                    "@{width}: {must} is missing"
                );
            }
            seen_exch |= rects.iter().any(|(n, _)| *n == "exch");
        }
        assert!(seen_exch, "the exchange line shows when there is room");
    }

    /// An app in the Contest area whose channel 0 has sent `texts` (each `(start time, text)`).
    fn bar_app(texts: &[(f64, &str)]) -> (crate::app::CwApp, egui::Context) {
        use cw_engine::EngineEvent;
        let d = cw_testkit::temp_dir().join(format!(
            "cw-app-compact-once-{}-{}",
            std::process::id(),
            texts.len()
        ));
        std::fs::remove_dir_all(&d).ok();
        let mut settings = Settings {
            my_call: "SP9XYZ".into(),
            ..Settings::default()
        };
        settings.switch_workspace(crate::workspace::Workspace::Contest);
        let mut app = crate::app::CwApp::with_settings(settings, d.join("settings.json"));
        // the classic decoder: no model file is needed, so no missing-model error takes the place of the bar's left part (T39.44)
        app.decoder_by_mode = [crate::models::DecoderChoice::Classic; 2];
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        crate::theme::Theme::apply(&ctx, crate::theme::ThemeChoice::Dark);
        app.state.apply(EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 600.0,
            time_s: 0.0,
        });
        for (t0, text) in texts {
            for (i, c) in text.chars().enumerate() {
                app.state.apply(EngineEvent::Char {
                    channel: 0,
                    ch: cw_core::decoder::DecodedChar::new(
                        if c == ' ' {
                            cw_core::token::SPACE
                        } else {
                            cw_core::token::encode(&c.to_string()).unwrap()[0]
                        },
                        t0 + 0.1 * i as f64,
                        0.9,
                    ),
                });
            }
        }
        (app, ctx)
    }

    #[test]
    fn the_two_row_bar_shows_an_error_in_the_state_row_and_the_text_in_the_first() {
        // T39.58: at 900x110 the error was a giant line over the text; now the text stays in the first row
        // and the error, shortened, is in the second row, before the callsign
        let (mut app, ctx) = bar_app(&[(0.0, "CQ CQ DE SP9XYZ")]);
        app.ui_error = Some(
            "the requested audio device is not available, it may have been disconnected".into(),
        );
        let rects = bar_rects_h(&mut app, &ctx, 900.0, 110.0);
        let find = |k: &str| rects.iter().find(|(n, _)| *n == k).map(|(_, r)| *r);
        let error = find("error").expect("the error is drawn");
        let tail = find("tail").expect("the text stays in the first row");
        assert!(error.min.y > tail.min.y, "{error:?} is below {tail:?}");
        assert!(
            tail.max.y <= error.min.y + 1.0,
            "the text row ends above the error: {tail:?} {error:?}"
        );
        assert!(error.right() <= 900.0, "inside the window: {error:?}");
        assert!(
            find("wpm").is_none(),
            "the error takes the state's place, not both"
        );
        let call = find("call").expect("the callsign stays in the second row");
        assert!(
            call.left() >= error.right(),
            "the callsign comes after the error: {call:?} {error:?}"
        );
    }

    /// T67.16: the alarm of the second opinion has more to say. It is whole in the first row, and the second row keeps its place.
    #[test]
    fn the_alarm_of_the_second_opinion_fits_in_the_first_row() {
        use crate::strings::{with_lang, Lang};
        for (lang, second) in Lang::ALL.into_iter().flat_map(|l| [(l, false), (l, true)]) {
            with_lang(lang, || {
                let (mut app, ctx) = bar_app(&[(0.0, "CQ CQ DE SP9XYZ")]);
                let hit = crate::alert::PendingHit {
                    hit: cw_lang::owncall::OwnCallHit {
                        kind: cw_lang::owncall::OwnCallKind::Exact,
                        channel: 0,
                        t_start: 1.0,
                        t_end: 2.0,
                        heard: "SP9XYZ".into(),
                        cost: 0.0,
                    },
                    freq_hz: 1703.0,
                    watched: None,
                    t_para: 0.5,
                    second,
                };
                assert!(app.state.alert.register(hit, None, app.ui_time_s));
                app.state.stream_time_s = 17.0;
                for width in [640.0, 900.0, 1200.0] {
                    let rects = bar_rects_h(&mut app, &ctx, width, 110.0);
                    let find = |k: &str| rects.iter().find(|(n, _)| *n == k).map(|(_, r)| *r);
                    let line = find("banner").expect("the alarm is drawn");
                    let what = format!("{lang:?} {second} {width}: {line:?}");
                    assert!(line.left() >= 0.0 && line.right() <= width, "{what}");
                    assert!(line.height() > 20.0, "{what}");
                    let call = find("call").expect("the callsign stays in the second row");
                    assert!(
                        call.left() >= 0.0 && call.min.y > line.min.y,
                        "{what}, {call:?}"
                    );
                }
            });
        }
    }

    #[test]
    fn the_alarm_line_drops_the_tone_first_and_shrinks_last() {
        let lines = alarm_lines("⚑ X", "SP9XYZ", "15 s", 703.4);
        assert!(lines[0].ends_with("703 Hz") && lines[0].starts_with("⚑ X  "));
        assert!(lines[1].ends_with("15 s") && lines[0].starts_with(&lines[1]));
        // one unit of width for each letter
        let fit = |width: f32| fit_line(&lines, width, 40.0, |s| s.chars().count() as f32);
        let long = lines[0].chars().count() as f32;
        let short = lines[1].chars().count() as f32;
        assert_eq!(fit(long), (lines[0].clone(), 40.0));
        assert_eq!(fit(long - 1.0), (lines[1].clone(), 40.0));
        let (line, size) = fit(short / 2.0);
        assert!(line == lines[1] && size > 19.0 && size < 20.0, "{size}");
    }

    #[test]
    fn t5010_p5_the_bar_has_a_next_station_line_only_in_the_contest_area() {
        let (mut app, _ctx) = bar_app(&[(0.0, "CQ TEST DL1ABC ")]);
        // the Radar of a frame is on in the Contest area only (the DX area has no Radar card since 2026-12-21); with it off the bar has no line
        use crate::workspace::Workspace;
        assert!(crate::run::radar_area(Workspace::Contest));
        assert!(
            !crate::run::radar_area(Workspace::Dx) && !crate::run::radar_area(Workspace::Ragchew)
        );
        app.state.radar_on = false;
        assert!(app.bar_next_line().is_empty());
        // on, but nothing to propose (no session runs): no line either
        app.state.radar_on = true;
        assert!(app.bar_next_line().is_empty());
    }

    #[test]
    fn func27_the_key_works_only_while_the_bar_shows_the_station_and_the_bar_says_what_came_of_it()
    {
        let (mut app, ctx) = bar_app(&[(0.0, "TEST ")]);
        let mut cfg = Settings::default().to_engine_config(8000);
        cfg.decoder = cw_engine::DecoderKind::Classic;
        let silence = crate::demo::DemoSource::with_rate(vec![0.0; 80_000], 1.0, 8000);
        app.worker = Some(
            cw_engine::worker::Worker::spawn(cfg, Box::new(silence))
                .unwrap()
                .0,
        );
        app.state.radar_on = true;
        app.state.radar.on_opened(3, 640.0, 0.0);
        let mut t = 1.0;
        for c in "CQ TEST DL1ABC TEST ".chars() {
            let token = match c {
                ' ' => cw_core::token::SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            let ch = crate::state::tests::ch(token, t);
            app.state.radar.on_char(3, &ch);
            t += 0.2;
        }
        app.state.stream_time_s = t;
        let height = [MIN_COMPACT.1, 110.0];
        for h in height {
            // FUNC2.9: the smallest bar has the short form of the line, so the key works there too
            for (width, shown) in [(1600.0, true), (MIN_COMPACT.0, true)] {
                let rects = bar_rects_h(&mut app, &ctx, width, h);
                let has = |k: &str| rects.iter().any(|(n, _)| *n == k);
                assert_eq!(has("next"), shown, "{width}x{h}");
                assert_eq!(app.queue_shown, shown, "{width}x{h}");
                assert!(!has("rig-note"));
            }
        }
        // a long note leaves the next station its place, so that the key can be pressed again
        app.rig_note = Some((
            txt().rig_refuse_changed.to_string(),
            std::time::Instant::now(),
        ));
        for h in height {
            for width in [800.0, 1000.0, 1600.0] {
                bar_rects_h(&mut app, &ctx, width, h);
                assert!(app.queue_shown, "{width}x{h}");
            }
        }
        // FUNC2.13: the way back stands there too where it has room, and never instead of the next station; without the queue it is not there
        app.extra.rig_tune = true;
        app.extra.rig_source = "rigctld".into();
        app.extra.rig_addr = crate::rig::tests::radio("0").0;
        let end = std::time::Instant::now() + std::time::Duration::from_secs(4);
        while app.radio_reading().is_none() && std::time::Instant::now() < end {
            app.sync_rig(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.note_jump(7_025_000.0, 7_030_000.0);
        for note in [true, false] {
            if !note {
                app.rig_note = None;
            }
            for h in height {
                for width in [MIN_COMPACT.0, 560.0, 640.0, 800.0, 1000.0, 1600.0] {
                    let rects = bar_rects_h(&mut app, &ctx, width, h);
                    let find = |k: &str| rects.iter().find(|(n, _)| *n == k).map(|(_, r)| *r);
                    if width >= 800.0 || !note {
                        assert!(app.queue_shown, "{width}x{h} {note}");
                    }
                    assert_eq!(app.home_shown, find("home").is_some());
                    let right = find("on-top").expect("the label at the right");
                    if let Some(home) = find("home") {
                        assert!(home.right() <= right.left(), "{width}x{h}: {home:?}");
                    }
                    assert!(app.home_shown || width < 1600.0, "{width}x{h} {note}");
                }
            }
        }
        app.extra.workspace = crate::workspace::Workspace::Dx.as_str().into();
        bar_rects_h(&mut app, &ctx, 1600.0, 110.0);
        assert!(!app.home_shown);
        app.extra.workspace = crate::workspace::Workspace::Contest.as_str().into();
        app.home = None;
        // a refusal is seen at every size, over an alarm or an error too, and inside the window
        app.ui_error = Some("no audio device".into());
        app.rig_note = Some((
            txt().rig_refuse_hidden.to_string(),
            std::time::Instant::now(),
        ));
        for h in height {
            for width in [1600.0, MIN_COMPACT.0] {
                let rects = bar_rects_h(&mut app, &ctx, width, h);
                let find = |k: &str| rects.iter().find(|(n, _)| *n == k).map(|(_, r)| *r);
                let note = find("rig-note").expect("the note");
                let right = find("on-top").expect("the label at the right");
                assert!(
                    note.right() <= right.left(),
                    "{width}x{h} {note:?} {right:?}"
                );
            }
        }
    }

    #[test]
    fn the_exchange_is_shown_once_in_the_bar() {
        // the newest paragraph has the exchange: the line leaves it to the text of the bar
        let (mut app, ctx) = bar_app(&[(2.0, "DL1ABC 5NN 14 ")]);
        let rects = bar_rects(&mut app, &ctx, 1200.0);
        assert!(rects.iter().any(|(n, _)| *n == "tail"));
        assert!(
            !rects.iter().any(|(n, _)| *n == "exch"),
            "the exchange would be there twice"
        );
        // the newest paragraph is something else (QRZ?): the line keeps the exchange of the QSO
        let (mut app, ctx) = bar_app(&[(2.0, "DL1ABC 5NN 14 "), (30.0, "QRZ ")]);
        let rects = bar_rects(&mut app, &ctx, 1200.0);
        assert!(
            rects.iter().any(|(n, _)| *n == "exch"),
            "the exchange line shows what the text does not"
        );
    }

    #[test]
    fn the_exchange_found_in_the_text_is_told_from_one_that_is_not() {
        assert!(tail_has_exchange(
            "CQ TEST DL1ABC 5NN 14",
            "DL1ABC 5NN 14 · słyszane 2×"
        ));
        assert!(tail_has_exchange("DL1ABC  5NN   14", "DL1ABC 5NN 14"));
        // CR38b-8: the mark of a swap in front of the line does not change what the text has
        assert!(tail_has_exchange("DL1ABC 5NN 14", "⇄ DL1ABC 5NN 14"));
        assert!(tail_has_exchange("DL1ABC 5NN 14", "DL1ABC 5NN 14"));
        assert!(!tail_has_exchange("QRZ", "DL1ABC 5NN 14"));
        // the colon of the sender is not in the text of the bar
        assert!(tail_has_exchange(
            "TU DL1ABC 5NN 14 K",
            "DL1ABC: 5NN 14 · słyszane 2×"
        ));
        assert!(!tail_has_exchange("QRZ", "DL1ABC: 5NN 14"));
        assert!(!tail_has_exchange("DL1ABC 5NN 14", ""));
        // two areas: the text must hold both, a dash says nothing (RU-10)
        assert!(tail_has_exchange(
            "DL1ABC 5NN 15 S52AB 5NN 14",
            "DL1ABC: 5NN 15 | S52AB: 5NN 14 · słyszane 2×"
        ));
        assert!(!tail_has_exchange(
            "DL1ABC 5NN 15",
            "DL1ABC: 5NN 15 | S52AB: 5NN 14"
        ));
        assert!(tail_has_exchange("DL1ABC 5NN 15", "DL1ABC: 5NN 15 | –"));
        assert!(!tail_has_exchange("QRZ", "– | –"));
        assert!(tail_has_exchange("DL1ABC 5NN 14", "– | ?: 5NN 14"));
    }

    #[test]
    fn nothing_in_the_bar_is_smaller_than_eleven_points() {
        let (mut app, ctx) = bar_app(&[(2.0, "DL1ABC 5NN 14 "), (30.0, "QRZ ")]);
        app.extra.tnc_port = "COM16".into();
        fn sizes(shape: &egui::Shape, out: &mut Vec<f32>) {
            match shape {
                egui::Shape::Text(t) => {
                    out.extend(t.galley.job.sections.iter().map(|s| s.format.font_id.size))
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| sizes(s, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, MIN_COMPACT.1),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.compact_ui(ui));
            out.textures_delta.clear();
            all.clear();
            for c in &out.shapes {
                sizes(&c.shape, &mut all);
            }
        }
        assert!(all.len() > 5, "the bar drew its texts");
        let smallest = all.iter().copied().fold(f32::MAX, f32::min);
        assert!(smallest >= 11.0 - 1e-3, "{smallest} pt: {all:?}");
    }
}
