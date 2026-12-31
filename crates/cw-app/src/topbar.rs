//! The top bar (T15.4): one row with what the operator touches while operating.

use crate::app::CwApp;
use crate::bardata::{self, BarStep, BAR_STEPS};
use crate::recording::mmss;
use crate::settings::ModeChoice;
use crate::settings::ProfileChoice;
use crate::settings_ui::SettingsTab;
use crate::strings::{fill, s as txt};
use crate::theme::Theme;

/// Width of the button with the folder icon, points.
const FOLDER_BUTTON_WIDTH: f32 = 28.0;
/// Width of the field of the frequency (a drag value that is typed too), points: the same drawn and typed, so that the
/// bar does not shift when the field takes the focus (L7-U6), and as narrow as the page's (about 64).
const FREQ_FIELD_WIDTH: f32 = 64.0;
/// Width of the gap that divides the groups of the bar, points (the spacing on both sides of it is counted apart): the vertical
/// lines are gone (T51.4), the element stays 2 points wide (the page's vectors count it), so the groups stand 18 points apart (8 + 2 + 8).
const SEPARATOR_WIDTH: f32 = 2.0;

/// The gap between two groups of the bar or of the footer (it replaces the thin vertical line: T51.4).
pub(crate) fn bar_gap(ui: &mut egui::Ui) {
    ui.add_space(SEPARATOR_WIDTH);
}

/// The width of `text` in the font of the body, points: what [`strip_line`] needs to know of the next part of a strip.
pub(crate) fn body_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let ink = ui.visuals().text_color();
    ui.painter()
        .layout_no_wrap(text.to_string(), font, ink)
        .size()
        .x
}

/// The line between two parts of a strip that wraps, when the next part (`next_w` points wide) stands in the same row; otherwise the next
/// row begins, without a line left at the end of this one.
pub(crate) fn strip_line(ui: &mut egui::Ui, next_w: f32) {
    let line_w = 6.0 + 2.0 * ui.spacing().item_spacing.x;
    if ui.available_size_before_wrap().x >= line_w + next_w {
        ui.separator();
    } else {
        strip_row(ui);
    }
}

/// The next row of a strip that wraps, as high as the first one, so that a label stands level with the button or the slider after it.
pub(crate) fn strip_row(ui: &mut egui::Ui) {
    ui.end_row();
    ui.set_row_height(ui.spacing().interact_size.y);
}
/// Slack kept when the widths of the parts are added up (points): the layout of the parts is measured, not exact.
const FIT_SLACK: f32 = 2.0;

/// Height of the top bar in one row, points.
pub const BAR_HEIGHT: f32 = 48.0;
/// Height of the top bar when it does not fit in one row and wraps into two (T24.10), points.
pub const BAR_HEIGHT_TWO_ROWS: f32 = 80.0;
/// Height of one row of the two-row bar, points.
const ROW_HEIGHT: f32 = 32.0;
/// Horizontal margin of the panel of the bar (`Frame::side_top_panel`), both sides together.
const PANEL_MARGINS: f32 = 32.0;
/// The gap between the buttons of the switch of the work areas, points.
const AREA_GAP: f32 = 0.0;
/// Free space kept between the two groups of the bar in one row, points.
const GROUP_GAP: f32 = 16.0;

/// The widths of the parts of the end of the left group, points: measured from the texts in the bar, with the widest text each
/// of them can have (the speed `88`, the level `overload` or `-99 dBFS`, the time `88:88`), so that a change of the value
/// never changes the plan (L8-b4).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TailWidths {
    /// The speed readout.
    pub tempo: f32,
    /// The level meter with its value.
    pub meter: f32,
    /// The button with the whole name.
    pub whole: f32,
    /// The button with `WAV…`.
    pub short: f32,
    /// The button with the folder icon.
    pub icon: f32,
}

#[cfg(test)]
impl TailWidths {
    /// The widths of a typical bar, for tests of the order.
    const TYPICAL: TailWidths = TailWidths {
        tempo: 60.0,
        meter: 110.0,
        whole: 96.0,
        short: 62.0,
        icon: FOLDER_BUTTON_WIDTH,
    };
}

/// What the end of the left group of the bar shows: the order in which the parts give way when the room is short is the file
/// button (the whole name, then `WAV…`, then the icon), the level meter, the word of the recording button (then only `●`) and
/// last the speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TailPlan {
    /// The big speed readout is drawn.
    pub tempo: bool,
    /// The level meter is drawn.
    pub meter: bool,
    /// The form of the file button.
    pub file: FileForm,
    /// The recording button has only `●` (and the time while it records).
    pub rec_dot: bool,
}

/// The forms of the button that opens a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileForm {
    /// `Open WAV…` (the language's text).
    Whole,
    /// `WAV…`.
    Short,
    /// The folder icon; the name is the tooltip.
    Icon,
    /// No button (a window under 760 points where even the icon does not fit; the Audio tab has the path field).
    Hidden,
}

/// The smallest plan of the end of the left group (no speed, only the dot, the icon).
const SMALLEST: TailPlan = TailPlan {
    tempo: false,
    meter: false,
    file: FileForm::Icon,
    rec_dot: true,
};

/// The plans of the end of the left group in the order of `tools/ui/bar.json` (`BAR_STEPS`, each step on top of the earlier ones): the
/// first that fits is taken. Without a speed (RTTY) the speed step is left out.
fn tail_candidates(has_tempo: bool) -> Vec<TailPlan> {
    let mut plan = TailPlan {
        tempo: has_tempo,
        meter: true,
        file: FileForm::Whole,
        rec_dot: false,
    };
    let mut v = vec![plan];
    for step in BAR_STEPS {
        let before = plan;
        match step {
            BarStep::FileFull => plan.file = FileForm::Whole,
            BarStep::FileShort => plan.file = FileForm::Short,
            BarStep::FileIcon => plan.file = FileForm::Icon,
            BarStep::NoMeter => plan.meter = false,
            BarStep::RecDot => plan.rec_dot = true,
            BarStep::NoTempo => plan.tempo = false,
        }
        // a step that changes nothing (the speed step in RTTY, which has no speed) is no state of its own
        if plan != before {
            v.push(plan);
        }
    }
    v
}

/// Chooses the parts of the end of the left group for `room` points (what is left for them with the full recording button;
/// `rec_gain` is what its short form gives back) and whether there is a speed at all (`has_tempo`: not in RTTY). The first
/// plan that fits in the order of the decision; the smallest one when none does. No width of the window changes the
/// order. A pure function of its inputs.
#[cfg(test)]
pub fn tail_plan(
    room: f32,
    rec_gain: f32,
    spacing: f32,
    has_tempo: bool,
    widths: &TailWidths,
) -> TailPlan {
    let candidates = tail_candidates(has_tempo);
    for p in &candidates {
        let have = room + if p.rec_dot { rec_gain } else { 0.0 };
        if tail_need(p, spacing, widths) <= have {
            return *p;
        }
    }
    candidates.last().copied().unwrap_or(TailPlan {
        tempo: false,
        meter: false,
        file: FileForm::Icon,
        rec_dot: true,
    })
}

/// The room the end of the left group takes in the plan `p`: every part with the spacing before it, the separator before the
/// file button for two.
fn tail_need(p: &TailPlan, spacing: f32, w: &TailWidths) -> f32 {
    let mut need = 0.0;
    if p.tempo {
        need += w.tempo + spacing;
    }
    if p.meter {
        need += w.meter + spacing;
    }
    need += match p.file {
        FileForm::Whole => w.whole + 2.0 * spacing + SEPARATOR_WIDTH,
        FileForm::Short => w.short + 2.0 * spacing + SEPARATOR_WIDTH,
        FileForm::Icon => w.icon + 2.0 * spacing + SEPARATOR_WIDTH,
        FileForm::Hidden => 0.0,
    };
    need
}

/// What the bar measured on its last frame: the widths the plan is made from. All of them are what the parts need at their
/// widest, not what they show now, so that the plan does not change with the values (L8-b4, L8-F2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BarMeasure {
    /// Something was measured (the first frame has nothing).
    pub known: bool,
    /// The left group up to and with the frequency field, without the recording button.
    pub core: f32,
    /// The recording button with its word (and the time), and with only `●`.
    pub rec_full: f32,
    /// The recording button with only `●` (and the time while it records).
    pub rec_dot: f32,
    /// The parts of the end of the left group.
    pub tail: TailWidths,
    /// The right group without the "On top" switch: the callsign, the bar button, Settings.
    pub right: f32,
    /// The "On top" switch.
    pub on_top: f32,
    /// The spacing between items.
    pub spacing: f32,
    /// The bar has a speed (not in RTTY).
    pub has_tempo: bool,
}

/// The plan of the whole bar for a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarPlan {
    /// The right group is on a row of its own.
    pub two_rows: bool,
    /// The end of the left group.
    pub tail: TailPlan,
    /// The "On top" switch is drawn.
    pub on_top: bool,
}

/// Plans the bar for a window of `window` points from what it measured. In one row the plan is the first of the
/// order whose left group fits beside the right group; "On top" is drawn only when the speed, the level and `WAV…` still fit
/// beside it. When nothing fits in one row, the right group goes on a second row and the first row is planned alone
/// (nothing is planned as if the right group still stood beside it, L8-b10). A pure function: the same measure and window
/// always give the same plan, so the bar does not flip between one row and two.
pub fn bar_plan(window: f32, m: &BarMeasure) -> BarPlan {
    bar_plan_with(window, m, &Geometry::PROGRAM)
}

/// The sizes of the bar that are not measured part by part: the margins of the panel, the gap kept between the two groups, the
/// slack of the sum and whether the "On top" switch exists. The program's are [`Geometry::PROGRAM`]; the conformance test
/// feeds the page's (which has no "On top" switch).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Horizontal margin of the panel, both sides together.
    pub panel_margins: f32,
    /// Free space kept between the two groups in one row.
    pub group_gap: f32,
    /// Slack kept when the widths are added up.
    pub slack: f32,
    /// The "On top" switch exists (it may be drawn from `bardata::ON_TOP_MIN`).
    pub on_top: bool,
}

impl Geometry {
    /// The program's bar.
    pub const PROGRAM: Geometry = Geometry {
        panel_margins: PANEL_MARGINS,
        group_gap: GROUP_GAP,
        slack: FIT_SLACK,
        on_top: true,
    };
}

/// [`bar_plan`] for another [`Geometry`].
pub fn bar_plan_with(window: f32, m: &BarMeasure, g: &Geometry) -> BarPlan {
    let inner = window - g.panel_margins - g.slack;
    let may_on_top = g.on_top && window >= bardata::ON_TOP_MIN;
    if !m.known {
        let tail = tail_candidates(true)[0];
        return BarPlan {
            two_rows: false,
            tail,
            on_top: may_on_top,
        };
    }
    let sp = m.spacing;
    let left = |p: &TailPlan| {
        m.core + if p.rec_dot { m.rec_dot } else { m.rec_full } + tail_need(p, sp, &m.tail)
    };
    let right = |on_top: bool| m.right + if on_top { m.on_top + sp } else { 0.0 };
    let candidates = tail_candidates(m.has_tempo);
    // "On top" only when the speed, the level meter and at least `WAV…` fit beside it
    let wide = TailPlan {
        tempo: m.has_tempo,
        meter: true,
        file: FileForm::Short,
        rec_dot: false,
    };
    let on_top = may_on_top && left(&wide) + g.group_gap + right(true) <= inner;
    if let Some(tail) = candidates
        .iter()
        .find(|p| left(p) + g.group_gap + right(on_top) <= inner)
    {
        return BarPlan {
            two_rows: false,
            tail: *tail,
            on_top,
        };
    }
    // two rows: the first row holds the left group alone
    let tail = candidates
        .iter()
        .find(|p| left(p) <= inner)
        .copied()
        .unwrap_or(SMALLEST);
    let tail =
        if tail.file == FileForm::Icon && window < bardata::PHONE_BELOW && left(&tail) > inner {
            TailPlan {
                file: FileForm::Hidden,
                ..tail
            }
        } else {
            tail
        };
    BarPlan {
        two_rows: true,
        tail,
        on_top: may_on_top,
    }
}

/// Memory key of the measure of the bar.
fn measure_id() -> egui::Id {
    egui::Id::unique("top-bar-measure")
}

/// The measure of the last frame (nothing before the first).
pub fn bar_measure(ctx: &egui::Context) -> BarMeasure {
    ctx.data(|d| d.get_temp::<BarMeasure>(measure_id()))
        .unwrap_or_default()
}

/// The plan of the bar in the window now.
pub fn current_plan(ctx: &egui::Context) -> BarPlan {
    bar_plan(ctx.content_rect().width(), &bar_measure(ctx))
}

/// True when the two groups do not fit side by side in a window of this width, so the bar wraps
/// into two rows: the left group on the first and the right group, right aligned, on the second.
/// Nothing is hidden by this; every control stays reachable (T24.10).
pub fn bar_two_rows(ctx: &egui::Context) -> bool {
    current_plan(ctx).two_rows
}

/// Height of the top bar panel now.
pub fn bar_height(ctx: &egui::Context) -> f32 {
    if bar_two_rows(ctx) {
        BAR_HEIGHT_TWO_ROWS
    } else {
        BAR_HEIGHT
    }
}

