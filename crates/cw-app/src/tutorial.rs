//! First-run tutorial (T24.7, minimum variant, extended by T39.8, T39.9, T39.24, T39.53 and the Learn step): eight steps, nothing about the TNC
//! port. Step 1 the callsign, step 2 the audio input with a level check, step 3 the mode and a short map of the
//! window, step 4 the three work areas (Ragchew, Contest, DX), step 5 how uncertain characters are drawn, with
//! a sample line, step 6 the settings panel of the waterfall (T39.24), step 7 that RTTY is supported and how to switch it on
//! (T39.53). Every value goes through the functions the settings window and the bars use (`save_my_call`,
//! `set_mode`, `switch_workspace`, the device list), so there is one source of truth.

use crate::app::CwApp;
use crate::settings::ModeChoice;
use crate::strings::{fill, s as txt};
use crate::textpanel::SUP_SCALE;
use crate::theme::Theme;
use crate::workspace::Workspace;
use std::path::Path;

/// The number of steps of the tutorial (the title says "step n of N").
pub const STEPS: usize = 8;

/// Distance of the tutorial window from the top edge of the program (T39.20).
const TUT_TOP: f32 = 40.0;

/// Height of the body of the tutorial, the part between the title and the buttons (T39.20): the tallest step fits it,
/// a shorter one leaves the space, and a longer one scrolls.
const TUT_BODY_HEIGHT: f32 = 330.0;
/// The tallest body of the tutorial window (T39.34).
const TUT_BODY_MAX_HEIGHT: f32 = 480.0;

/// Splits the text of a work area (step 4) into its lead-in, the first sentence that says what the area is for, and the
/// rest (T39.20). The sentence ends at the first full stop or ideographic full stop; a text without one is all rest.
pub fn lead_in(text: &str) -> (&str, &str) {
    match text.find(['.', '。']) {
        Some(i) => {
            let end = i + text[i..].chars().next().map_or(1, char::len_utf8);
            (&text[..end], text[end..].trim_start())
        }
        None => ("", text),
    }
}

/// The steps of the tutorial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Your callsign (may be left empty).
    Call,
    /// Audio input and the level check.
    Audio,
    /// Mode and where things are.
    Mode,
    /// The three work areas: what each is for and how the program differs in each (T39.8).
    Areas,
    /// How uncertain characters are drawn, with a sample line (T39.9).
    Marks,
    /// The settings panel of the waterfall: its button, the changes that apply at once, the ready sets (T39.24).
    Panel,
    /// RTTY is supported and how to switch it on (T39.53).
    Rtty,
    /// The Learn area: reading by ear with the decoder as the answer key.
    Learn,
}

impl Step {
    /// 1-based number for the title.
    pub fn number(self) -> usize {
        match self {
            Step::Call => 1,
            Step::Audio => 2,
            Step::Mode => 3,
            Step::Areas => 4,
            Step::Marks => 5,
            Step::Panel => 6,
            Step::Rtty => 7,
            Step::Learn => 8,
        }
    }

    fn next(self) -> Option<Step> {
        match self {
            Step::Call => Some(Step::Audio),
            Step::Audio => Some(Step::Mode),
            Step::Mode => Some(Step::Areas),
            Step::Areas => Some(Step::Marks),
            Step::Marks => Some(Step::Panel),
            Step::Panel => Some(Step::Rtty),
            Step::Rtty => Some(Step::Learn),
            Step::Learn => None,
        }
    }

    fn back(self) -> Step {
        match self {
            Step::Call | Step::Audio => Step::Call,
            Step::Mode => Step::Audio,
            Step::Areas => Step::Mode,
            Step::Marks => Step::Areas,
            Step::Panel => Step::Marks,
            Step::Rtty => Step::Panel,
            Step::Learn => Step::Rtty,
        }
    }
}

/// State of the tutorial while it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tutorial {
    /// The step on screen.
    pub step: Step,
    /// The callsign as typed in step 1 (committed on "Next").
    pub call_text: String,
    /// True for the automatic first start; false when shown again on request.
    pub first_run: bool,
    /// How many steps were finished with "Next" (they are already saved).
    pub finished_steps: usize,
    /// The capture that runs was started by the level check of this tutorial (only such a
    /// capture is stopped when the tutorial leaves the audio step or closes).
    pub checking: bool,
    /// The place of the text was empty when the level check began: what it decoded goes away with it (T67.38a).
    pub was_empty: bool,
}

