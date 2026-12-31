//! The ordinary waterfall stopped and moved back in time while the decoder goes on (FUNC8.5). There are two pictures: the live one takes
//! rows as always, the stopped one is a copy that stands. Drawing, the letters, the zoom and the selection work on the one that is seen
//! ([`CwApp::seen_history`]). While the live one is seen there is no second picture.

use std::time::Instant;

use crate::app::CwApp;
use crate::settings::ModeChoice;
use crate::state::AppState;
use crate::strings::{fill, s as txt};
use crate::waterfall::WfHistory;

/// The least height of the picture under the banner of an alarm, points, for the mark to move there.
const MARK_UNDER_BANNER: f32 = 60.0;

/// The part of the shown columns that one press of "Earlier" or "Later" moves.
const STEP_PART: f64 = 0.5;
/// A held button repeats: first after this long, s, then every [`REPEAT_S`].
const REPEAT_AFTER_S: f64 = 0.4;
/// The time between two steps of a held button, s.
const REPEAT_S: f64 = 0.15;
/// A picture narrower than this, points, has only the pause sign and the age in its mark.
const NARROW_MARK: f32 = 420.0;
/// A word that began this long before the left edge of a stopped picture may still reach into it, s.
const HOLD_MARGIN_S: f64 = 10.0;
/// The seconds of one decoder row.
const ROW_S: f64 = crate::waterfall::COLUMN_S;

/// A button of the stopped picture that is held down.
#[derive(Clone, Copy)]
pub(crate) struct Hold {
    /// "Earlier", else "Later".
    older: bool,
    /// When the next step is due, seconds of the clock of the window.
    next_s: f64,
    /// The pointer has left the button or the end is reached: nothing more until the release.
    over: bool,
}

/// The stopped picture.
pub struct Past {
    /// Its columns.
    pub history: WfHistory,
    /// Counts what changed in it, for the texture.
    pub made: u64,
    /// The number of the newest sound row of its newest column.
    row: u64,
    /// The stream time at which its newest column ends, when that column belongs to one: a word that begins later is not on it.
    ends_s: Option<f64>,
}

impl Past {
    /// The number of the newest sound row of the newest column of the stopped picture.
    pub(crate) fn row(&self) -> u64 {
        self.row
    }
}

impl AppState {
    /// The picture that is seen: the stopped one, else the live one.
    pub fn seen_history(&self) -> &WfHistory {
        self.past.as_deref().map_or(&self.waterfall, |p| &p.history)
    }

    /// The stream time at the newest edge of the stopped picture; `None` while the live one is seen.
    pub(crate) fn past_ends_s(&self) -> Option<f64> {
        let past = self.past.as_ref()?;
        Some(past.ends_s.unwrap_or(f64::INFINITY))
    }
}

impl CwApp {
    /// The picture that is seen (FUNC8.5).
    pub(crate) fn seen_history(&self) -> &WfHistory {
        self.state.seen_history()
    }

    /// The number of the newest column of the stopped picture; `None` while the live one is seen.
    pub(crate) fn past_end(&self) -> Option<u64> {
        self.state.past.as_ref().map(|p| p.history.version())
    }

    /// The oldest column that a stopped picture may end with now; `None` while less than a picture can be made.
    fn oldest_end(&self) -> Option<u64> {
        let zoomed = &self.state.zoomed;
        self.state
            .waterfall
            .oldest_end(self.columns_across(), |no, rows| zoomed.kept(no, rows))
    }

    /// Shows the stopped picture that ends with the column `end`.
    fn back_show(&mut self, end: u64) {
        if self.past_end() == Some(end) {
            return;
        }
        let Some(row) = self.state.waterfall.row_of(end) else {
            return;
        };
        let before = self.state.past.as_deref();
        let history = self
            .state
            .waterfall
            .stopped_at(end, before.map(|p| &p.history));
        let made = before.map_or(0, |p| p.made) + 1;
        let ends_s = self.state.waterfall.ends_s(end);
        // the words of this picture are not forgotten while it stands
        let held = history
            .begins_s()
            .zip(ends_s)
            .map(|(from, to)| (from - HOLD_MARGIN_S, to));
        self.state.letters.hold(held);
        self.state.past = Some(Box::new(Past {
            history,
            made,
            row,
            ends_s,
        }));
    }

    /// The picture stops as it is.
    pub(crate) fn back_stop(&mut self) {
        let now = self.state.waterfall.version();
        if self.state.past.is_none() && now > 0 {
            self.back_show(now);
        }
    }