/// Changes the measure; asks for another frame when a width changed, because the plan follows it.
fn update_measure(ctx: &egui::Context, f: impl FnOnce(&mut BarMeasure)) {
    let old = bar_measure(ctx);
    let mut new = old;
    f(&mut new);
    let close = |a: f32, b: f32| (a - b).abs() <= 0.5;
    let same = new.known == old.known
        && new.has_tempo == old.has_tempo
        && close(new.core, old.core)
        && close(new.rec_full, old.rec_full)
        && close(new.rec_dot, old.rec_dot)
        && close(new.right, old.right)
        && close(new.on_top, old.on_top)
        && close(new.spacing, old.spacing)
        && close(new.tail.tempo, old.tail.tempo)
        && close(new.tail.meter, old.tail.meter)
        && close(new.tail.whole, old.tail.whole)
        && close(new.tail.short, old.tail.short)
        && close(new.tail.icon, old.tail.icon);
    if !same {
        ctx.data_mut(|d| d.insert_temp(measure_id(), new));
        ctx.request_repaint();
    }
}

/// Memory key of the rectangles reported by the bars (tests only).
#[cfg(test)]
pub(crate) fn rects_id() -> egui::Id {
    egui::Id::unique("top-bar-rects")
}

/// Reports the rectangle of a bar element to the layout test (a no-op in the program).
pub(crate) fn report(ui: &egui::Ui, name: &'static str, rect: egui::Rect) {
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<(&'static str, egui::Rect)>>(rects_id())
            .push((name, rect));
    });
    #[cfg(not(test))]
    let _ = (ui, name, rect);
}

/// The name of the band mode without what stands in brackets behind it: `Band` of `Band (all signals)`.
fn band_word() -> &'static str {
    let name = txt().sdr_mode_band;
    name.split(['(', '\u{ff08}']).next().unwrap_or(name).trim()
}

/// The word of the band mode in the place, and of the size, of the field of the tone, so the bar keeps its plan.
fn band_word_box(ui: &mut egui::Ui, ink: egui::Color32) -> egui::Response {
    // a long word (Cyrillic) gets the size at which it fits
    let font = egui::TextStyle::Button.resolve(ui.style());
    let wide = ui
        .painter()
        .layout_no_wrap(band_word().into(), font.clone(), ink)
        .size()
        .x;
    let pt = font.size * (FREQ_FIELD_WIDTH / wide.max(1.0)).min(1.0);
    let word = egui::RichText::new(band_word()).size(pt).color(ink);
    let size = egui::vec2(FREQ_FIELD_WIDTH, ui.spacing().interact_size.y);
    let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
    let label = egui::Label::new(word).wrap_mode(egui::TextWrapMode::Extend);
    ui.allocate_ui_with_layout(size, layout, |ui| ui.add(label))
        .inner
}

impl CwApp {
    /// The speed of the current channel for the big readout (`--` without a signal, and when no sound comes at all, T67.38a).
    pub(crate) fn current_wpm_text(&self) -> String {
        if self.level_word_now() == Some(crate::statusbar::LevelWord::Silent) {
            return txt().no_wpm.to_string();
        }
        match self
            .state
            .channels
            .iter()
            .rev()
            .find(|c| !c.closed)
            .and_then(|c| c.wpm)
        {
            Some(w) => format!("{w:.0}"),
            None => txt().no_wpm.to_string(),
        }
    }

    /// Start or stop capture, as the button and `Ctrl+Shift+Enter` do.
    pub(crate) fn toggle_run(&mut self) {
        self.ui_error = None;
        if !self.settings_held {
            self.settings_note = None;
        }
        self.state.last_error = None;
        self.state.decoder_failed = None;
        let given_up = self.give_up_starts();
        if self.receiving() {
            self.stop();
        } else if given_up {
            // nothing of that start has come to the window: all stays as it was before it
        } else if self.file_resume.as_ref().is_some_and(|r| !r.ended()) {
            // a file that was stopped half way goes on from there; Start is not the sound card then (T62.2)
            self.start_file_as(crate::app::FileOpen::Resume);
        } else {
            self.start();
        }
    }