/// Whether leaving the audio step or closing the tutorial stops the capture: only the one the
/// level check started itself (a session the operator started before reopening the tutorial
/// goes on).
pub fn stops_level_check(started_by_check: bool, running: bool, has_capture: bool) -> bool {
    started_by_check && running && has_capture
}

/// The tutorial is shown when there is no settings file yet.
pub fn is_first_run(settings_path: &Path) -> bool {
    !settings_path.exists()
}

impl CwApp {
    /// Opens the tutorial at step 1 (first start, or "show again" in the settings window).
    pub(crate) fn start_tutorial(&mut self) {
        let first_run = self.is_pristine();
        self.tutorial = Some(Tutorial {
            step: Step::Call,
            call_text: self.extra.my_call.clone(),
            first_run,
            finished_steps: 0,
            checking: false,
            was_empty: false,
        });
        self.settings_open = false;
    }

    /// True when no settings file was written yet (the automatic first start).
    fn is_pristine(&self) -> bool {
        !self.settings_path.exists()
    }

    /// "Next" / "Done": commits the step and saves, so a closed window keeps finished steps.
    /// Returns false when the step refuses to finish (an invalid callsign).
    pub(crate) fn tutorial_next(&mut self) -> bool {
        let Some(t) = self.tutorial.clone() else {
            return false;
        };
        if t.step == Step::Call && !t.call_text.trim().is_empty() {
            // skippable: an empty field changes nothing; the rest goes through the same
            // validation as the bar and the settings window
            if !self.save_my_call(&t.call_text) {
                return false;
            }
        }
        if t.step == Step::Audio {
            self.stop_level_check();
        }
        self.save_now();
        match t.step.next() {
            Some(next) => {
                if let Some(cur) = &mut self.tutorial {
                    cur.step = next;
                    cur.finished_steps += 1;
                }
            }
            None => self.tutorial = None,
        }
        true
    }

    /// "Back": to the previous step; nothing is undone.
    pub(crate) fn tutorial_back(&mut self) {
        if let Some(t) = &mut self.tutorial {
            if t.step == Step::Audio {
                self.stop_level_check();
            }
            if let Some(t) = &mut self.tutorial {
                t.step = t.step.back();
            }
        }
    }

    /// "Skip the tutorial": closes it; what was entered in finished steps stays, and the
    /// settings file is written so the tutorial does not come back.
    pub(crate) fn tutorial_skip(&mut self) {
        if self.tutorial.is_some() {
            self.stop_level_check();
            self.tutorial = None;
            self.save_now();
        }
    }

    /// The level check begins with `start` ([`CwApp::start`]; a test has no sound card and gives its own): whether it runs, and whether the place of
    /// the text is empty. The start itself takes an older text away (as every start of a capture), so it is asked after it.
    fn begin_level_check(&mut self, start: impl FnOnce(&mut Self)) {
        start(self);
        let started = self.captures();
        let was_empty = self.state.text_is_empty();
        if let Some(t) = &mut self.tutorial {
            t.checking = started;
            t.was_empty = was_empty;
        }
    }

    /// Stops the microphone started by the level check (no file is playing then, and a session the
    /// operator started goes on). What the check decoded goes too, and only that: the tutorial ends at an empty text, as the program starts.
    fn stop_level_check(&mut self) {
        let by_check = self.tutorial.as_ref().is_some_and(|t| t.checking);
        let was_empty = self.tutorial.as_ref().is_some_and(|t| t.was_empty);
        if let Some(t) = &mut self.tutorial {
            t.checking = false;
        }
        if stops_level_check(by_check, self.captures(), self.captures()) {
            self.end_level_check(was_empty);
        }
    }

    /// Ends the capture of the level check; `was_empty`: nothing was in the place of the text before it.
    fn end_level_check(&mut self, was_empty: bool) {
        self.stop();
        if was_empty {
            self.state.clear_text();
        }
    }

