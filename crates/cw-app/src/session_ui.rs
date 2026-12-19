//! The windows of the session (T15.20): the box for the real text of a bad place and the
//! "marked" note in the status bar.

use crate::app::CwApp;
use crate::strings::s as txt;
use std::time::Duration;

/// "Marked" stays in the status bar this long.
pub const MARK_NOTICE_SHOWN: Duration = Duration::from_millis(3000);

/// The window of Ctrl+Shift+B while it is open (T62.1, T59.2).
#[derive(Debug, Clone, PartialEq)]
pub struct MarkWindow {
    /// What was typed so far.
    pub text: String,
    /// The stream time at which the window was opened: the mark goes there, not to the time of saving, so that the 15 s of a bad
    /// place cover what the typed text is about (T59.2).
    pub opened_at: f64,
    /// The control that had the keyboard focus when the window opened; it gets the focus back when the window closes (T61.2).
    pub return_focus: Option<egui::Id>,
    /// The text field takes the focus once, in the first frame (not in every frame, which kept Tab and Enter from reaching "Save").
    pub fresh: bool,
}

impl MarkWindow {
    /// A window opened now: `opened_at` is the stream time of the moment, `return_focus` the control that had the focus.
    pub fn new(opened_at: f64, return_focus: Option<egui::Id>) -> Self {
        Self {
            text: String::new(),
            opened_at,
            return_focus,
            fresh: true,
        }
    }
}

impl CwApp {
    /// Opens the window of Ctrl+Shift+B at the present moment (a second press keeps the open window as it is).
    pub(crate) fn open_mark_window(&mut self, ctx: &egui::Context) {
        if self.mark_window.is_none() {
            let focus = ctx.memory(|m| m.focused());
            self.mark_window = Some(MarkWindow::new(self.state.stream_time_s, focus));
        }
    }

    /// The small modal window of Ctrl+Shift+B: what was really sent. Enter in the field or "Save" saves (the mark is put at the
    /// time the window was opened, and the text goes to the session log); Esc, the cross and a click outside drop it. Tab stays in
    /// the window (egui's modal layer) and the focus goes back to where it was when the window closes.
    pub(crate) fn mark_window_ui(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.mark_window.take() else {
            return;
        };
        let mut save = false;
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let modal = egui::Modal::new(egui::Id::unique("mark-modal")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.horizontal(|ui| {
                ui.heading(txt().mark_title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if ui
                        .button("\u{2715}")
                        .on_hover_text(txt().settings_close)
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            ui.label(txt().mark_prompt);
            let r = ui.add(
                egui::TextEdit::singleline(&mut w.text)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            if w.fresh {
                r.request_focus();
                w.fresh = false;
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button(txt().mark_ok).clicked() || enter {
                save = true;
            }
        });
        if modal.backdrop_response.clicked() {
            close = true;
        }
        if save {
            let at = w.opened_at;
            self.mark_bad_at(w.text.trim(), at);
        }
        if save || close {
            // egui keeps the modal layer for one more frame, and the widgets behind it do not take the focus then: two frames later
            self.focus_restore = w.return_focus.map(|id| (id, 2));
        } else {
            self.mark_window = Some(w);
        }
    }

    /// The "marked" note for the status bar, while it is current.
    pub(crate) fn mark_notice_text(&self) -> Option<&'static str> {
        self.mark_notice
            .filter(|(_, t)| t.elapsed() < MARK_NOTICE_SHOWN)
            .map(|(logged, _)| {
                if logged {
                    txt().marked
                } else {
                    txt().marked_no_log
                }
            })
    }
}