    /// Draws the top bar. The mode change and a committed frequency are sent to the engine by
    /// the caller through `pending_mode_send`. When the left group (what is operated) and the
    /// right group (callsign, switches, "Ustawienia") do not fit in one row, the right group
    /// moves to a second row (T24.10): nothing overlaps and nothing is hidden by that. The
    /// width thresholds below only drop the optional readouts.
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui) {
        Theme::calm_controls(ui);
        let ctx = ui.ctx().clone();
        let plan = current_plan(&ctx);
        if plan.two_rows {
            let w = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(w, ROW_HEIGHT),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| self.bar_main(ui, &plan),
            );
            ui.allocate_ui_with_layout(
                egui::vec2(w, ROW_HEIGHT),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| self.bar_end(ui, &plan),
            );
        } else {
            ui.horizontal_centered(|ui| {
                self.bar_main(ui, &plan);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.bar_end(ui, &plan)
                });
            });
        }
    }

    /// The Assisted tag by the many-signals button: Contest area, many signals, CW; not where the rules forbid decoders.
    pub(crate) fn assisted_tag_shown(&self) -> bool {
        self.extra.workspace_kind() == crate::workspace::Workspace::Contest
            && self.every_signal()
            && !self.contest_uses_rtty()
            && !self.decoder_forbidden()
    }

    /// The left group of the bar: Start/Stop, recording, areas, mode, frequency, and (when the
    /// window is wide enough) the speed, the level and the reminder of the profile.
    fn bar_main(&mut self, ui: &mut egui::Ui, plan: &BarPlan) {
        let running = self.receiving() || self.starting();
        // optional parts are left out in the order of the decision (L7-8, L8): the reminder of the profile first,
        // then the file button (whole, `WAV…`, icon), the level meter, the word of the recording button and last the speed;
        // `plan` has decided it from the widths of the last frame, the same at every width
        let room = ui.ctx().content_rect().width();
        let tail_plan = plan.tail;
        {
            let label = if running {
                txt().stop.to_string()
            } else {
                txt().start.to_string()
            };
            // Start is the one full action of the bar (T51.4): the callsign colour with the colour of the window on it; Stop is
            // a button like the others
            let go = if running {
                egui::Button::new(label)
            } else {
                egui::Button::new(egui::RichText::new(label).color(self.theme.bg_window))
                    .fill(self.theme.call)
            };
            let mut r = ui.add(go);
            // a file stopped half way waits for Start: the tip says where it goes on from (T57.1, D4)
            if let Some(w) = self.file_resume.as_ref().filter(|w| !w.ended() && !running) {
                let at = crate::filebar::clock(w.frame as f64 / f64::from(w.rate.max(1)));
                r = r.on_hover_text(fill(txt().start_file_tip, &[&at]));
            }
            if std::mem::take(&mut self.focus_start) {
                r.request_focus();
            }
            report(ui, "run", r.rect);
            if r.clicked() {
                self.toggle_run();
            }
            let recording = self.rec_path.is_some();
            // the word of the button goes before the speed does (L7-8): `●` and the time while it records
            let rec_was_dot = tail_plan.rec_dot;
            let rec_words = if recording || self.state.recording_s.is_some() {
                txt().recording
            } else {
                txt().record
            };
            let rec_full = match self.state.recording_s {
                Some(t) => format!("● {} {}", txt().recording, mmss(t)),
                None if recording => format!("● {}", txt().recording),
                None => format!("● {}", txt().record),
            };
            let rec_short = match self.state.recording_s {
                Some(t) => format!("● {}", mmss(t)),
                None => "●".to_string(),
            };
            let text_w = |ui: &egui::Ui, t: &str| {
                ui.painter()
                    .layout_no_wrap(
                        t.to_string(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
            };
            let text_w_sized = |ui: &egui::Ui, t: &str, size: f32| {
                ui.painter()
                    .layout_no_wrap(
                        t.to_string(),
                        egui::FontId::proportional(size),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
            };
            // the widths the plan is made from: the widest the button can be (the time `88:88`), not what it shows now
            let pad = 2.0 * ui.spacing().button_padding.x;
            let (sample_full, sample_short) = match self.state.recording_s {
                Some(_) => (
                    format!("● {} 88:88", txt().recording),
                    "● 88:88".to_string(),
                ),
                None if recording => (format!("● {}", txt().recording), "●".to_string()),
                None => (format!("● {}", txt().record), "●".to_string()),
            };
            let rec_full_w = text_w(ui, &sample_full) + pad;
            let rec_dot_w = text_w(ui, &sample_short) + pad;
            let rec_label = if rec_was_dot { rec_short } else { rec_full };
            let rec_button = if recording {
                egui::Button::new(egui::RichText::new(rec_label).color(egui::Color32::WHITE))
                    .fill(self.theme.rec)
            } else {
                egui::Button::new(rec_label)
            };
            // the engine of one signal records what it hears; the band mode has no such engine
            let records = self.worker.is_some();
            let r = ui
                .add_enabled(records, rec_button)
                .on_hover_text(txt().record_tip)
                .on_disabled_hover_text(if self.band.is_some() {
                    txt().context_rolling_band
                } else {
                    txt().record_tip
                });
            // the screen reader has the word, whatever the button shows (L8-C3 in the page, the same here)
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, records, rec_words));
            report(ui, "record", r.rect);
            let rec_w_now = r.rect.width();
            if r.clicked() {
                self.toggle_recording();
            }
            bar_gap(ui);
            // the work areas (T15.13)
            let active = self.extra.workspace_kind();
            let mut chosen = None;
            let mut areas = crate::group::Group::new(
                crate::workspace::Workspace::ALL
                    .iter()
                    .position(|w| *w == active),
            );
            // the four buttons stand close together (a segmented switch): a wider gap would push the speed out of the bar at 1000 points
            let gap = ui.spacing().item_spacing.x;
            ui.spacing_mut().item_spacing.x = AREA_GAP;
            for w in crate::workspace::Workspace::ALL {
                let r = areas
                    .button(ui, true, self.workspace_label(w))
                    .on_hover_text(txt().ws_tip);
                report(ui, "area", r.rect);
                if r.clicked() {
                    chosen = Some(w);
                }
            }
            ui.spacing_mut().item_spacing.x = gap;
            let by_arrow = areas.arrow_choice(ui, &[true; crate::workspace::Workspace::ALL.len()]);
            if let Some(w) = chosen.or(by_arrow.map(|i| crate::workspace::Workspace::ALL[i])) {
                self.switch_workspace(w);
            }
            // the last button of the group was drawn with no spacing after it, so the gap is made of `gap` alone (16 with the spacing
            // before the next item)
            ui.add_space(gap);
            // one signal or every signal (T24.3)
            let mut chosen_mode = None;
            // the three buttons One, All and RTTY are one group (the Assisted tag stands between them)
            // an IQ file works in the "All" mode only (T43.3c), and so does the band mode of the SDR (T67.19): the other two buttons are there,
            // inactive, with the reason
            let band = self.band.is_some() || self.band_opens();
            let fixed = self.mode_is_fixed();
            // (the last table of the stopped band mode is one of every signal; a choice here takes it away)
            let table = self.band_shown();
            // (where Start would open the band again, the lit button is what that Start reads, and a choice changes only that)
            let next = self.band_is_next();
            let mode_now = if next {
                1 + usize::from(self.extra.sdr.band_rtty)
            } else if table && self.band_ui.rtty {
                2
            } else if fixed || table {
                1
            } else if self.extra.rtty_enabled {
                2
            } else if self.mode == ModeChoice::Single {
                0
            } else {
                1
            };
            let why = if band || next {
                // the reason, the place where the mode is chosen, and what the two modes are
                format!(
                    "{} ({}, {}). {}",
                    txt().context_rolling_band,
                    txt().settings_title,
                    txt().tab_sdr,
                    txt().sdr_mode_tip
                )
            } else {
                fill(txt().wide_mode_iq, &[txt().mode_multi])
            };
            let mut modes = crate::group::Group::new(Some(mode_now));
            for (m, name) in [
                (ModeChoice::Single, txt().mode_single),
                (ModeChoice::Multi, txt().mode_multi),
            ] {
                let off = next && m == ModeChoice::Single;
                let enabled = !off && (!fixed || (m == ModeChoice::Multi && mode_now == 1));
                // (the keys of the usual tooltip wait too)
                let tip = if fixed || off {
                    why.as_str()
                } else {
                    txt().mode_tip
                };
                let mut r = modes.button(ui, enabled, name).on_hover_text(tip);
                if !enabled {
                    r = r.on_disabled_hover_text(why.clone());
                }
                report(ui, "mode", r.rect);
                if r.clicked() {
                    chosen_mode = Some(m);
                }
                // in a contest the many-signals mode is the Assisted category: a small tag says so
                // wherever the bar is (the sentence about the rules is in the Decoder tab)
                if m == ModeChoice::Multi
                    && self.assisted_tag_shown()
                    && room >= bardata::ASSISTED_TAG_MIN
                {
                    let r = ui
                        .label(
                            egui::RichText::new(txt().assisted_tag)
                                .small()
                                .color(self.theme.warn),
                        )
                        .on_hover_text(txt().mode_multi_help);
                    report(ui, "assisted", r.rect);
                }
            }
            let mut r = modes.button(ui, !fixed, txt().mode_rtty);
            if fixed {
                r = r.on_disabled_hover_text(why);
            }
            report(ui, "mode_rtty", r.rect);
            // the tutorial's step 7 marks this button (S-8)
            self.rtty_button_rect = r.rect;
            let mut go_rtty = r.clicked() && mode_now != 2;
            // an arrow key on the chosen button moves the choice along One, All, RTTY
            let allowed = if fixed {
                [false, mode_now == 1, false]
            } else {
                [!next, true, true]
            };
            match modes.arrow_choice(ui, &allowed) {
                Some(0) => chosen_mode = Some(ModeChoice::Single),
                Some(1) => chosen_mode = Some(ModeChoice::Multi),
                Some(_) => go_rtty = mode_now != 2,
                None => {}
            }
            if next {
                // (also a click on the lit button is a choice)
                if go_rtty || r.clicked() {
                    self.choose_band_emission(true);
                } else if chosen_mode == Some(ModeChoice::Multi) {
                    self.choose_band_emission(false);
                }
                chosen_mode = None;
            } else if go_rtty {
                self.leave_stopped_band();
                self.set_rtty(true);
            }
            // (a click on the lit button of a fixed mode changes nothing of what comes back after it)
            // (nor does one on the lit button over the last table of the band mode: the table stays)
            let lit = table && mode_now == 1 && chosen_mode == Some(ModeChoice::Multi);
            if let Some(m) = chosen_mode.filter(|_| !fixed && !lit) {
                self.set_mode(m);
            }
            bar_gap(ui);
            // the band mode hears the whole stream: the tone, the speed and the level of one signal say nothing there
            // (its last table after Stop too): the place of the tone says "Band", as the status bar does (T67.50c)
            let band = table;
            let single = self.mode == ModeChoice::Single;
            let rtty = self.rtty_receives() && !band;
            if band {
                let r = band_word_box(ui, self.theme.text);
                report(ui, "freq", r.on_hover_text(txt().sdr_mode_band).rect);
            } else if rtty {
                // the field is the mark tone, as in MMTTY; a value that puts a tone outside 100-3900 Hz is rejected. The word
                // "Mark" stands before the box (not in it), which has the width of the frequency field drawn and typed (L8-b7)
                let mut mark = self.extra.rtty.mark_hz();
                if room >= bardata::MARK_LABEL_MIN {
                    ui.label(txt().rtty_mark);
                }
                let r = self
                    .fixed_hz_box(ui, &mut mark, true)
                    .on_hover_text(txt().rtty_mark);
                if r.changed() {
                    self.set_rtty_mark(mark);
                }
                report(ui, "freq", r.rect);
                // the engine is retuned when the drag or the typing ends, not on every frame
                self.freq_editing = r.dragged() || r.has_focus();
            } else {
                ui.add_enabled_ui(single, |ui| {
                    let mut hz = self.freq_hz;
                    let r = self.fixed_hz_box(ui, &mut hz, false);
                    // a drag or an arrow key stops at the edges of 200-3500 Hz (no note); a typed value, taken when the typing
                    // ends (the focus leaves), is refused outside the range and the status bar says so
                    if (hz - self.freq_hz).abs() > f64::EPSILON {
                        self.take_cw_tone(hz, !r.lost_focus());
                    }
                    report(ui, "freq", r.rect);
                    self.freq_editing = r.dragged() || r.has_focus();
                    // commit when the drag or the typing ends, not on every frame of a drag
                    if (r.drag_stopped() || r.lost_focus())
                        && (self.freq_hz - self.sent_freq_hz).abs() > f64::EPSILON
                    {
                        self.pending_mode_send = true;
                    }
                });
            }
            let core_w = (ui.min_rect().width() - rec_w_now).max(0.0);
            // the end of the group: the speed, the level meter and the button for a file, in the order they give way (L7-8)
            let spacing = ui.spacing().item_spacing.x;
            let tempo_box = text_w_sized(ui, "88", 22.0) + text_w(ui, txt().wpm_unit) + 2.0;
            let widths = TailWidths {
                tempo: tempo_box,
                meter: if band {
                    0.0
                } else {
                    self.level_meter_width(ui)
                },
                whole: text_w(ui, txt().open_wav) + pad,
                short: text_w(ui, "WAV…") + pad,
                icon: FOLDER_BUTTON_WIDTH,
            };
            update_measure(ui.ctx(), |m| {
                m.known = true;
                m.core = core_w;
                m.rec_full = rec_full_w;
                m.rec_dot = rec_dot_w;
                m.tail = widths;
                m.spacing = spacing;
                m.has_tempo = !rtty && !band;
            });
            if !rtty && !band && tail_plan.tempo {
                // the speed is also in the label over the waterfall; its box has the width of `88`, so the parts after it do
                // not move with the value
                let r = ui.allocate_ui_with_layout(
                    egui::vec2(tempo_box, ROW_HEIGHT),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(tempo_box);
                        ui.label(
                            egui::RichText::new(self.current_wpm_text())
                                .size(22.0)
                                .strong()
                                .color(self.theme.text),
                        );
                        ui.label(egui::RichText::new(txt().wpm_unit).color(self.theme.text_dim));
                    },
                );
                report(ui, "wpm", r.response.rect);
            }
            // (the strip of the band says when its receiver is overdriven)
            if tail_plan.meter && !band {
                let r = ui.scope(|ui| self.level_meter(ui));
                report(ui, "level", r.response.rect);
            } else if self.overload_now() && !band {
                // the bar dropped the meter to make room: an overload is not dropped with it (RU-9); the word hangs under the
                // place the meter had, as in the narrow bar
                let at = ui.next_widget_position();
                self.paint_overload_word(ui, egui::pos2(at.x, at.y + ROW_HEIGHT - 2.0));
            }
            // a file opened over a running capture stops it and plays. The button is never
            // dropped from 760 points: the whole name when it fits, else "WAV…" (the tooltip keeps the name), else a folder
            // icon with the name as its tooltip. A thin
            // line stands before it, as on the page
            let whole = tail_plan.file == FileForm::Whole;
            let short = tail_plan.file == FileForm::Short;
            let label = if whole {
                txt().open_wav
            } else if short {
                "WAV…"
            } else {
                "" // the folder icon, painted below
            };
            if tail_plan.file != FileForm::Hidden {
                bar_gap(ui);
                let mut button = egui::Button::new(label);
                if !whole && !short {
                    button = button.min_size(egui::vec2(FOLDER_BUTTON_WIDTH, 0.0));
                }
                let mut r = ui.add_enabled(!self.dialog_open(), button);
                // the whole label carries the tip (what the button opens: a WAV file or an IQ recording); the short forms keep the
                // bare name in the bubble, one line for the mouse and for the keyboard focus alike (L7-U3), and the tip stands on
                // the button of the Audio tab (the page does the same: `title` is the name, `aria-description` the tip)
                let tip = if whole {
                    txt().open_wav_tip.to_string()
                } else {
                    txt().open_wav.to_string()
                };
                r = r.on_hover_text(tip.clone());
                if !whole && r.has_focus() {
                    r.show_tooltip_text(tip);
                }
                if !whole && !short {
                    // no font has to hold a folder: the icon is drawn, and the screen reader gets the name
                    paint_folder(ui, &r);
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            !self.dialog_open(),
                            txt().open_wav,
                        )
                    });
                }
                if r.clicked() {
                    self.open_wav_dialog(ui.ctx());
                }
                report(ui, "open-wav", r.rect);
            }
            let reminder_text = fill(txt().profile_reminder, &[self.extra.profile.label()]);
            let reminder_w = ui
                .painter()
                .layout_no_wrap(
                    reminder_text.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    egui::Color32::WHITE,
                )
                .size()
                .x;
            if !self.rtty_receives()
                && self.extra.profile != ProfileChoice::General
                && room >= bardata::REMINDER_MIN
                && !plan.two_rows
                && ui.available_width()
                    - bar_measure(ui.ctx()).right
                    - GROUP_GAP * 2.0
                    - (if plan.on_top {
                        bar_measure(ui.ctx()).on_top
                    } else {
                        0.0
                    })
                    >= reminder_w + FIT_SLACK
            {
                // grey, with the reason, when the area works without context (no model or no lm)
                let works = self.extra.context && self.lm_available && self.neural_shown();
                // the plain text colour, not the warning colour: the reminder is a state at rest, and an orange text in the bar would
                // weaken the meaning of the warnings (U24); the grey one is for the area that works without context
                let colour = reminder_colour(&self.theme, works);
                let tip = if works {
                    txt().profile_tip
                } else {
                    txt().ws_no_context
                };
                let r = ui
                    .add(
                        egui::Label::new({
                            let text = egui::RichText::new(reminder_text).color(colour);
                            if reminder_italic(works) {
                                text.italics()
                            } else {
                                text
                            }
                        })
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text(tip);
                report(ui, "reminder", r.rect);
                if r.clicked() {
                    self.settings_open = true;
                    self.settings_tab = SettingsTab::Context;
                }
            }
        }
    }

    /// A field for a frequency of the bar, one width (the same drawn and typed, so the focus shifts nothing, L7-U6 and L8-b7).
    /// The CW field is dragged (stopping at 200-3500 Hz) or typed (a value outside that range is refused with a note); the RTTY mark is typed and stepped with the arrow keys.
    /// Esc puts the typing away and keeps the value (L8-b2); a value is taken when the typing ends (Enter or the focus
    /// leaving), never on a keystroke, so the receiver is not retuned while "650" is typed as "6" and "65".
    pub(crate) fn fixed_hz_box(
        &mut self,
        ui: &mut egui::Ui,
        value: &mut f64,
        rtty: bool,
    ) -> egui::Response {
        ui.allocate_ui_with_layout(
            egui::vec2(FREQ_FIELD_WIDTH, ui.spacing().interact_size.y),
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                if rtty {
                    add_typed_hz(ui, value, "", None)
                } else {
                    // the arrows step by 10 Hz while the field has the focus, as on the page (own handling before the field,
                    // which would step by the drag speed); the typed text stays
                    let step = arrow_step_hz(ui, 10.0);
                    let before = *value;
                    if step != 0.0 {
                        *value = (value.round() + step).clamp(
                            cw_engine::waterfall::TUNE_MIN_HZ,
                            cw_engine::waterfall::TUNE_MAX_HZ,
                        );
                    }
                    // the steps are fine tuning, not the choice of another signal (T39.36)
                    let stepped_hz = *value - before;
                    self.stepped_hz += stepped_hz;
                    let mut r = cancel_on_escape(ui, value, |ui, v| {
                        ui.add(
                            egui::DragValue::new(v)
                                .suffix(" Hz")
                                .update_while_editing(false),
                        )
                    });
                    if stepped_hz.abs() > 1e-9 {
                        r.mark_changed();
                    }
                    r
                }
            },
        )
        .inner
    }

    /// The width of the level meter with its text at its widest (`overload` or `-99 dBFS`), points: the text has a box of
    /// that width, so the plan of the bar does not change with the level (L8-b4).
    pub(crate) fn level_meter_width(&self, ui: &egui::Ui) -> f32 {
        if !level_text_shown(ui.ctx().content_rect().width()) {
            // narrower than the threshold of `tools/ui/bar.json`: the meter only, as on the page
            return LEVEL_BAR_WIDTH;
        }
        LEVEL_BAR_WIDTH + ui.spacing().item_spacing.x + self.level_text_slot(ui)
    }

    /// The width of the box of the text beside the level meter.
    pub(crate) fn level_text_slot(&self, ui: &egui::Ui) -> f32 {
        let size = egui::TextStyle::Small.resolve(ui.style()).size;
        let dbfs = ui
            .painter()
            .layout_no_wrap(
                "-99 dBFS".to_string(),
                egui::TextStyle::Monospace.resolve(ui.style()),
                egui::Color32::WHITE,
            )
            .size()
            .x;
        let over = ui
            .painter()
            .layout_no_wrap(
                txt().overload.to_string(),
                egui::FontId::proportional(size),
                egui::Color32::WHITE,
            )
            .size()
            .x
            * 1.08;
        dbfs.max(over) + 2.0
    }

    /// The right group of the bar: the callsign, the always-on-top switch, the bar mode, "Ustawienia". These are never
    /// hidden. The group sits at the right edge, but its items are made left to right (in a box of the width measured on the
    /// previous frame), so that the Tab key goes through them in the order the eye does (L6-P6). Returns the width of the
    /// items, which is what the layout measures.
    fn bar_end(&mut self, ui: &mut egui::Ui, plan: &BarPlan) {
        let m = bar_measure(ui.ctx());
        let known = m.right
            + if plan.on_top {
                m.on_top + m.spacing
            } else {
                0.0
            };
        let spacing = ui.spacing().item_spacing.x;
        let pad = 2.0 * ui.spacing().button_padding.x;
        let on_top_w = ui
            .painter()
            .layout_no_wrap(
                txt().on_top_label.to_string(),
                egui::TextStyle::Button.resolve(ui.style()),
                egui::Color32::WHITE,
            )
            .size()
            .x
            + pad;
        let (width, on_top_taken) = ui
            .allocate_ui_with_layout(
                egui::vec2(known.max(1.0), ui.available_height()),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    self.my_call_widget(ui, false);
                    bar_gap(ui);
                    let mut on_top_taken = 0.0;
                    if plan.on_top {
                        let (pressed, _) = self.on_top_state();
                        let r = ui
                            .add(egui::Button::selectable(pressed, txt().on_top_label))
                            .on_hover_text(txt().on_top_tip);
                        report(ui, "on-top", r.rect);
                        on_top_taken = r.rect.width() + spacing;
                        if r.clicked() {
                            let ctx = ui.ctx().clone();
                            self.toggle_always_on_top(&ctx);
                        }
                    }
                    let wide = ui.ctx().content_rect().width() >= crate::bardata::CQ_BUTTON_MIN;
                    if self.cq_area() && wide {
                        self.cq_button(ui);
                    }
                    let r = ui
                        .button(txt().compact_btn)
                        .on_hover_text(txt().compact_tip);
                    report(ui, "bar", r.rect);
                    if r.clicked() {
                        let ctx = ui.ctx().clone();
                        self.set_window_mode(&ctx, crate::compact::WindowMode::Compact);
                    }
                    let tip = format!(
                        "{}\n\n{}",
                        txt().settings_tip,
                        crate::shortcuts::list_text(self.extra.tune_step_hz)
                    );
                    let r = ui.button(txt().settings_title).on_hover_text(tip);
                    report(ui, "settings", r.rect);
                    if r.clicked() {
                        self.settings_open = !self.settings_open;
                    }
                    (ui.min_rect().width(), on_top_taken)
                },
            )
            .inner;
        update_measure(ui.ctx(), |m| {
            m.right = (width - on_top_taken).max(0.0);
            m.on_top = on_top_w;
            m.spacing = spacing;
        });
    }
}