    /// Draws the tutorial while it is open. It is a modal dialog (T39.14): the keyboard focus stays inside it (Tab does
    /// not reach the bar behind it), the bar takes no clicks meanwhile, and Esc skips it as the page does.
    pub(crate) fn tutorial_window(&mut self, ctx: &egui::Context) {
        let Some(step) = self.tutorial.as_ref().map(|t| t.step) else {
            return;
        };
        if self.worker.is_none() && self.making.is_none() {
            // the capture of the level check ended (Stop in the window): it is not this tutorial's any more
            if let Some(t) = &mut self.tutorial {
                t.checking = false;
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.tutorial_skip();
            return;
        }
        let title = fill(
            txt().tut_title,
            &[&step.number().to_string(), &STEPS.to_string()],
        );
        // step 6 marks the button "Waterfall" of the waterfall (T39.26), step 7 the button "RTTY" (S-8): a ring over the backdrop
        let marked = match step {
            Step::Panel => Some(self.wf_panel_button_rect),
            Step::Rtty => Some(self.rtty_button_rect),
            _ => None,
        };
        if let Some(rect) = marked.filter(|r| r.is_positive()) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("tutorial-mark"),
            ));
            painter.rect_stroke(
                rect.expand(4.0),
                6.0,
                egui::Stroke::new(2.5, self.theme.call),
                egui::StrokeKind::Outside,
            );
        }
        // a fixed id (`unique` hashes its source): the focus is kept from one frame to the next
        let modal_id = egui::Id::unique("tutorial-modal");
        // T39.20: the window hangs from the top edge at the same place on every step, and its body has the same
        // height, so "Next" and "Back" do not move from one step to the next
        let area = egui::Modal::default_area(modal_id)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, TUT_TOP));
        egui::Modal::new(modal_id).area(area).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(title);
            ui.separator();
            // a taller body on a taller window (T39.34: steps 4 and 5 were cut at 330 points); the bar is always drawn, so
            // the cut text says that it scrolls
            let body_h =
                (ctx.content_rect().height() * 0.6).clamp(TUT_BODY_HEIGHT, TUT_BODY_MAX_HEIGHT);
            egui::ScrollArea::vertical()
                .min_scrolled_height(body_h)
                .max_height(body_h)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show(ui, |ui| match step {
                    Step::Call => self.tutorial_call(ui),
                    Step::Audio => self.tutorial_audio(ui),
                    Step::Mode => self.tutorial_mode(ui),
                    Step::Areas => self.tutorial_areas(ui),
                    Step::Marks => self.tutorial_marks(ui),
                    Step::Panel => self.tutorial_panel(ui),
                    Step::Rtty => self.tutorial_rtty(ui),
                    Step::Learn => self.tutorial_learn(ui),
                });
            ui.separator();
            self.tutorial_buttons(ui, step);
        });
    }

    fn tutorial_call(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_call_head);
        ui.label(txt().tut_call_text);
        let bad = self
            .tutorial
            .as_ref()
            .is_some_and(|t| crate::mycall_ui::commit_my_call(&t.call_text).is_none());
        if let Some(t) = &mut self.tutorial {
            let colour = if bad {
                self.theme.error
            } else {
                self.theme.text
            };
            ui.horizontal(|ui| {
                ui.label(txt().my_call_label);
                ui.add(
                    egui::TextEdit::singleline(&mut t.call_text)
                        .hint_text(txt().my_call_hint)
                        .desired_width(120.0)
                        .text_color(colour),
                );
            });
        }
        if bad {
            ui.colored_label(self.theme.error, txt().my_call_invalid);
        }
    }

    fn tutorial_audio(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_audio_head);
        ui.label(txt().tut_audio_text);
        let running = self.receiving() || self.starting();
        // the same device list and "Refresh" as the audio tab of the settings window
        self.device_row(ui);
        ui.horizontal(|ui| {
            let checking =
                running && self.captures() && self.tutorial.as_ref().is_some_and(|t| t.checking);
            let caption = if checking {
                txt().tut_check_stop
            } else {
                txt().tut_check
            };
            if ui
                .add_enabled(!running || checking, egui::Button::new(caption))
                .clicked()
            {
                if checking {
                    self.stop_level_check();
                } else {
                    self.begin_level_check(Self::start);
                }
            }
            self.level_meter(ui);
        });
        ui.weak(txt().tut_check_help);
        if let Some(e) = &self.ui_error {
            ui.colored_label(self.theme.error, e);
        }
    }

    fn tutorial_mode(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_mode_head);
        ui.label(txt().tut_mode_text);
        ui.horizontal(|ui| {
            for (mode, label) in [
                (ModeChoice::Single, txt().mode_single),
                (ModeChoice::Multi, txt().mode_multi),
            ] {
                if ui.selectable_label(self.mode == mode, label).clicked() {
                    self.set_mode(mode);
                }
            }
        });
        ui.separator();
        ui.label(txt().tut_where);
    }

    /// Step 4 (T39.8): the three work areas. The buttons switch the area as the top bar and Ctrl+1/2/3 do.
    fn tutorial_areas(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_areas_head);
        ui.label(txt().tut_areas_text);
        let current = self.extra.workspace_kind();
        ui.horizontal(|ui| {
            for (area, label) in [
                (Workspace::Ragchew, txt().ws_ragchew),
                (Workspace::Contest, txt().ws_contest),
                (Workspace::Dx, txt().ws_dx),
            ] {
                if ui.selectable_label(current == area, label).clicked() {
                    self.switch_workspace(area);
                }
            }
        });
        ui.separator();
        // each paragraph starts with its bold lead-in; the paragraph of the work area on screen is framed (T39.20)
        for (area, text) in [
            (Workspace::Ragchew, txt().tut_area_ragchew),
            (Workspace::Contest, txt().tut_area_contest),
            (Workspace::Dx, txt().tut_area_dx),
        ] {
            // the outer margin keeps the frame's edge inside the scrolled body (it was clipped at the sides)
            let mut frame = egui::Frame::new()
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(6, 4))
                .outer_margin(egui::Margin::symmetric(2, 0));
            if current == area {
                frame = frame
                    .fill(self.theme.bg_widget)
                    .stroke(egui::Stroke::new(1.5, self.theme.call));
            }
            frame.show(ui, |ui| {
                let (lead, rest) = lead_in(text);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // the lead-in in the call colour and strong: egui has no bold face in the bundled fonts
                    ui.label(egui::RichText::new(lead).strong().color(self.theme.call));
                    ui.label(rest);
                });
            });
            ui.add_space(2.0);
        }
    }

    /// Step 5 (T39.9): how the uncertain characters look, with one sample line that shows every mark.
    fn tutorial_marks(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_marks_head);
        ui.label(txt().tut_marks_text);
        ui.add_space(4.0);
        ui.label(marks_example(&self.theme, 18.0));
        ui.label(txt().tut_marks_example);
        ui.separator();
        ui.label(txt().tut_marks_grey);
        ui.label(txt().tut_marks_q);
        ui.label(txt().tut_marks_orange);
        ui.label(txt().tut_marks_purple);
        ui.label(txt().tut_marks_noise);
    }

    /// Step 6 (T39.24): the settings panel of the waterfall, and what it does: the button, the changes at once, the sets.
    fn tutorial_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_panel_head);
        ui.label(txt().tut_panel_where);
        ui.separator();
        ui.label(txt().tut_panel_now);
        ui.label(txt().tut_panel_presets);
        ui.separator();
        ui.label(txt().tut_panel_esc);
        ui.separator();
        // T39.21: the program's information is only in Settings, so the last step says where it is
        ui.label(txt().tut_about);
    }

    /// Step 7 (T39.53): RTTY is supported; the RTTY button of the bar and Ctrl+Y switch it on.
    fn tutorial_rtty(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_rtty_head);
        ui.label(txt().tut_rtty_text);
    }

    /// Step 8: the Learn area (Ctrl+4): what it is for and how to start.
    fn tutorial_learn(&mut self, ui: &mut egui::Ui) {
        ui.heading(txt().tut_learn_head);
        ui.label(txt().tut_learn_text);
        ui.add_space(6.0);
        if self.connecting() {
            ui.label(txt().sdr_opening);
        } else if let Some(name) = self.loading() {
            ui.label(fill(txt().file_loading_text, &[&name]));
        } else {
            ui.strong(txt().tut_begin_text);
        }
    }

    fn tutorial_buttons(&mut self, ui: &mut egui::Ui, step: Step) {
        ui.horizontal(|ui| {
            if ui
                .button(txt().tut_skip)
                .on_hover_text(txt().tut_skip_tip)
                .clicked()
            {
                self.tutorial_skip();
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let caption = if step.next().is_some() {
                    txt().tut_next
                } else {
                    txt().tut_done
                };
                if ui.button(caption).clicked() {
                    self.tutorial_next();
                }
                if step != Step::Call && ui.button(txt().tut_back).clicked() {
                    self.tutorial_back();
                }
            });
        });
    }
}