    /// The live picture again.
    pub(crate) fn back_live(&mut self) {
        if self.state.past.take().is_some() {
            self.state.zoomed.forget_plain();
            self.state.letters.hold(None);
        }
        self.wf_view.time_drag = None;
        self.wf_view.hold = None;
    }

    /// What the button "Earlier" (`older`) or "Later" does in this frame: a step when it is pressed, and more while it is held: after
    /// [`REPEAT_AFTER_S`] and then every [`REPEAT_S`], never before the picture of the step before is whole, until it is released, the pointer
    /// leaves it or it goes out (`on`).
    fn back_held(&mut self, ui: &egui::Ui, resp: &egui::Response, older: bool, on: bool) {
        let by = if older { 1 } else { -1 };
        let now = ui.input(|i| i.time);
        let key = resp.has_focus()
            && ui.input(|i| i.key_down(egui::Key::Enter) || i.key_down(egui::Key::Space));
        let down = key || resp.is_pointer_button_down_on();
        let over = key || resp.contains_pointer();
        match self.wf_view.hold {
            Some(mut hold) if hold.older == older => {
                if !down {
                    self.wf_view.hold = None;
                    return;
                }
                hold.over |= !over || !on;
                let whole = self.state.past.as_ref().is_some_and(|p| p.history.whole());
                let due = !hold.over && now >= hold.next_s && whole;
                if due {
                    hold.next_s = now + REPEAT_S;
                }
                self.wf_view.hold = Some(hold);
                if !hold.over {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(
                            (hold.next_s - now).max(0.01),
                        ));
                }
                if due {
                    self.back_step(by);
                }
            }
            _ if down && over && on => {
                self.wf_view.hold = Some(Hold {
                    older,
                    next_s: now + REPEAT_AFTER_S,
                    over: false,
                });
                ui.ctx().request_repaint();
                self.back_step(by);
            }
            // (a press and a release in one frame, or a screen reader)
            _ if !down && on && resp.clicked() => self.back_step(by),
            _ => {}
        }
    }

    /// `Shift` with an arrow: a step earlier (`by` 1; the live picture stops first) or later (-1; nothing on the live one). Not while another widget
    /// than the buttons of the picture has the keyboard. A held key goes on as a held button: after [`REPEAT_AFTER_S`], then every [`REPEAT_S`],
    /// never before the picture of the step before is whole.
    pub(crate) fn back_key(&mut self, ctx: &egui::Context, by: i64) {
        if ctx
            .memory(|m| m.focused())
            .is_some_and(|id| !self.wf_view.back_ids.contains(&id))
        {
            return;
        }
        let (now, repeat) = ctx.input(|i| {
            let held = |e: &egui::Event| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::ArrowUp | egui::Key::ArrowDown,
                        pressed: true,
                        repeat: true,
                        ..
                    }
                )
            };
            (i.time, i.events.iter().any(held))
        });
        let whole = self.state.past.as_ref().is_none_or(|p| p.history.whole());
        if repeat && (now < self.wf_view.key_next_s || !whole) {
            return;
        }
        self.wf_view.key_next_s = now + if repeat { REPEAT_S } else { REPEAT_AFTER_S };
        if self.state.past.is_none() {
            if by < 0 {
                return;
            }
            self.back_stop();
        }
        self.back_step(by);
    }

    /// `T` and the pause button: stop, or live again.
    pub(crate) fn back_toggle(&mut self) {
        if self.state.past.is_some() {
            self.back_live();
        } else {
            self.back_stop();
        }
    }

    /// Moves the picture that ends with the column `from` by `older` columns back in time (forward when negative). Never past the oldest
    /// column that leaves it full; a move forward that reaches the newest column is the live picture again, and one in the live picture
    /// does nothing.
    pub(crate) fn back_from(&mut self, from: u64, older: i64) {
        let now = self.state.waterfall.version();
        let shown = self.past_end();
        let mut wanted = from.saturating_add_signed(older.saturating_neg());
        // a move forward goes on to what can still be made: after a long stand the sound of what is shown is gone
        if older < 0 && shown.is_some() {
            wanted = wanted.max(self.oldest_end().unwrap_or(now));
        }
        if wanted >= now {
            // the live picture is where a move forward ends; a press that only stops keeps the picture
            if older < 0 {
                self.back_live();
            }
            return;
        }
        // older than what can be made: as far as it goes, and never a jump forward from where the picture stands
        let oldest = self.oldest_end().unwrap_or(now);
        let floor = oldest.min(shown.unwrap_or(now));
        let end = wanted.max(floor).min(now);
        if end < now || shown.is_some() {
            self.back_show(end);
        }
    }

    /// The columns of one press of "Earlier" or "Later": half of those that are shown.
    pub(crate) fn step_columns(&self) -> i64 {
        (STEP_PART * self.columns_across() as f64).round() as i64
    }

    /// The time of one press, whole seconds: what the buttons say.
    pub(crate) fn step_s(&self) -> u64 {
        (self.step_columns() as f64 * self.seen_history().column_s()).round() as u64
    }

    /// "Earlier" (`1`) or "Later" (`-1`): half of what is shown.
    pub(crate) fn back_step(&mut self, older: i64) {
        let by = self.step_columns();
        let from = self.past_end().unwrap_or(self.state.waterfall.version());
        self.back_from(from, older * by);
    }

    /// A drag along time: at its `start` the column it starts from is kept; `older` is how far the pointer has gone from there, in
    /// pictures, positive towards the past.
    pub(crate) fn back_drag(&mut self, start: bool, older: f64) {
        if start {
            let from = self.past_end().unwrap_or(self.state.waterfall.version());
            self.wf_view.time_drag = Some(from);
            self.wf_view.drag_began_live = self.state.past.is_none();
        }
        let Some(mut from) = self.wf_view.time_drag else {
            return;
        };
        let columns = (older * self.columns_across() as f64).round() as i64;
        // The live picture runs on during a drag, so one that began on it is counted from the live picture: it stops the picture only
        // at one column into the past or more, and short of that the picture that it had stopped runs again.
        if self.wf_view.drag_began_live && columns <= 0 {
            self.back_live();
        } else {
            if self.state.past.is_none() {
                from = self.state.waterfall.version();
            }
            self.back_from(from, columns);
        }
        // (a drag that has reached the live picture goes on: it may turn back)
        self.wf_view.time_drag = Some(from);
    }

    /// Makes the columns of the stopped picture that are missing until `deadline`; true while some are.
    pub(crate) fn follow_back(&mut self, deadline: Instant) -> bool {
        let live = &self.state.waterfall;
        // the live picture was replaced (another axis): the stopped one belongs to the old one
        let gone = self.state.past.as_ref().is_some_and(|p| {
            let end = p.history.version();
            end > live.version() || live.row_of(end).is_some_and(|row| row != p.row)
        });
        if gone {
            self.back_live();
        }
        let state = &mut self.state;
        let Some(past) = state.past.as_deref_mut() else {
            return false;
        };
        let zoomed = &mut state.zoomed;
        let mut tried = false;
        let missing = past.history.make(
            |no, rows, out| {
                tried = true;
                zoomed.plain(no, rows, out)
            },
            || Instant::now() >= deadline,
        );
        past.made += u64::from(tried);
        missing
    }

    /// The tone whose line stays on a stopped picture, Hz: the station that is heard or the tuning; none in RTTY (its pair has its own
    /// lines) and while every signal is decoded.
    pub(crate) fn past_target(&self) -> Option<f64> {
        // (the radio was elsewhere then: the tone that is heard now is not at this place of the picture)
        (!self.extra.rtty_enabled && self.mode == ModeChoice::Single && self.dial_moved().is_none())
            .then(|| self.heard_channel().map_or(self.tuned_hz(), |(_, hz)| hz))
    }

    /// The stream time at the newest edge of the picture that is seen, when the newest sound is at `head_s`.
    pub(crate) fn seen_head_s(&self, head_s: f64) -> f64 {
        head_s - self.past_age_s().unwrap_or(0.0)
    }

    /// Once a frame: where there is no ordinary waterfall to stand still (a band, an IQ file, the small bar) the live one is back.
    pub(crate) fn back_follows(&mut self) {
        if self.band_shown()
            || self.wide_view_shown()
            || self.iq_panel_shown()
            || self.window_mode == crate::compact::WindowMode::Compact
        {
            self.back_live();
        }
    }

    /// The age of the stopped picture, s: how long ago its newest column ended.
    pub(crate) fn past_age_s(&self) -> Option<f64> {
        let past = self.state.past.as_ref()?;
        let live = &self.state.waterfall;
        let newest = live.row_of(live.version())?;
        Some(newest.saturating_sub(past.row) as f64 * ROW_S)
    }

    /// The age that is told of the stopped picture, s: that of [`CwApp::past_age_s`], which is a place in the sound, plus the time that the receiver
    /// was away since the newest edge of the picture, an outage that goes on included: the sound stands still then.
    pub(crate) fn past_told_s(&self) -> Option<f64> {
        let age = self.past_age_s()?;
        let now = self.state.stream_time_s;
        let end = self.state.past.as_ref()?.ends_s.unwrap_or(now - age);
        Some(age + self.ages().more(end, now))
    }

    /// Whether the run whose picture stands is over: nothing is decoded any more.
    fn still(&self) -> bool {
        self.wf_view.run_over && self.worker.is_none()
    }

    /// The buttons of the bar under the picture: the pause sign while the picture goes on; "Earlier", "Later" and "Live" while it stands.
    pub(crate) fn back_buttons(&mut self, ui: &mut egui::Ui) {
        if self.state.past.is_none() {
            let resp = pause_button(ui, txt().wf_back_pause);
            self.wf_view.back_button = Some(resp.id);
            self.wf_view.back_ids = vec![resp.id];
            if std::mem::take(&mut self.wf_view.focus_pause) {
                resp.request_focus();
            }
            if resp.clicked() && !key_repeats(ui) {
                self.back_stop();
                // the focus goes with the button that takes its place
                self.wf_view.focus_live = resp.has_focus();
            }
            return;
        }
        self.wf_view.back_ids.clear();
        // "Live" stands where the pause button was, then the two steps: stopping and running are one place
        let live = egui::Button::new(egui::RichText::new(txt().wf_back_live).strong())
            .stroke(egui::Stroke::new(1.5, self.theme.warn));
        let resp = ui.add(live);
        self.wf_view.back_ids.push(resp.id);
        if std::mem::take(&mut self.wf_view.focus_live) {
            resp.request_focus();
        }
        if resp.clicked() && !key_repeats(ui) {
            self.back_live();
            self.wf_view.focus_pause = resp.has_focus();
            return;
        }
        // at the oldest column that can be made the button goes out; it keeps the focus, as − and +
        let further = self
            .oldest_end()
            .is_some_and(|oldest| self.past_end().is_some_and(|end| oldest < end));
        let secs = self.step_s();
        let resp = step_button(
            ui,
            &format!("\u{2212}{secs} s"),
            txt().wf_back_older,
            further,
        );
        self.wf_view.back_button = Some(resp.id);
        self.wf_view.back_ids.push(resp.id);
        self.back_held(ui, &resp, true, further);
        let resp = step_button(ui, &format!("+{secs} s"), txt().wf_back_newer, true);
        self.wf_view.back_ids.push(resp.id);
        self.back_held(ui, &resp, false, true);
        // "Later" has reached the live picture: the focus goes to the pause button, which a key still held does not press
        if self.state.past.is_none() && resp.has_focus() {
            self.wf_view.focus_pause = true;
        }
    }

    /// The mark of a stopped picture: a frame of the warning colour round `rect` and a plate with its age at the corner of the newest
    /// edge (the top right in both directions). On a narrow picture the plate has only the pause sign and the age; the whole sentence
    /// is its tooltip and what a screen reader hears of it.
    pub(crate) fn paint_past_mark(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
    ) {
        let Some(age) = self.past_told_s() else {
            return;
        };
        let warn = self.theme.warn;
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(2.0, warn),
            egui::StrokeKind::Inside,
        );
        // without a decoder that runs the age would not grow: the mark only says that the picture stands
        let still = self.still();
        let mark = if still {
            txt().wf_back_still.to_string()
        } else {
            fill(txt().wf_back_mark, &[&clock(age)])
        };
        // where the radio was then, when it has moved since
        let then = self.dial_moved().map(|(then, _)| {
            fill(
                txt().wf_back_then,
                &[&crate::rig::khz_text(then.state.freq_hz)],
            )
        });
        let sentence = match &then {
            Some(then) => format!("{mark} \u{b7} {then}"),
            None => mark.clone(),
        };
        let narrow = rect.width() < NARROW_MARK;
        let font = egui::FontId::proportional(12.0);
        let lay = |text: String| painter.layout_no_wrap(text, font.clone(), self.theme.bg_window);
        // on a narrow picture the pause sign and the age, or the pause sign alone
        let short = if still { String::new() } else { clock(age) };
        let mut galley = lay(if narrow { short } else { sentence.clone() });
        // the frequency stays out of a mark that would not fit with it: the axis shows it
        let left_out = !narrow && then.is_some() && galley.size().x + 14.0 > rect.width();
        if left_out {
            galley = lay(mark);
        }
        let sign = if narrow { 14.0 } else { 0.0 };
        let size = galley.size() + egui::vec2(10.0 + sign, 4.0);
        // under the banner of an alarm, when enough of the picture is left there
        let top = self
            .banner_bottom
            .filter(|y| rect.bottom() - y >= MARK_UNDER_BANNER)
            .map_or(rect.top(), |y| y.max(rect.top()));
        let at = egui::pos2(rect.right() - size.x - 2.0, top + 2.0);
        let plate = egui::Rect::from_min_size(at.max(rect.min), size);
        let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        clipped.rect_filled(plate, 3.0, warn);
        if narrow {
            let c = egui::pos2(plate.left() + 10.0, plate.center().y);
            pause_sign(&clipped, c, self.theme.bg_window);
        }
        clipped.galley(
            plate.min + egui::vec2(5.0 + sign, 2.0),
            galley,
            self.theme.bg_window,
        );
        if narrow || left_out {
            let resp = ui.interact(
                plate,
                ui.scope_id().with("wf-back-mark"),
                egui::Sense::hover(),
            );
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &sentence));
            resp.on_hover_text(sentence);
        }
    }

    /// Tells the screen reader once that the picture stands, and once that it goes on again.
    pub(crate) fn back_tell_reader(&mut self, ui: &mut egui::Ui) {
        let stopped = self.state.past.is_some();
        self.wf_view.back_told |= stopped;
        if !self.wf_view.back_told {
            return;
        }
        let words = if stopped && self.still() {
            txt().wf_back_sr_still
        } else if stopped {
            txt().wf_back_sr_stopped
        } else {
            txt().wf_back_sr_live
        };
        let at = egui::Rect::from_min_size(ui.min_rect().min, egui::Vec2::ZERO);
        let told = ui.interact(at, ui.scope_id().with("wf-back-sr"), egui::Sense::hover());
        told.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, words));
        ui.ctx().accesskit_node_builder(told.id, |node| {
            node.set_live(egui::accesskit::Live::Polite);
        });
    }
}