/// Draws an open folder on the button `r` in the colour of its text (the icon of "Open WAV…" when the bar is narrow). It is
/// drawn with lines, not written as a character, so that it needs no font and cannot show up as a square.
pub(crate) fn paint_folder(ui: &egui::Ui, r: &egui::Response) {
    let colour = ui.style().interact(r).fg_stroke.color;
    let stroke = egui::Stroke::new(1.4, colour);
    let c = r.rect.center();
    // the size of the page's icon (16 x 13 with the tab), in a button of the same width
    let (w, h) = (16.0_f32, 10.5_f32);
    let body = egui::Rect::from_center_size(c + egui::vec2(0.0, 1.0), egui::vec2(w, h));
    let tab = [
        body.left_top(),
        body.left_top() + egui::vec2(0.0, -2.5),
        body.left_top() + egui::vec2(2.0, -2.5),
        body.left_top() + egui::vec2(4.0, 0.0),
    ];
    let p = ui.painter();
    p.rect_stroke(body, 1.5, stroke, egui::StrokeKind::Middle);
    p.add(egui::Shape::line(tab.to_vec(), stroke));
    // the front flap of an open folder
    p.line_segment(
        [
            body.left_top() + egui::vec2(0.0, 3.5),
            body.right_top() + egui::vec2(0.0, 3.5),
        ],
        stroke,
    );
}

/// The colour of the reminder of the context profile in the bar: the plain text colour while the area works with the context, grey
/// while it works without. Never the warning colour: a state at rest in orange would weaken the warnings (U24).
pub fn reminder_colour(theme: &Theme, works: bool) -> egui::Color32 {
    if works {
        theme.text
    } else {
        theme.text_dim
    }
}