/// The sample line of step 5: one character of each mark, drawn with the colours, underlines and the raised
/// runner-up of the text window (the same colours as `textpanel::span_color` and `layout_job`; the text is made up,
/// `tut_marks_example` says so). Reads: `9` grey (below the grey threshold), `A` orange (changed by the context),
/// `B` purple with a raised `8` (a runner-up reading), `?` unreadable (in the text colour, so it stays visible), `…` faint (the second opinion
/// took away what nobody had sent).
pub fn marks_example(theme: &Theme, size: f32) -> egui::text::LayoutJob {
    use egui::{Align, FontId, Stroke, TextFormat};
    let font = FontId::monospace(size);
    let plain = |color, underline| TextFormat {
        font_id: font.clone(),
        color,
        underline,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append("CQ DE SP", 0.0, plain(theme.text, Stroke::NONE));
    job.append("9", 0.0, plain(theme.text_dim, Stroke::NONE));
    job.append("A", 0.0, plain(theme.text, Stroke::new(1.5, theme.warn)));
    // a plain space between the two underlined letters: their lines do not join into one (T39.20)
    job.append(" ", 0.0, plain(theme.text, Stroke::NONE));
    job.append("B", 0.0, plain(theme.text, Stroke::new(1.0, theme.alt)));
    job.append(
        "8",
        0.0,
        TextFormat {
            font_id: FontId::monospace(size * SUP_SCALE),
            color: theme.alt,
            valign: Align::TOP,
            ..Default::default()
        },
    );
    job.append("C", 0.0, plain(theme.text, Stroke::NONE));
    // the unreadable character in the full text colour: dimmed, it vanished on the dark grounds (T39.20)
    job.append("?", 0.0, plain(theme.text, Stroke::NONE));
    let gone = format!(" {}", crate::revision::GONE_SIGN);
    job.append(&gone, 0.0, plain(theme.text_faint, Stroke::NONE));
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T39.14: the Tab key stays in the tutorial: a button of the bar behind it never gets the keyboard focus, and
    /// Esc skips the tutorial.
    #[test]
    fn the_keyboard_focus_stays_in_the_tutorial_and_esc_skips_it() {
        let mut app = fresh("focus");
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let tab = |pressed: bool| egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let bar_id = std::cell::Cell::new(None::<egui::Id>);
        let frame = |app: &mut CwApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                bar_id.set(Some(ui.button("bar behind the tutorial").id));
                app.tutorial_window(ui.ctx());
            });
            out.textures_delta.clear();
        };
        // a few frames for the widgets to register, then Tab many times
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        for _ in 0..12 {
            frame(&mut app, vec![tab(true)]);
            frame(&mut app, vec![tab(false)]);
            let focused = ctx.memory(|m| m.focused());
            assert_ne!(
                focused,
                bar_id.get(),
                "Tab reached the bar behind the tutorial"
            );
        }
        assert!(app.tutorial.is_some(), "Tab does not close the tutorial");
        // Esc skips it, as the page does
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.tutorial.is_none(), "Esc skips the tutorial");
    }

    #[test]
    fn the_steps_follow_each_other_and_go_back_one_at_a_time() {
        let mut step = Step::Call;
        let mut numbers = vec![step.number()];
        while let Some(next) = step.next() {
            assert_eq!(next.back(), step, "back undoes next");
            step = next;
            numbers.push(step.number());
        }
        assert_eq!(numbers, (1..=STEPS).collect::<Vec<_>>());
        assert_eq!(step, Step::Learn);
    }

    /// T39.20: the lead-in is the first sentence of the work area, in every language (the page splits the same way).
    #[test]
    fn the_lead_in_of_a_work_area_is_its_first_sentence() {
        assert_eq!(
            lead_in("Ragchew is a conversation. The context uses."),
            ("Ragchew is a conversation.", "The context uses.")
        );
        assert_eq!(
            lead_in("DXは遠征局用です。その局"),
            ("DXは遠征局用です。", "その局")
        );
        assert_eq!(lead_in("no full stop here"), ("", "no full stop here"));
        for lang in crate::strings::Lang::ALL {
            let s = lang.strings();
            for text in [s.tut_area_ragchew, s.tut_area_contest, s.tut_area_dx] {
                let (lead, rest) = lead_in(text);
                assert!(
                    lead.ends_with(['.', '。']),
                    "{}: no lead-in in {text:?}",
                    lang.code()
                );
                assert!(
                    !rest.is_empty(),
                    "{}: nothing after the lead-in",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn only_the_capture_of_the_level_check_is_stopped() {
        assert!(stops_level_check(true, true, true));
        // a session the operator started before reopening the tutorial goes on
        assert!(!stops_level_check(false, true, true));
        assert!(!stops_level_check(true, false, false));
        assert!(
            !stops_level_check(true, true, false),
            "a file is not stopped"
        );
    }
    use crate::settings::Settings;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-app-{}-tut-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        d
    }

    fn fresh(name: &str) -> CwApp {
        let mut app = CwApp::with_settings(Settings::default(), dir(name).join("settings.json"));
        app.start_tutorial();
        app
    }

    /// T67.38a (finding 4): the text of the level check goes with it; a text that was there before the check stays.
    #[test]
    fn the_text_of_the_level_check_is_cleared_and_an_older_text_stays() {
        use cw_engine::{EngineEvent, Worker};
        for was_empty in [true, false] {
            let mut app = fresh("check-text");
            app.tutorial_next();
            let mut cfg = Settings::default().to_engine_config(8000);
            cfg.decoder = cw_engine::DecoderKind::Classic;
            let quiet = crate::demo::DemoSource::with_rate(vec![0.0; 800], 1.0, 8000);
            app.worker = Some(Worker::spawn(cfg, Box::new(quiet)).unwrap().0);
            app.state.apply(EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 600.0,
                time_s: 0.0,
            });
            let letter = cw_core::token::encode("E").unwrap()[0];
            app.state.apply(EngineEvent::Char {
                channel: 0,
                ch: cw_core::decoder::DecodedChar::new(letter, 1.0, 1.0),
            });
            assert!(!app.state.text_is_empty());
            app.end_level_check(was_empty);
            assert_eq!(app.state.text_is_empty(), was_empty);
            assert!(app.worker.is_none());
        }
    }

    /// An older text went with the start of the check: what is there at the end is of the check alone and goes too.
    #[test]
    fn a_level_check_over_an_older_text_leaves_nothing_behind() {
        use cw_engine::EngineEvent;
        let mut app = fresh("check-older");
        let write = |app: &mut CwApp| {
            app.state.apply(EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 600.0,
                time_s: 0.0,
            });
            let letter = cw_core::token::encode("E").unwrap()[0];
            app.state.apply(EngineEvent::Char {
                channel: 0,
                ch: cw_core::decoder::DecodedChar::new(letter, 1.0, 1.0),
            });
            assert!(!app.state.text_is_empty());
        };
        write(&mut app);
        app.begin_level_check(|app| app.state = app.fresh_state()); // what `start` does with the older text
        assert!(app.tutorial.as_ref().is_some_and(|t| t.was_empty));
        write(&mut app);
        let was_empty = app.tutorial.as_ref().is_some_and(|t| t.was_empty);
        app.end_level_check(was_empty);
        assert!(app.state.text_is_empty());
    }

    #[test]
    fn it_is_shown_only_without_a_settings_file() {
        let d = dir("first-run");
        let path = d.join("settings.json");
        assert!(is_first_run(&path));
        std::fs::create_dir_all(&d).unwrap();
        Settings::default().save(&path).unwrap();
        assert!(!is_first_run(&path));
    }

    #[test]
    fn the_callsign_lands_in_the_settings_like_in_the_bar() {
        let mut app = fresh("call");
        assert!(app.tutorial.as_ref().is_some_and(|t| t.first_run));
        if let Some(t) = &mut app.tutorial {
            t.call_text = " sp9xyz ".into();
        }
        assert!(app.tutorial_next());
        assert_eq!(app.extra.my_call, "SP9XYZ");
        assert_eq!(
            Settings::load_checked(&app.settings_path).0.my_call,
            "SP9XYZ",
            "saved at the end of the step"
        );
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Audio));
    }

    #[test]
    fn an_invalid_callsign_keeps_the_step_and_saves_nothing() {
        let mut app = fresh("bad-call");
        if let Some(t) = &mut app.tutorial {
            t.call_text = "SP9 XYZ".into();
        }
        assert!(!app.tutorial_next());
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Call));
        assert_eq!(app.extra.my_call, "");
        assert!(!app.settings_path.exists());
    }

    #[test]
    fn an_empty_callsign_is_a_skipped_step() {
        let mut app = fresh("empty-call");
        assert!(app.tutorial_next());
        assert_eq!(app.extra.my_call, "");
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Audio));
    }

    #[test]
    fn the_mode_goes_through_set_mode_and_finishing_saves_it() {
        let mut app = fresh("mode");
        assert!(app.tutorial_next());
        assert!(app.tutorial_next());
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Mode));
        app.set_mode(ModeChoice::Multi);
        assert!(app.tutorial_next(), "Next: the work areas");
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Areas));
        assert_eq!(Settings::load_checked(&app.settings_path).0.mode, "multi");
        assert!(app.tutorial_next());
        assert!(
            app.tutorial_next(),
            "the marks, then the panel of the waterfall"
        );
        assert!(
            app.tutorial_next(),
            "the panel of the waterfall, then the RTTY step"
        );
        assert!(app.tutorial_next(), "the RTTY step, then the Learn step");
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Learn));
        assert!(app.tutorial_next(), "Done");
        assert!(app.tutorial.is_none());
        assert!(!is_first_run(&app.settings_path));
    }

    #[test]
    fn skipping_writes_the_file_and_keeps_finished_steps() {
        let mut app = fresh("skip");
        if let Some(t) = &mut app.tutorial {
            t.call_text = "DL1ABC".into();
        }
        assert!(app.tutorial_next());
        app.tutorial_skip();
        assert!(app.tutorial.is_none());
        let saved = Settings::load_checked(&app.settings_path).0;
        assert_eq!(saved.my_call, "DL1ABC");
        assert!(!is_first_run(&app.settings_path));
    }

    #[test]
    fn skipping_at_once_writes_the_file_so_it_does_not_return() {
        let mut app = fresh("skip-first");
        app.tutorial_skip();
        assert!(app.settings_path.exists());
    }

    #[test]
    fn closing_in_the_middle_keeps_finished_steps_and_closing_at_once_keeps_nothing() {
        use eframe::App;
        let mut app = fresh("close");
        app.on_exit();
        assert!(
            !app.settings_path.exists(),
            "closed before a step was finished: the tutorial comes back"
        );
        let mut app = fresh("close-mid");
        if let Some(t) = &mut app.tutorial {
            t.call_text = "SP9XYZ".into();
        }
        assert!(app.tutorial_next());
        app.on_exit();
        assert_eq!(
            Settings::load_checked(&app.settings_path).0.my_call,
            "SP9XYZ"
        );
    }

    #[test]
    fn the_file_is_not_written_by_the_autosave_during_the_first_run() {
        let mut app = fresh("autosave");
        app.freq_hz = 700.0;
        app.save_if_changed();
        assert!(!app.settings_path.exists());
    }

    #[test]
    fn show_again_restarts_at_step_one_and_does_not_block_saving() {
        let mut app = fresh("again");
        app.tutorial_skip();
        assert!(app.settings_path.exists());
        app.start_tutorial();
        let t = app.tutorial.clone().unwrap();
        assert_eq!(t.step, Step::Call);
        assert!(!t.first_run, "a repeat is not a first run");
        app.freq_hz = 650.0;
        app.save_if_changed();
        assert!((Settings::load_checked(&app.settings_path).0.target_hz - 650.0).abs() < 1e-9);
    }

    #[test]
    fn back_goes_one_step_and_stays_at_the_first() {
        let mut app = fresh("back");
        assert!(app.tutorial_next());
        app.tutorial_back();
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Call));
        app.tutorial_back();
        assert_eq!(app.tutorial.as_ref().map(|t| t.step), Some(Step::Call));
    }
}