/// The age of a stopped picture as `m:ss`.
pub fn clock(age_s: f64) -> String {
    let s = age_s.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Whether the keyboard repeats a held Enter or Space in this frame: egui presses a focused button with every repeat, and the buttons that stop the
/// picture and let it run change it once a press.
fn key_repeats(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Enter | egui::Key::Space,
                    pressed: true,
                    repeat: true,
                    ..
                }
            )
        })
    })
}

/// The two bars of the pause sign round `c`: fonts differ, drawn shapes do not.
fn pause_sign(painter: &egui::Painter, c: egui::Pos2, ink: egui::Color32) {
    for x in [-3.5, 3.5] {
        let bar = egui::Rect::from_center_size(c + egui::vec2(x, 0.0), egui::vec2(3.0, 11.0));
        painter.rect_filled(bar, 0.0, ink);
    }
}

fn pause_button(ui: &mut egui::Ui, name: &str) -> egui::Response {
    let resp = ui.add(egui::Button::new("").min_size(egui::vec2(24.0, 22.0)));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let ink = ui.style().interact(&resp).fg_stroke.color;
    pause_sign(ui.painter(), resp.rect.center(), ink);
    resp.on_hover_text(name)
}

/// A button that says the step it makes (`label`); `words` name it for the tooltip and the screen reader.
fn step_button(ui: &mut egui::Ui, label: &str, words: &str, on: bool) -> egui::Response {
    let name = format!("{words} ({label})");
    // (with a drag sense too: egui gives up a press on a button that only clicks after a fraction of a second, and this one is held)
    let button = egui::Button::new(label)
        .sense(egui::Sense::click_and_drag())
        .min_size(egui::vec2(24.0, 22.0));
    let resp = ui
        .scope(|ui| {
            if !on {
                ui.multiply_opacity(ui.visuals().disabled_alpha());
                let w = &mut ui.visuals_mut().widgets;
                w.hovered = w.inactive;
                w.active.bg_fill = w.inactive.bg_fill;
                w.active.weak_bg_fill = w.inactive.weak_bg_fill;
            }
            ui.add(button)
        })
        .inner;
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, &name));
    resp.on_hover_text(name)
}

#[cfg(test)]
mod tests;