/// Whether the reminder is set in italics: the area that works without context, the second cue beside the grey, because in the
/// contrast and night palettes the plain and the grey text colours are nearly the same (1.1:1 and 1.4:1). The page marks its dimmed
/// notes the same way (`.txt .u`).
pub fn reminder_italic(works: bool) -> bool {
    !works
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// U24: the two states of the reminder differ by more than colour in every palette (the colours may be 1.1:1 apart).
    #[test]
    fn the_two_states_of_the_profile_reminder_differ_by_more_than_colour() {
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            let ratio =
                crate::theme::contrast_ratio(reminder_colour(&t, true), reminder_colour(&t, false));
            eprintln!("reminder colours of the two states: {ratio:.2}:1");
            assert_ne!(reminder_italic(true), reminder_italic(false));
        }
    }

    /// U24: the reminder is not drawn in the warning colour in any palette and stays readable (4.5:1, the text colour 7:1).
    #[test]
    fn the_profile_reminder_is_not_a_warning_and_stays_readable_in_every_palette() {
        for t in [
            Theme::dark(),
            Theme::light(),
            Theme::contrast(),
            Theme::night(),
        ] {
            for works in [true, false] {
                let c = reminder_colour(&t, works);
                assert_ne!(c, t.warn, "{works}");
                eprintln!(
                    "reminder works={works}: {:.2}:1",
                    crate::theme::contrast_ratio(c, t.bg_panel)
                );
                assert!(
                    crate::theme::contrast_ratio(c, t.bg_panel) >= 4.5,
                    "{works}: {c:?} on {:?}",
                    t.bg_panel
                );
            }
            assert!(crate::theme::contrast_ratio(reminder_colour(&t, true), t.bg_panel) >= 7.0);
        }
    }

    /// The number beside the level meter is drawn from the width of `tools/ui/bar.json`, as on the page.
    #[test]
    fn the_level_number_is_drawn_from_1280_points() {
        assert!(!level_text_shown(1279.9));
        assert!(level_text_shown(1280.0));
        assert!((crate::bardata::LEVEL_TEXT_MIN - 1280.0).abs() < 1e-6);
    }

    /// The page's conformance vectors (`testdata/ui/bar-vectors.json`, recorded by `tools/web/bar-vectors.mjs`): the program's
    /// `bar_plan`, given the widths the page measured, chooses what the page's own fit chose. The page's geometry has no "On top"
    /// switch and no slack (but the rounding of the file). The expected plans are the page's: the RTTY bar in two rows at 800 to 900 points is accepted (
    /// decision 2026-11-30), the vectors record it and so does this test. Both files are checked: the page measured in the
    /// fonts of Linux (`bar-vectors.json`) and of Windows (`bar-vectors-windows.json`, other widths, the same rule).
    #[test]
    fn bar_plan_matches_the_pages_vectors() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/ui/");
        for name in ["bar-vectors.json", "bar-vectors-windows.json"] {
            check_bar_vectors(&format!("{dir}{name}"));
        }
    }

    fn check_bar_vectors(path: &str) {
        let text = std::fs::read_to_string(path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let rows = v["rows"].as_object().unwrap();
        assert!(rows.len() >= 16 * 7 * 17 / 2, "{} rows", rows.len());
        let mut bad = Vec::new();
        for (key, r) in rows {
            let f = |name: &str| r[name].as_f64().unwrap() as f32;
            let window: f32 = key.rsplit('|').next().unwrap().parse().unwrap();
            let m = BarMeasure {
                known: true,
                core: f("core"),
                rec_full: f("rec_full"),
                rec_dot: f("rec_dot"),
                tail: TailWidths {
                    tempo: f("tempo"),
                    meter: f("meter"),
                    whole: f("whole"),
                    short: f("short"),
                    icon: f("icon"),
                },
                right: f("right"),
                on_top: 0.0,
                spacing: f("spacing"),
                has_tempo: r["has_tempo"].as_bool().unwrap(),
            };
            let plan_with_slack = |slack: f32| {
                let g = Geometry {
                    panel_margins: f("margins"),
                    group_gap: f("group_gap"),
                    slack,
                    on_top: false,
                };
                let p = bar_plan_with(window, &m, &g);
                (
                    if p.two_rows { 2 } else { 1 },
                    p.tail.file,
                    p.tail.meter,
                    p.tail.tempo,
                    p.tail.rec_dot,
                )
            };
            let page = &r["plan"];
            let file = match page["file"].as_str().unwrap() {
                "full" => FileForm::Whole,
                "short" => FileForm::Short,
                _ => FileForm::Icon,
            };
            let theirs = (
                page["rows"].as_u64().unwrap(),
                file,
                page["meter"].as_bool().unwrap(),
                page["tempo"].as_bool().unwrap(),
                page["rec_dot"].as_bool().unwrap(),
            );
            // the number beside the level meter exists from the same width in both editions (`bar.json`, `level_text_min_px`)
            // (a bar without its meter has no number either)
            if page["meter"].as_bool().unwrap() {
                let shown = page["level_text"].as_bool().unwrap();
                if shown != level_text_shown(window) {
                    bad.push(format!(
                        "{key}: level text: page {shown}, program {}",
                        level_text_shown(window)
                    ));
                }
            }
            // the widths are rounded to 0.01 in the file and added up from about ten parts: a sum within 0.05 of the width is the
            // rounding, so either side of that edge is the page's plan
            let (lo, hi) = (plan_with_slack(-0.05), plan_with_slack(0.05));
            if theirs != lo && theirs != hi {
                bad.push(format!("{key}: program {lo:?} / {hi:?}, page {theirs:?}"));
            }
        }
        bad.sort();
        assert!(
            bad.is_empty(),
            "{path}: {} of {} differ:\n{}",
            bad.len(),
            rows.len(),
            bad.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
        );
    }

    #[test]
    fn the_candidates_follow_the_order_of_the_data_file() {
        let f = |p: &TailPlan| (p.tempo, p.meter, p.file, p.rec_dot);
        let with: Vec<_> = tail_candidates(true).iter().map(f).collect();
        assert_eq!(
            with,
            vec![
                (true, true, FileForm::Whole, false),
                (true, true, FileForm::Short, false),
                (true, true, FileForm::Icon, false),
                (true, false, FileForm::Icon, false),
                (true, false, FileForm::Icon, true),
                (false, false, FileForm::Icon, true),
            ]
        );
        let without = tail_candidates(false);
        assert_eq!(without.len(), 5, "no speed step in RTTY");
        assert!(without.iter().all(|p| !p.tempo));
    }

    fn app(name: &str, settings: Settings) -> CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-topbar-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        CwApp::with_settings(settings, d.join("settings.json"))
    }

    /// What one layout of the bar produced.
    struct Laid {
        panel: egui::Rect,
        rects: Vec<(&'static str, egui::Rect)>,
        two_rows: bool,
    }

    /// Lays the bar out headlessly in a window of this width, as `update` does (the panel
    /// height follows the layout), for a few frames so that the measured widths settle.
    fn lay_out(app: &mut CwApp, ctx: &egui::Context, width: f32) -> Laid {
        let mut laid = None;
        for _ in 0..4 {
            ctx.data_mut(|d| d.remove::<Vec<(&'static str, egui::Rect)>>(rects_id()));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 300.0),
                )),
                ..Default::default()
            };
            let mut panel = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(input, |ui| {
                let h = bar_height(ui.ctx());
                panel = egui::Panel::top("top")
                    .exact_size(h)
                    .show(ui, |ui| app.top_bar(ui))
                    .response
                    .rect;
            });
            out.textures_delta.clear();
            let rects = ctx
                .data(|d| d.get_temp::<Vec<(&'static str, egui::Rect)>>(rects_id()))
                .unwrap_or_default();
            laid = Some(Laid {
                panel,
                rects,
                two_rows: bar_two_rows(ctx),
            });
        }
        laid.expect("at least one frame")
    }

    fn fresh_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        crate::theme::Theme::apply(&ctx, crate::theme::ThemeChoice::Dark);
        ctx
    }

    /// Widths from the minimum of the window up, around every threshold of the bar.
    const WIDTHS: [f32; 16] = [
        640.0, 660.0, 700.0, 760.0, 800.0, 850.0, 900.0, 940.0, 960.0, 1000.0, 1100.0, 1180.0,
        1200.0, 1400.0, 1600.0, 1920.0,
    ];

    fn assert_clean(laid: &Laid, width: f32, what: &str) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 300.0));
        for (name, r) in &laid.rects {
            assert!(
                r.width() > 0.0 && r.height() > 0.0,
                "{what} @{width}: {name} has no size"
            );
            assert!(
                screen.shrink2(egui::vec2(0.0, 0.0)).contains_rect(*r),
                "{what} @{width}: {name} {r:?} leaves the window"
            );
            assert!(
                laid.panel.expand(0.5).contains_rect(*r),
                "{what} @{width}: {name} {r:?} leaves the bar {:?}",
                laid.panel
            );
        }
        for (i, (a, ra)) in laid.rects.iter().enumerate() {
            for (b, rb) in &laid.rects[i + 1..] {
                let both = ra.intersect(*rb);
                assert!(
                    both.width() <= 0.1 || both.height() <= 0.1,
                    "{what} @{width}: {a} {ra:?} overlaps {b} {rb:?}"
                );
            }
        }
        for must in ["run", "mode", "call", "settings"] {
            assert!(
                laid.rects.iter().any(|(n, _)| *n == must),
                "{what} @{width}: {must} is missing"
            );
        }
    }

    /// The bar in one language at the widths that matter: nothing overlaps, nothing leaves the window, what must stay is there.
    /// A text that is too long is shortened in the language file; the layout does not change for a language.
    fn bar_fits_in(lang: crate::strings::Lang) {
        crate::strings::with_lang(lang, || {
            let mut a = app(
                &format!("lang-{}", lang.code()),
                Settings {
                    my_call: "SP9XYZ".into(),
                    ..Settings::default()
                },
            );
            let ctx = fresh_ctx();
            for rtty in [false, true] {
                a.set_rtty(rtty);
                for w in [640.0, 800.0, 1000.0, 1100.0, 1400.0] {
                    let laid = lay_out(&mut a, &ctx, w);
                    assert_clean(&laid, w, &format!("{} rtty {rtty}", lang.code()));
                    // the file button is never dropped: whole, "WAV…" or the folder icon
                    if w == 800.0 || w == 1000.0 {
                        assert!(
                            laid.rects.iter().any(|(n, _)| *n == "open-wav"),
                            "{} rtty {rtty} @{w}: the button for a file is missing",
                            lang.code()
                        );
                    }
                }
            }
        });
    }

    macro_rules! bar_fits_in_every_language {
        ($($name:ident: $lang:ident),* $(,)?) => {
            $(
                #[test]
                fn $name() {
                    bar_fits_in(crate::strings::Lang::$lang);
                }
            )*
        };
    }

    bar_fits_in_every_language! {
        the_bar_fits_in_polish: Pl, the_bar_fits_in_english: En, the_bar_fits_in_german: De,
        the_bar_fits_in_spanish: Es, the_bar_fits_in_french: Fr, the_bar_fits_in_italian: It,
        the_bar_fits_in_portuguese: Pt, the_bar_fits_in_russian: Ru, the_bar_fits_in_ukrainian: Uk,
        the_bar_fits_in_czech: Cs, the_bar_fits_in_dutch: Nl, the_bar_fits_in_swedish: Sv,
        the_bar_fits_in_japanese: Ja, the_bar_fits_in_chinese: Zh, the_bar_fits_in_korean: Ko,
    }

    #[test]
    fn the_bar_never_overlaps_at_any_width() {
        let mut long_call = Settings {
            my_call: "SP9XYZ/QRP".into(),
            ..Settings::default()
        };
        long_call.context = true;
        for (what, settings) in [
            ("no callsign", Settings::default()),
            ("long callsign", long_call),
        ] {
            let mut a = app(&format!("widths-{}", what.replace(' ', "-")), settings);
            a.extra.profile = ProfileChoice::Contest;
            let ctx = fresh_ctx();
            for w in WIDTHS {
                let laid = lay_out(&mut a, &ctx, w);
                assert_clean(&laid, w, what);
            }
        }
    }

    #[test]
    fn the_assisted_tag_is_in_the_bar_in_a_contest_with_many_signals_at_any_width() {
        let mut a = app("assisted-tag", Settings::default());
        a.switch_workspace(crate::workspace::Workspace::Contest);
        a.set_mode(ModeChoice::Multi);
        assert!(a.assisted_tag_shown());
        let ctx = fresh_ctx();
        for w in WIDTHS {
            let laid = lay_out(&mut a, &ctx, w);
            if w >= 1000.0 {
                assert!(
                    laid.rects.iter().any(|(n, _)| *n == "assisted"),
                    "@{w}: the tag is missing"
                );
            }
            assert_clean(&laid, w, "assisted");
        }
        a.set_mode(ModeChoice::Single);
        assert!(!a.assisted_tag_shown(), "one signal is not Assisted");
        a.set_mode(ModeChoice::Multi);
        a.switch_workspace(crate::workspace::Workspace::Dx);
        assert!(!a.assisted_tag_shown(), "only in the Contest area");
    }

    #[test]
    fn the_speed_and_the_level_go_before_the_button_for_a_file_which_is_never_dropped() {
        // narrow windows lose the level, then the speed; the file button shrinks to the icon instead of going
        let mut a = app("priority", Settings::default());
        let ctx = fresh_ctx();
        for w in WIDTHS {
            let laid = lay_out(&mut a, &ctx, w);
            let has = |n: &str| laid.rects.iter().any(|(m, _)| *m == n);
            if w >= bardata::PHONE_BELOW {
                assert!(has("open-wav"), "@{w}: the button for a file is missing");
            }
            if has("level") {
                assert!(has("wpm"), "@{w}: the level is shown without the speed");
            }
            assert_clean(&laid, w, "priority");
        }
    }

    #[test]
    fn a_window_of_1000_to_1100_points_keeps_the_speed_and_the_level() {
        // the right group gives up "On top" before the speed and the level meter go
        let mut a = app(
            "u4",
            Settings {
                my_call: "SP9XYZ".into(),
                ..Settings::default()
            },
        );
        let ctx = fresh_ctx();
        let has = |l: &Laid, n: &str| l.rects.iter().any(|(m, _)| *m == n);
        let laid = lay_out(&mut a, &ctx, 1000.0);
        assert!(has(&laid, "wpm"), "the speed at 1000 points");
        let laid = lay_out(&mut a, &ctx, 1100.0);
        assert!(
            has(&laid, "wpm") && has(&laid, "level"),
            "speed and level at 1100"
        );
        assert!(!has(&laid, "on-top"), "the switch is the first to go");
        assert_clean(&laid, 1100.0, "u4");
        let laid = lay_out(&mut a, &ctx, 1400.0);
        assert!(has(&laid, "on-top"));
    }

    #[test]
    fn at_1000_points_the_bar_of_every_language_keeps_the_speed_and_the_file_button() {
        // L6-P5 and the decision after loop 6: the speed stays and so does the file button (whole, "WAV…" or the icon)
        let mut with_button = Vec::new();
        for lang in crate::strings::Lang::ALL {
            crate::strings::with_lang(lang, || {
                let mut a = app(
                    "l6-p5",
                    Settings {
                        my_call: "SP9XYZ".into(),
                        ..Settings::default()
                    },
                );
                let ctx = fresh_ctx();
                let laid = lay_out(&mut a, &ctx, 1000.0);
                let has = |n: &str| laid.rects.iter().any(|(m, _)| *m == n);
                assert!(has("wpm"), "{lang:?}: the speed at 1000 points");
                assert!(
                    has("open-wav"),
                    "{lang:?}: the button for a file at 1000 points"
                );
                let w = laid
                    .rects
                    .iter()
                    .find(|(m, _)| *m == "open-wav")
                    .map(|(_, r)| r.width())
                    .unwrap_or(0.0);
                with_button.push((lang.code(), w.round(), laid.two_rows));
                assert_clean(&laid, 1000.0, "l6-p5");
            });
        }
        // the languages that have the button at 1000 points are printed below
        println!("the button for a file at 1000 points: {with_button:?}");
    }

    #[test]
    fn the_end_of_the_bar_gives_way_in_the_order_of_the_owner() {
        // L7-8, L8: the file button (whole, `WAV…`, icon), then the meter, then the word of the recording button, then the speed
        let sp = 3.0;
        let plan = |room: f32| tail_plan(room, 50.0, sp, true, &TailWidths::TYPICAL);
        let mut last = plan(2000.0);
        assert_eq!(
            last,
            TailPlan {
                tempo: true,
                meter: true,
                file: FileForm::Whole,
                rec_dot: false
            }
        );
        let mut order = Vec::new();
        let mut room = 2000.0;
        while room > 0.0 {
            room -= 1.0;
            let p = plan(room);
            // a part that is gone does not come back at a smaller room, and what goes goes in the one order
            if p != last {
                order.push(p);
                last = p;
            }
        }
        let names: Vec<String> = order
            .iter()
            .map(|p| format!("{:?}/{}/{}/{}", p.file, p.meter, p.rec_dot, p.tempo))
            .collect();
        assert_eq!(
            names,
            [
                "Short/true/false/true",
                "Icon/true/false/true",
                "Icon/false/false/true",
                "Icon/false/true/true",
                "Icon/false/true/false",
            ],
            "{names:?}"
        );
        // no speed in RTTY: the plan has none to keep, and the meter and the file stay by their own order
        let p = tail_plan(2000.0, 50.0, sp, false, &TailWidths::TYPICAL);
        assert!(!p.tempo && p.meter && p.file == FileForm::Whole);
    }

    /// Whether the bar at `width` points has the part `name`, for a language and a callsign.
    fn has_part(
        lang: crate::strings::Lang,
        call: &str,
        rtty: bool,
        width: f32,
        name: &str,
    ) -> bool {
        crate::strings::with_lang(lang, || {
            let mut a = app(
                &format!("tempo-{}-{}-{rtty}", lang.code(), call.len()),
                Settings {
                    my_call: call.into(),
                    ..Settings::default()
                },
            );
            a.set_rtty(rtty);
            let ctx = fresh_ctx();
            let laid = lay_out(&mut a, &ctx, width);
            assert_clean(
                &laid,
                width,
                &format!("{} {call:?} rtty {rtty}", lang.code()),
            );
            laid.rects.iter().any(|(n, _)| *n == name)
        })
    }

    /// FUNC4.3: the button of "A place for CQ" comes at the width where it pushes nothing out of the bar.
    #[test]
    fn the_button_of_the_place_for_cq_pushes_no_speed_out_of_the_bar() {
        let at = crate::bardata::CQ_BUTTON_MIN;
        for lang in crate::strings::Lang::ALL {
            for (width, on) in [(at - 1.0, false), (at, true)] {
                let has = |name: &str| has_part(lang, "SP9XYZ/QRP", false, width, name);
                assert_eq!(has("cq"), on, "{} {width}", lang.code());
                assert!(has("wpm"), "{} {width}", lang.code());
            }
        }
    }

    #[test]
    fn the_speed_is_in_the_bar_at_1000_points_in_every_language_with_and_without_a_callsign() {
        // decision 1 of review loop 7: no language is exempt (there is no list of exceptions)
        for lang in crate::strings::Lang::ALL {
            for call in ["", "SP9XYZ", "SP9XYZ/QRP"] {
                assert!(
                    has_part(lang, call, false, 1000.0, "wpm"),
                    "{}: no speed at 1000 points with the callsign {call:?}",
                    lang.code()
                );
                assert!(
                    has_part(lang, call, false, 1000.0, "open-wav"),
                    "{}: no file button at 1000 points with the callsign {call:?}",
                    lang.code()
                );
                // RTTY has no speed in the bar: the bar is clean and the file button stays
                assert!(
                    has_part(lang, call, true, 1000.0, "open-wav"),
                    "{} rtty {call:?}",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn the_level_meter_never_stays_without_the_speed_and_the_file_button_is_there_from_760() {
        for lang in crate::strings::Lang::ALL {
            for width in [760.0, 800.0, 960.0, 1000.0, 1100.0] {
                let level = has_part(lang, "SP9XYZ", false, width, "level");
                let wpm = has_part(lang, "SP9XYZ", false, width, "wpm");
                assert!(
                    !level || wpm,
                    "{} @{width}: the meter without the speed",
                    lang.code()
                );
                assert!(
                    has_part(lang, "SP9XYZ", false, width, "open-wav"),
                    "{} @{width}: no file button from 760",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn the_focus_in_the_frequency_field_does_not_shift_the_bar() {
        // L7-U6: the field has one width drawn and typed
        let mut a = app("freq-focus", Settings::default());
        let ctx = fresh_ctx();
        let before = lay_out(&mut a, &ctx, 1100.0);
        let x_of = |l: &Laid, n: &str| l.rects.iter().find(|(m, _)| *m == n).map(|(_, r)| r.min.x);
        let freq = |l: &Laid| {
            l.rects
                .iter()
                .find(|(m, _)| *m == "freq")
                .map(|(_, r)| r.width())
        };
        let w0 = freq(&before).expect("the field");
        assert!((w0 - FREQ_FIELD_WIDTH).abs() < 1.5, "about 64 points: {w0}");
        let wpm0 = x_of(&before, "wpm").expect("the speed");
        // Tab until the field has the focus
        let mut focused = None;
        for _ in 0..12 {
            ctx.data_mut(|d| d.remove::<Vec<(&'static str, egui::Rect)>>(rects_id()));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 300.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let h = bar_height(ui.ctx());
                egui::Panel::top("top")
                    .exact_size(h)
                    .show(ui, |ui| a.top_bar(ui));
            });
            out.textures_delta.clear();
            if a.freq_editing {
                focused = Some(lay_out_frame_rects(&ctx));
                break;
            }
        }
        let rects = focused.expect("Tab reaches the field of the frequency");
        let w1 = rects
            .iter()
            .find(|(m, _)| *m == "freq")
            .map(|(_, r)| r.width())
            .unwrap_or(0.0);
        let wpm1 = rects
            .iter()
            .find(|(m, _)| *m == "wpm")
            .map(|(_, r)| r.min.x)
            .unwrap_or(0.0);
        assert!(
            (w1 - w0).abs() < 1.0,
            "the field changes width with the focus: {w0} -> {w1}"
        );
        assert!(
            (wpm1 - wpm0).abs() < 1.0,
            "the speed moved: {wpm0} -> {wpm1}"
        );
    }

    /// The rectangles the last frame reported.
    fn lay_out_frame_rects(ctx: &egui::Context) -> Vec<(&'static str, egui::Rect)> {
        ctx.data(|d| d.get_temp::<Vec<(&'static str, egui::Rect)>>(rects_id()))
            .unwrap_or_default()
    }

    #[test]
    fn the_mark_field_keeps_the_word_mark_at_1000_and_800_points() {
        let mut a = app("b3", Settings::default());
        a.set_rtty(true);
        let ctx = fresh_ctx();
        let width_of = |l: &Laid| {
            l.rects
                .iter()
                .find(|(n, _)| *n == "freq")
                .map(|(_, r)| r.width())
                .unwrap_or(0.0)
        };
        let wide = width_of(&lay_out(&mut a, &ctx, 1400.0));
        for w in [800.0, 1000.0, 1100.0] {
            let laid = lay_out(&mut a, &ctx, w);
            assert!(
                (width_of(&laid) - wide).abs() < 1.0,
                "@{w}: the field has no 'Mark': {} vs {wide}",
                width_of(&laid)
            );
            assert_clean(&laid, w, "mark");
        }
    }

    #[test]
    fn the_bar_with_the_rtty_receiver_never_overlaps_at_any_width() {
        let mut a = app("widths-rtty", Settings::default());
        a.set_rtty(true);
        let ctx = fresh_ctx();
        for w in WIDTHS {
            let laid = lay_out(&mut a, &ctx, w);
            assert_clean(&laid, w, "rtty");
            assert!(
                laid.rects.iter().any(|(n, _)| *n == "mode_rtty"),
                "@{w}: the RTTY button is missing"
            );
        }
    }

    /// T67.50c, c2: over the last table of the stopped band mode the lit button "All" keeps the table, "One" and "RTTY" are chosen whatever was
    /// chosen for one signal before, and their keys do the same.
    #[test]
    fn the_modes_are_chosen_over_the_last_table_of_the_band() {
        for (mode, rtty) in [
            (ModeChoice::Single, false),
            (ModeChoice::Multi, false),
            (ModeChoice::Single, true),
        ] {
            let mut a = app(&format!("stopped-{mode:?}-{rtty}"), Settings::default());
            let ctx = fresh_ctx();
            let stopped = |a: &mut CwApp| {
                a.mode = mode;
                a.extra.rtty_enabled = rtty;
                a.band_ui.stopped = true;
            };
            let now = |a: &CwApp| (a.band_shown(), a.mode, a.extra.rtty_enabled);
            stopped(&mut a);
            let laid = lay_out(&mut a, &ctx, 1400.0);
            let buttons = laid.rects.iter().filter(|(n, _)| n.starts_with("mode"));
            let places: Vec<egui::Pos2> = buttons.map(|(_, r)| r.center()).collect();
            click(&mut a, &ctx, 1400.0, places[1]);
            assert_eq!(now(&a), (true, mode, rtty), "the lit button");
            click(&mut a, &ctx, 1400.0, places[0]);
            assert_eq!(now(&a), (false, ModeChoice::Single, false));
            stopped(&mut a);
            click(&mut a, &ctx, 1400.0, places[2]);
            assert_eq!(now(&a), (false, ModeChoice::Single, true));
            stopped(&mut a);
            a.toggle_one_many();
            assert_eq!(now(&a), (false, ModeChoice::Single, false));
            stopped(&mut a);
            a.toggle_rtty();
            assert_eq!(now(&a), (false, ModeChoice::Single, true));
        }
    }

    /// The window after a Stop of the band mode: the last table is there and Start would open the band again.
    fn stopped_with_the_band_next(name: &str, rtty: bool) -> CwApp {
        let mut a = app(name, Settings::default());
        a.model = Some(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
        );
        a.extra.sdr.use_sdr = true;
        a.extra.sdr.mode = crate::sdr::MODE_BAND.into();
        a.extra.sdr.band_rtty = rtty;
        a.band_ui.stopped = true;
        a.band_ui.rtty = rtty;
        a
    }

    /// What is as it was before a choice over the last table: the table, the mode and the receiver of one signal.
    fn untouched(a: &CwApp) -> bool {
        a.band_shown() && a.mode == ModeChoice::Multi && !a.extra.rtty_enabled
    }

    /// Start after the choice, and which decoders it built; then Stop.
    fn started_rtty(a: &mut CwApp) -> bool {
        a.start_band_with(true);
        a.wait_for_start();
        assert!(a.band.is_some(), "{:?}", a.ui_error);
        let rtty = a.band_ui.rtty;
        a.stop_band();
        a.band_ui.stopped = true;
        rtty
    }

    /// T44.36: over the last table of a band that Start opens again, All and RTTY of the bar choose what that Start reads and nothing else;
    /// One is greyed out.
    #[test]
    fn a_click_over_the_last_table_chooses_what_start_reads() {
        for rtty in [false, true] {
            let mut a = stopped_with_the_band_next(&format!("next-click-{rtty}"), rtty);
            a.mode = ModeChoice::Multi;
            assert!(a.band_is_next());
            let ctx = fresh_ctx();
            let laid = lay_out(&mut a, &ctx, 1400.0);
            let buttons = laid.rects.iter().filter(|(n, _)| n.starts_with("mode"));
            let places: Vec<egui::Pos2> = buttons.map(|(_, r)| r.center()).collect();
            assert_eq!(places.len(), 3, "{:?}", laid.rects);
            // One: nothing
            click(&mut a, &ctx, 1400.0, places[0]);
            assert!(untouched(&a) && a.extra.sdr.band_rtty == rtty, "One");
            for (button, want) in [(2, true), (1, false), (1, false), (2, true)] {
                click(&mut a, &ctx, 1400.0, places[button]);
                assert!(untouched(&a), "button {button}");
                assert_eq!(a.extra.sdr.band_rtty, want, "button {button}");
            }
            assert!(started_rtty(&mut a));
        }
    }

    /// T44.36: the same with the keys: the arrows move between All and RTTY, Ctrl+Y turns the choice round, Ctrl+M does nothing.
    #[test]
    fn the_keys_over_the_last_table_choose_what_start_reads() {
        let mut a = stopped_with_the_band_next("next-keys", false);
        a.mode = ModeChoice::Multi;
        let ctx = fresh_ctx();
        let press = |a: &mut CwApp, key: egui::Key, modifiers: egui::Modifiers| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 300.0),
                )),
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                a.handle_shortcuts(ui.ctx());
                let h = bar_height(ui.ctx());
                egui::Panel::top("top")
                    .exact_size(h)
                    .show(ui, |ui| a.top_bar(ui));
            });
            out.textures_delta.clear();
        };
        let cmd = egui::Modifiers::COMMAND;
        press(&mut a, egui::Key::Y, cmd);
        assert!(untouched(&a) && a.extra.sdr.band_rtty, "Ctrl+Y");
        press(&mut a, egui::Key::M, cmd);
        assert!(untouched(&a) && a.extra.sdr.band_rtty, "Ctrl+M");
        press(&mut a, egui::Key::Y, cmd);
        assert!(untouched(&a) && !a.extra.sdr.band_rtty, "Ctrl+Y again");
        // Tab to the lit button, All
        let laid = lay_out(&mut a, &ctx, 1400.0);
        let all = laid.rects.iter().filter(|(n, _)| n.starts_with("mode"));
        let all = all.map(|(_, r)| r.center()).nth(1).expect("All");
        let on_all = |ctx: &egui::Context| {
            let id = ctx.memory(|m| m.focused());
            let r = id.and_then(|id| ctx.read_response(id));
            r.is_some_and(|r| r.rect.contains(all))
        };
        let none = egui::Modifiers::NONE;
        for _ in 0..60 {
            if on_all(&ctx) {
                break;
            }
            press(&mut a, egui::Key::Tab, none);
        }
        assert!(on_all(&ctx), "All is reached with Tab");
        for (key, want) in [
            (egui::Key::ArrowRight, true),
            (egui::Key::ArrowRight, false),
            (egui::Key::ArrowLeft, true),
            (egui::Key::ArrowLeft, false),
            (egui::Key::End, true),
            (egui::Key::Home, false),
            (egui::Key::ArrowRight, true),
        ] {
            press(&mut a, key, none);
            assert!(untouched(&a), "{key:?}");
            assert_eq!(a.extra.sdr.band_rtty, want, "{key:?}");
        }
        assert!(started_rtty(&mut a));
    }

    /// T67.50c, c2: the word of the band mode stands whole in the place of the tone, in every language.
    #[test]
    fn the_word_of_the_band_mode_fits_the_place_of_the_tone() {
        use crate::strings::{with_lang, Lang};
        for lang in Lang::ALL {
            with_lang(lang, || {
                let word = band_word();
                assert!(
                    !word.is_empty() && !word.contains(['(', '\u{ff08}']),
                    "{word}"
                );
                let ctx = fresh_ctx();
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    band_word_box(ui, egui::Color32::WHITE);
                });
                out.textures_delta.clear();
                let drawn = out.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.galley.size().x)),
                    _ => None,
                });
                let (text, width) = drawn.expect("the word");
                assert_eq!(text, word);
                assert!(width <= FREQ_FIELD_WIDTH + 1.0, "{word}: {width}");
            });
        }
    }

    /// T67.19: while the band is received the speed, the level and the tone of one signal are not in the bar, or are greyed out, and the buttons
    /// "One" and "RTTY" change nothing; the choice made for one signal is there again after it.
    #[test]
    fn the_band_mode_has_no_speed_and_no_level_and_only_the_button_all() {
        for rtty in [false, true] {
            let mut a = app(&format!("band-{rtty}"), Settings::default());
            a.model = Some(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
            );
            a.extra.sdr.use_sdr = true;
            a.extra.sdr.mode = crate::sdr::MODE_BAND.into();
            a.set_rtty(rtty);
            let ctx = fresh_ctx();
            let named = |l: &Laid, n: &str| l.rects.iter().any(|(m, _)| *m == n);
            let before = lay_out(&mut a, &ctx, 1400.0);
            assert!(named(&before, "level") && named(&before, "wpm") != rtty);
            a.start_band_with(true);
            a.wait_for_start();
            assert!(a.band.is_some(), "{:?}", a.ui_error);
            for w in WIDTHS {
                let laid = lay_out(&mut a, &ctx, w);
                assert_clean(&laid, w, "band");
                assert!(
                    !named(&laid, "wpm") && !named(&laid, "level"),
                    "@{w}: {:?}",
                    laid.rects
                );
            }
            // a click on every button of the group: nothing of what was chosen for one signal changes
            let laid = lay_out(&mut a, &ctx, 1400.0);
            let record = laid.rects.iter().find(|(n, _)| *n == "record");
            let record = record.expect("the button").1.center();
            click(&mut a, &ctx, 1400.0, record);
            assert!(a.rec_path.is_none(), "nothing would be recorded");
            let buttons = laid.rects.iter().filter(|(n, _)| n.starts_with("mode"));
            let places: Vec<egui::Pos2> = buttons.map(|(_, r)| r.center()).collect();
            assert_eq!(places.len(), 3, "{:?}", laid.rects);
            for pos in &places {
                click(&mut a, &ctx, 1400.0, *pos);
                assert!(a.mode == ModeChoice::Single && a.extra.rtty_enabled == rtty);
            }
            a.stop_band();
            let after = lay_out(&mut a, &ctx, 1400.0);
            assert!(named(&after, "level") && named(&after, "wpm") != rtty);
            // the same clicks work again
            click(&mut a, &ctx, 1400.0, places[1]);
            assert!(a.mode == ModeChoice::Multi && !a.extra.rtty_enabled);
        }
    }

    /// Presses and releases the mouse at `pos` in the bar.
    fn click(app: &mut CwApp, ctx: &egui::Context, width: f32, pos: egui::Pos2) {
        for pressed in [None, Some(true), Some(false)] {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend(pressed.map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            }));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 300.0),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let h = bar_height(ui.ctx());
                egui::Panel::top("top")
                    .exact_size(h)
                    .show(ui, |ui| app.top_bar(ui));
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn the_bar_wraps_into_two_rows_only_when_it_must() {
        let mut a = app(
            "wrap",
            Settings {
                my_call: "SP9XYZ".into(),
                ..Settings::default()
            },
        );
        let ctx = fresh_ctx();
        let narrow = lay_out(&mut a, &ctx, 640.0);
        assert!(narrow.two_rows, "640 points do not fit both groups");
        assert!(
            narrow.panel.height() >= BAR_HEIGHT_TWO_ROWS - 0.5,
            "the panel grows with the second row: {:?}",
            narrow.panel
        );
        let wide = lay_out(&mut a, &ctx, 1400.0);
        assert!(!wide.two_rows, "1400 points fit in one row");
        assert!((wide.panel.height() - BAR_HEIGHT).abs() < 0.5);
        // in one row the groups are on one line; in two, the second group is below the first
        let y = |l: &Laid, n: &str| {
            l.rects
                .iter()
                .find(|(m, _)| *m == n)
                .map(|(_, r)| r.center().y)
        };
        let (r, st) = (
            y(&wide, "run").unwrap_or(0.0),
            y(&wide, "settings").unwrap_or(99.0),
        );
        assert!((r - st).abs() < 2.0, "one row: {r} vs {st}");
        let (r, st) = (
            y(&narrow, "run").unwrap_or(99.0),
            y(&narrow, "settings").unwrap_or(0.0),
        );
        assert!(st > r + 10.0, "two rows: {r} vs {st}");
    }

    /// The plan of the bar after the layout settled.
    fn plan_of(ctx: &egui::Context, width: f32) -> BarPlan {
        bar_plan(width, &bar_measure(ctx))
    }

    #[test]
    fn the_plan_of_the_bar_does_not_change_with_the_values_it_shows() {
        // L8-F2, L8-b4, L8-C2 (program side): while receiving and recording the speed, the time, the level and the word of the
        // button change all the time; the plan (one row or two, what is dropped) must stay the same at one width
        for lang in [
            crate::strings::Lang::En,
            crate::strings::Lang::Uk,
            crate::strings::Lang::Ru,
            crate::strings::Lang::De,
            crate::strings::Lang::Pl,
        ] {
            crate::strings::with_lang(lang, || {
                for rtty in [false, true] {
                    for recording in [false, true] {
                        let mut a = app(
                            &format!("flip-{}-{rtty}-{recording}", lang.code()),
                            Settings {
                                my_call: "SP9XYZ".into(),
                                ..Settings::default()
                            },
                        );
                        a.set_rtty(rtty);
                        let ctx = fresh_ctx();
                        for w in [
                            760.0, 800.0, 900.0, 960.0, 1000.0, 1040.0, 1100.0, 1180.0, 1280.0,
                            1400.0,
                        ] {
                            let mut seen = Vec::new();
                            for (i, t) in [0.0, 9.0, 59.0, 599.0, 5999.0].iter().enumerate() {
                                if recording {
                                    a.rec_path = Some(std::path::PathBuf::from("x.wav"));
                                    a.state.recording_s = Some(*t);
                                }
                                a.state.input_peak_dbfs = -(i as f32 * 20.0);
                                let laid = lay_out(&mut a, &ctx, w);
                                assert_clean(
                                    &laid,
                                    w,
                                    &format!("{} rtty {rtty} rec {recording} t {t}", lang.code()),
                                );
                                seen.push((plan_of(&ctx, w), laid.two_rows));
                            }
                            assert!(
                                seen.windows(2).all(|p| p[0] == p[1]),
                                "{} rtty {rtty} rec {recording} @{w}: the plan changes with the values: {seen:?}",
                                lang.code()
                            );
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn the_bar_has_one_row_whenever_the_smallest_plan_fits_in_it() {
        // L8-b4: no band of a few points where the bar wraps although a smaller form of an optional part would fit
        for lang in [
            crate::strings::Lang::En,
            crate::strings::Lang::Uk,
            crate::strings::Lang::Ru,
        ] {
            crate::strings::with_lang(lang, || {
                let mut a = app(
                    &format!("one-row-{}", lang.code()),
                    Settings {
                        my_call: "SP9XYZ".into(),
                        ..Settings::default()
                    },
                );
                let ctx = fresh_ctx();
                let mut w = 700.0;
                while w <= 1400.0 {
                    let laid = lay_out(&mut a, &ctx, w);
                    let m = bar_measure(&ctx);
                    let smallest = tail_candidates(true).last().copied().expect("a plan");
                    let need = m.core
                        + m.rec_dot
                        + tail_need(&smallest, m.spacing, &m.tail)
                        + GROUP_GAP
                        + m.right;
                    let fits = need <= w - PANEL_MARGINS - FIT_SLACK;
                    assert_eq!(
                        !laid.two_rows,
                        fits,
                        "{} @{w}: one row {} but the smallest plan needs {need}",
                        lang.code(),
                        !laid.two_rows
                    );
                    assert_clean(&laid, w, "one-row");
                    w += 3.0;
                }
            });
        }
    }

    #[test]
    fn on_top_never_takes_the_room_of_the_speed_the_meter_and_the_file_name() {
        // L8-b5
        let mut a = app(
            "ontop",
            Settings {
                my_call: "SP9XYZ".into(),
                ..Settings::default()
            },
        );
        let ctx = fresh_ctx();
        let mut w = 1100.0;
        while w <= 1500.0 {
            let laid = lay_out(&mut a, &ctx, w);
            let has = |n: &str| laid.rects.iter().any(|(m, _)| *m == n);
            if has("on-top") {
                assert!(has("wpm") && has("level") && has("open-wav"), "@{w}");
                let open = laid
                    .rects
                    .iter()
                    .find(|(m, _)| *m == "open-wav")
                    .map(|(_, r)| r.width());
                assert!(
                    open.is_some_and(|x| x > FOLDER_BUTTON_WIDTH + 1.0),
                    "@{w}: the file button is the icon beside On top"
                );
            }
            w += 4.0;
        }
    }

    #[test]
    fn the_level_meter_has_one_width_in_every_state() {
        // L8-b4: the value and the word overload do not change the width
        for lang in [
            crate::strings::Lang::En,
            crate::strings::Lang::Uk,
            crate::strings::Lang::De,
        ] {
            crate::strings::with_lang(lang, || {
                let a = app("meter-width", Settings::default());
                let ctx = fresh_ctx();
                let mut widths = Vec::new();
                for (running, peak, over) in [
                    (false, -120.0, false),
                    (true, -9.0, false),
                    (true, -99.0, false),
                    (true, -3.0, true),
                ] {
                    let mut got = 0.0;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        let r = ui.horizontal(|ui| a.draw_level_meter(ui, running, peak, over));
                        got = r.response.rect.width();
                        assert!(
                            a.level_meter_width(ui) + 0.5 >= got,
                            "{got} against the plan"
                        );
                        assert!(
                            (a.level_meter_width(ui) - got).abs() < 12.0,
                            "plan {} real {got}",
                            a.level_meter_width(ui)
                        );
                    });
                    out.textures_delta.clear();
                    widths.push(got);
                }
                assert!(
                    widths.windows(2).all(|p| (p[0] - p[1]).abs() < 0.5),
                    "{}: {widths:?}",
                    lang.code()
                );
            });
        }
    }

    #[test]
    fn the_thresholds_are_the_window_and_the_order_is_the_same_at_every_width() {
        // L8-b8, L8-F3, L8-F4: the speed is not dropped under 960 points while it fits, and the file button is never the icon
        // with room for the name
        let mut a = app(
            "order",
            Settings {
                my_call: "SP9XYZ".into(),
                ..Settings::default()
            },
        );
        let ctx = fresh_ctx();
        let mut w = 760.0;
        while w <= 1400.0 {
            let laid = lay_out(&mut a, &ctx, w);
            let plan = plan_of(&ctx, w);
            let m = bar_measure(&ctx);
            if !laid.two_rows {
                // a part that was dropped did not fit: putting the next one back would not have fitted either
                let better: Vec<TailPlan> = tail_candidates(true)
                    .into_iter()
                    .take_while(|p| *p != plan.tail)
                    .collect();
                for p in better {
                    let need = m.core
                        + if p.rec_dot { m.rec_dot } else { m.rec_full }
                        + tail_need(&p, m.spacing, &m.tail)
                        + GROUP_GAP
                        + m.right
                        + if plan.on_top {
                            m.on_top + m.spacing
                        } else {
                            0.0
                        };
                    assert!(
                        need > w - PANEL_MARGINS - FIT_SLACK,
                        "@{w}: {p:?} would have fitted"
                    );
                }
            }
            w += 7.0;
        }
    }

    /// One frame of the bar with `events`; returns the rectangles it reported.
    fn frame_with(
        a: &mut CwApp,
        ctx: &egui::Context,
        width: f32,
        events: Vec<egui::Event>,
    ) -> Vec<(&'static str, egui::Rect)> {
        ctx.data_mut(|d| d.remove::<Vec<(&'static str, egui::Rect)>>(rects_id()));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 300.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let h = bar_height(ui.ctx());
            egui::Panel::top("top")
                .exact_size(h)
                .show(ui, |ui| a.top_bar(ui));
        });
        out.textures_delta.clear();
        lay_out_frame_rects(ctx)
    }

    fn click_at(pos: egui::Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(pos), button(true), button(false)]
    }

    fn key_event(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_click_on_the_callsign_opens_the_field_at_a_tight_bar_in_every_language() {
        // L8-F1: the field took more room than the label and the bar was laid out again, which dropped the edit
        for lang in crate::strings::Lang::ALL {
            crate::strings::with_lang(lang, || {
                for w in [1000.0, 1100.0, 1160.0] {
                    let mut a = app(
                        &format!("click-{}-{w}", lang.code()),
                        Settings {
                            my_call: "SP9XYZ".into(),
                            ..Settings::default()
                        },
                    );
                    let ctx = fresh_ctx();
                    let laid = lay_out(&mut a, &ctx, w);
                    let at = laid
                        .rects
                        .iter()
                        .find(|(n, _)| *n == "call")
                        .map(|(_, r)| r.center())
                        .expect("the callsign");
                    let before = bar_measure(&ctx).right;
                    frame_with(&mut a, &ctx, w, click_at(at));
                    for _ in 0..6 {
                        frame_with(&mut a, &ctx, w, vec![]);
                    }
                    assert!(
                        a.my_call_edit.is_some(),
                        "{} @{w}: the field did not stay open",
                        lang.code()
                    );
                    let after = bar_measure(&ctx).right;
                    assert!(
                        (after - before).abs() < 4.0,
                        "{} @{w}: the bar changes width with the field: {before} -> {after}",
                        lang.code()
                    );
                }
            });
        }
    }

    #[test]
    fn a_callsign_typed_in_the_bar_is_kept_by_tab_and_by_a_click_elsewhere_and_dropped_by_esc() {
        // L8-b3
        let open = |name: &str| {
            let mut a = app(name, Settings::default());
            a.my_call_edit = Some(String::new());
            a.my_call_fresh = true;
            let ctx = fresh_ctx();
            for _ in 0..3 {
                frame_with(&mut a, &ctx, 1100.0, vec![]);
            }
            frame_with(
                &mut a,
                &ctx,
                1100.0,
                vec![egui::Event::Text("dl1abc".into())],
            );
            frame_with(&mut a, &ctx, 1100.0, vec![]);
            (a, ctx)
        };
        let (mut a, ctx) = open("b3-tab");
        assert!(a.my_call_edit.is_some(), "the field is open");
        frame_with(&mut a, &ctx, 1100.0, vec![key_event(egui::Key::Tab)]);
        frame_with(&mut a, &ctx, 1100.0, vec![]);
        assert_eq!(a.extra.my_call, "DL1ABC", "Tab saves a valid callsign");
        let (mut a, ctx) = open("b3-esc");
        frame_with(&mut a, &ctx, 1100.0, vec![key_event(egui::Key::Escape)]);
        frame_with(&mut a, &ctx, 1100.0, vec![]);
        assert_eq!(a.extra.my_call, "", "Esc saves nothing");
        assert!(a.my_call_edit.is_none());
        let (mut a, ctx) = open("b3-click");
        let away = egui::pos2(60.0, 20.0);
        frame_with(&mut a, &ctx, 1100.0, click_at(away));
        frame_with(&mut a, &ctx, 1100.0, vec![]);
        assert_eq!(a.extra.my_call, "DL1ABC", "a click elsewhere saves it");
    }

    #[test]
    fn esc_in_the_frequency_fields_keeps_the_value_and_the_receiver_is_not_retuned() {
        // L8-b2: CW field and RTTY mark field, real key events
        let ctx = fresh_ctx();
        for rtty in [false, true] {
            let mut a = app(&format!("esc-{rtty}"), Settings::default());
            a.set_rtty(rtty);
            let w = 1100.0;
            let laid = lay_out(&mut a, &ctx, w);
            let at = laid
                .rects
                .iter()
                .find(|(n, _)| *n == "freq")
                .map(|(_, r)| r.center())
                .expect("the field");
            let value = |a: &CwApp| {
                if rtty {
                    a.extra.rtty.mark_hz()
                } else {
                    a.freq_hz
                }
            };
            let before = value(&a);
            let sent = a.pending_mode_send;
            // a click that is not a drag opens the field for typing
            frame_with(&mut a, &ctx, w, click_at(at));
            for _ in 0..3 {
                frame_with(&mut a, &ctx, w, vec![]);
            }
            assert!(a.freq_editing, "rtty {rtty}: the field has the focus");
            frame_with(&mut a, &ctx, w, vec![egui::Event::Text("9".into())]);
            frame_with(&mut a, &ctx, w, vec![]);
            assert!(
                (value(&a) - before).abs() < 1e-9,
                "rtty {rtty}: no change while typing"
            );
            frame_with(&mut a, &ctx, w, vec![key_event(egui::Key::Escape)]);
            for _ in 0..4 {
                frame_with(&mut a, &ctx, w, vec![]);
            }
            assert!(
                (value(&a) - before).abs() < 1e-9,
                "rtty {rtty}: Esc changed {before} to {}",
                value(&a)
            );
            assert_eq!(
                a.pending_mode_send, sent,
                "rtty {rtty}: the receiver is not retuned"
            );
            assert!(
                !a.freq_editing,
                "rtty {rtty}: the field gave the focus back"
            );
        }
    }

    #[test]
    fn the_arrows_in_the_frequency_field_are_steps_and_a_typed_value_is_a_choice() {
        // the review of T39.36: after fine tuning the callsign stays at the tone, so the program tells the two apart
        let ctx = fresh_ctx();
        let mut a = app("freq-steps", Settings::default());
        let w = 1100.0;
        let laid = lay_out(&mut a, &ctx, w);
        let field = laid.rects.iter().find(|(n, _)| *n == "freq");
        let at = field.map(|(_, r)| r.center()).expect("the field");
        let start = a.freq_hz;
        frame_with(&mut a, &ctx, w, click_at(at));
        for _ in 0..3 {
            frame_with(&mut a, &ctx, w, vec![]);
        }
        let tuned = |a: &CwApp, moved: f64, stepped: f64| {
            (a.freq_hz - start - moved).abs() < 1e-9 && (a.stepped_hz - stepped).abs() < 1e-9
        };
        for (key, hz) in [
            (egui::Key::ArrowUp, 10.0),
            (egui::Key::ArrowUp, 20.0),
            (egui::Key::ArrowDown, 10.0),
        ] {
            frame_with(&mut a, &ctx, w, vec![key_event(key)]);
            assert!(tuned(&a, hz, hz), "{} {}", a.freq_hz, a.stepped_hz);
        }
        // Enter: the receiver is tuned by the steps
        frame_with(&mut a, &ctx, w, vec![key_event(egui::Key::Enter)]);
        assert!(tuned(&a, 10.0, 10.0) && a.pending_mode_send);
        // a value typed after a step: only the step is one
        frame_with(&mut a, &ctx, w, click_at(at));
        for _ in 0..3 {
            frame_with(&mut a, &ctx, w, vec![]);
        }
        frame_with(&mut a, &ctx, w, vec![key_event(egui::Key::ArrowUp)]);
        let typed = format!("{:.0}", start + 200.0);
        frame_with(&mut a, &ctx, w, vec![egui::Event::Text(typed)]);
        frame_with(&mut a, &ctx, w, vec![key_event(egui::Key::Enter)]);
        assert!(tuned(&a, 200.0, 20.0), "{} {}", a.freq_hz, a.stepped_hz);
    }

    #[test]
    fn the_mark_field_is_one_box_with_or_without_the_focus() {
        // L8-b7: the box does not shrink when it takes the focus
        let mut a = app("b7", Settings::default());
        a.set_rtty(true);
        let ctx = fresh_ctx();
        let w = 1000.0;
        let laid = lay_out(&mut a, &ctx, w);
        let (at, w0) = laid
            .rects
            .iter()
            .find(|(n, _)| *n == "freq")
            .map(|(_, r)| (r.center(), r.width()))
            .expect("the field");
        let file_x = |rects: &[(&'static str, egui::Rect)]| {
            rects
                .iter()
                .find(|(n, _)| *n == "open-wav")
                .map(|(_, r)| r.min.x)
        };
        let x0 = file_x(&laid.rects);
        frame_with(&mut a, &ctx, w, click_at(at));
        let mut rects = Vec::new();
        for _ in 0..3 {
            rects = frame_with(&mut a, &ctx, w, vec![]);
        }
        assert!(a.freq_editing);
        let w1 = rects
            .iter()
            .find(|(n, _)| *n == "freq")
            .map(|(_, r)| r.width())
            .unwrap_or(0.0);
        assert!((w1 - w0).abs() < 1.0, "{w0} -> {w1}");
        assert_eq!(
            file_x(&rects).map(f32::round),
            x0.map(f32::round),
            "the file button moved"
        );
    }

    #[test]
    fn the_callsign_field_in_edit_mode_does_not_overlap_either() {
        let mut a = app("edit", Settings::default());
        a.my_call_edit = Some("SP9XYZ".into());
        a.my_call_fresh = false;
        let ctx = fresh_ctx();
        for w in [640.0, 800.0, 1000.0, 1400.0] {
            a.my_call_edit = Some("SP9XYZ".into());
            let laid = lay_out(&mut a, &ctx, w);
            assert_clean(&laid, w, "editing");
        }
    }
}

/// Width of the segments of the level meter, points.
pub(crate) const LEVEL_BAR_WIDTH: f32 = 44.0;

/// Whether the number beside the level meter is drawn in a window `window` points wide (`tools/ui/bar.json`, the same threshold
/// as the page's `body.level-narrow`): below it the meter stands alone and the word of an overload hangs under it.
pub fn level_text_shown(window: f32) -> bool {
    window >= crate::bardata::LEVEL_TEXT_MIN
}

/// Draws a numeric field so that Esc cancels the typing and keeps `value` (L8-b2). egui commits a text typed into a drag
/// value one frame after Esc has made it lose the focus; the frame in which Esc is pressed and the next one are therefore
/// drawn with a value that differs a little from the real one, so that the field takes the typed text for stale and leaves
/// the value alone. `add` draws the field and returns its response.
pub(crate) fn cancel_on_escape(
    ui: &mut egui::Ui,
    value: &mut f64,
    add: impl FnOnce(&mut egui::Ui, &mut f64) -> egui::Response,
) -> egui::Response {
    let id = ui.next_auto_id();
    let focus_key = id.with("esc-had-focus");
    let flag = id.with("esc-cancelled");
    let after_esc = ui
        .data_mut(|d| d.remove_temp::<bool>(flag))
        .unwrap_or(false);
    // egui takes the focus from the field at the start of the frame in which Esc is pressed, so the field is asked what it had
    // on the frame before
    let had_focus = ui.data(|d| d.get_temp::<bool>(focus_key)).unwrap_or(false);
    let esc_now =
        had_focus && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if esc_now {
        ui.data_mut(|d| d.insert_temp(flag, true));
        ui.ctx().request_repaint();
    }
    let r = if esc_now || after_esc {
        // the two frames differ from each other too: the text of the first one must not match the value of the second
        let mut shown = *value + if esc_now { 1e-3 } else { 2e-3 };
        add(ui, &mut shown)
    } else {
        add(ui, value)
    };
    let focused = r.has_focus() && !esc_now;
    ui.data_mut(|d| d.insert_temp(focus_key, focused));
    r
}

/// The arrow keys (up minus down, each press counted) as a step of `per_press` Hz, consumed, while the next field to be
/// drawn in `ui` has the focus; 0 when it has not (or no key was pressed).
pub(crate) fn arrow_step_hz(ui: &egui::Ui, per_press: f64) -> f64 {
    let id = ui.next_auto_id();
    if !ui.memory(|m| m.has_focus(id)) {
        return 0.0;
    }
    ui.input_mut(|i| {
        i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as f64
            - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as f64
    }) * per_press
}

/// A field for a frequency in Hz that is typed, not dragged (the mark tone and the free shift): the value is
/// taken when the typing ends (Enter or the focus leaving), never on a keystroke, so that "1500" is not judged
/// as "1", "15" and "150" on its way; a drag over the field changes nothing. Whole Hz are written without a
/// decimal part (`2125`), a fraction with the decimal mark of the language (`2125,5`). Draw it with
/// [`add_typed_hz`], which also steps it with the arrow keys.
pub(crate) fn typed_hz_field(value: &mut f64) -> egui::DragValue<'_> {
    // the text the field shows: whole Hz plain, a fraction with the mark of the language of the window
    egui::DragValue::new(value)
        .max_decimals(1)
        .speed(0.0)
        .update_while_editing(false)
        .custom_formatter(|v, _| hz_text(v, crate::strings::lang()))
        .custom_parser(crate::settings_ui::parse_decimal)
        .suffix(" Hz")
}

/// The text of a typed Hz field for `v`: one decimal at most, the decimal mark of `lang`, whole Hz without a decimal part.
pub(crate) fn hz_text(v: f64, lang: crate::strings::Lang) -> String {
    crate::statusbar::number_text((v * 10.0).round() / 10.0, lang)
}

/// Adds a [`typed_hz_field`] with an optional `prefix` and `range`. The arrow keys (up, down) change the value by
/// 1 Hz while the field has the focus, as the page's number field does; the caller sees it as `changed()`, and
/// the dragging stays off.
pub(crate) fn add_typed_hz(
    ui: &mut egui::Ui,
    value: &mut f64,
    prefix: &str,
    range: Option<std::ops::RangeInclusive<f64>>,
) -> egui::Response {
    // the id the field is going to have; its own arrow handling would use a step of 0
    let id = ui.next_auto_id();
    let step = if ui.memory(|m| m.has_focus(id)) {
        ui.input_mut(|i| {
            i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as f64
                - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as f64
        })
    } else {
        0.0
    };
    let before = *value;
    if step != 0.0 {
        let mut v = value.round() + step;
        if let Some(r) = &range {
            v = v.clamp(*r.start(), *r.end());
        }
        *value = v;
    }
    let stepped = (*value - before).abs() > 1e-9;
    // Esc puts the typing away and keeps the value (L8-b2), here and in every typed Hz field of the program
    let mut r = cancel_on_escape(ui, value, |ui, v| {
        let mut field = typed_hz_field(v);
        if !prefix.is_empty() {
            field = field.prefix(prefix.to_string());
        }
        if let Some(r) = range {
            field = field.range(r);
        }
        ui.add(field)
    });
    if stepped {
        r.mark_changed();
    }
    r
}

#[cfg(test)]
mod typed_field_tests {
    use super::*;

    /// Runs one frame with a typed-in field and returns its response.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, value: &mut f64) -> egui::Response {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut r = None;
        let mut out = ctx.run_ui(input, |ui| {
            r = Some(add_typed_hz(ui, value, "", None));
        });
        out.textures_delta.clear();
        r.expect("the field was drawn")
    }

    fn arrow(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn arrows_step_a_focused_field_by_the_given_hz_and_only_then() {
        let ctx = egui::Context::default();
        let run = |events: Vec<egui::Event>, focus: Option<egui::Id>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = (0.0, egui::Id::NULL);
            let mut full = ctx.run_ui(input, |ui| {
                let id = ui.next_auto_id();
                if let Some(f) = focus {
                    ui.memory_mut(|m| m.request_focus(f));
                }
                out = (arrow_step_hz(ui, 10.0), id);
                ui.add(egui::DragValue::new(&mut 0.0_f64));
            });
            full.textures_delta.clear();
            out
        };
        let (_, id) = run(vec![], None);
        // without the focus the arrows are not taken
        assert_eq!(run(vec![arrow(egui::Key::ArrowUp)], None).0, 0.0);
        run(vec![], Some(id));
        assert!((run(vec![arrow(egui::Key::ArrowUp)], None).0 - 10.0).abs() < 1e-9);
        assert!((run(vec![arrow(egui::Key::ArrowDown)], None).0 + 10.0).abs() < 1e-9);
    }

    fn enter() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn typing_1500_and_enter_gives_1500_and_changes_nothing_on_the_way() {
        let ctx = egui::Context::default();
        let mut v = 2125.0_f64;
        let id = frame(&ctx, vec![], &mut v).id;
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&ctx, vec![], &mut v);
        let select_all = egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(&ctx, vec![select_all], &mut v);
        let mut changed_early = false;
        for c in ["1", "5", "0", "0"] {
            let r = frame(&ctx, vec![egui::Event::Text(c.into())], &mut v);
            changed_early |= r.changed();
        }
        assert!(!changed_early, "no change while typing");
        assert!((v - 2125.0).abs() < 1e-9);
        let r = frame(&ctx, vec![enter()], &mut v);
        assert!(r.changed());
        assert!((v - 1500.0).abs() < 1e-9, "{v}");
    }

    #[test]
    fn a_drag_over_the_field_changes_nothing() {
        let ctx = egui::Context::default();
        let mut v = 2125.0_f64;
        let r = frame(&ctx, vec![], &mut v);
        let at = r.rect.center();
        let ptr = |e| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: e,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, vec![egui::Event::PointerMoved(at), ptr(true)], &mut v);
        frame(
            &ctx,
            vec![egui::Event::PointerMoved(at + egui::vec2(40.0, 0.0))],
            &mut v,
        );
        frame(&ctx, vec![ptr(false)], &mut v);
        assert!((v - 2125.0).abs() < 1e-9, "{v}");
    }

    fn key(k: egui::Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_arrow_keys_step_the_focused_field_by_one_hertz() {
        let ctx = egui::Context::default();
        let mut v = 2125.0_f64;
        let id = frame(&ctx, vec![], &mut v).id;
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&ctx, vec![], &mut v);
        let r = frame(&ctx, vec![key(egui::Key::ArrowUp)], &mut v);
        assert!(r.changed());
        assert!((v - 2126.0).abs() < 1e-9, "{v}");
        let r = frame(&ctx, vec![key(egui::Key::ArrowDown)], &mut v);
        assert!(r.changed());
        frame(&ctx, vec![key(egui::Key::ArrowDown)], &mut v);
        assert!((v - 2124.0).abs() < 1e-9, "{v}");
        // an unfocused field does not take the keys
        let other = egui::Context::default();
        let mut w = 1000.0_f64;
        frame(&other, vec![key(egui::Key::ArrowUp)], &mut w);
        assert!((w - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn whole_hertz_have_no_decimal_part_and_the_language_sets_the_mark() {
        // the text of the field itself (its formatter), with the language given, not set for the whole process (L6-7)
        use crate::strings::Lang;
        for (lang, v, shown) in [
            (Lang::En, 2125.0, "2125"),
            (Lang::De, 2125.0, "2125"),
            (Lang::En, 2125.5, "2125.5"),
            (Lang::De, 2125.5, "2125,5"),
            (Lang::Pl, 2125.54, "2125,5"),
            (Lang::Ja, 2125.46, "2125.5"),
        ] {
            assert_eq!(hz_text(v, lang), shown, "{lang:?} {v}");
        }
        // the text comes back through the parser of the field in the same language
        for lang in [Lang::De, Lang::En] {
            let back = crate::settings_ui::parse_decimal(&hz_text(2125.5, lang));
            assert!(
                back.is_some_and(|b| (b - 2125.5).abs() < 1e-9),
                "{lang:?} {back:?}"
            );
        }
        // and the field shows it: drawn in German, the typed value is read as 2125,5
        crate::strings::with_lang(Lang::De, || {
            let ctx = egui::Context::default();
            let mut v = 2125.5_f64;
            let r = frame(&ctx, vec![], &mut v);
            assert!((v - 2125.5).abs() < 1e-9);
            assert!(r.rect.width() > 0.0);
        });
    }
}
