//! The error banner (T39.44): the errors of the start (no input, no alarm sound, a missing model, an engine error) are
//! a banner in the place of the alarm banner, with the button that fixes them, instead of red text in the status bar.
//! An own-callsign alarm comes first; Esc or the close button puts the banner away until another error comes.

use crate::alert_ui::BANNER_HEIGHT;
use crate::app::CwApp;
use crate::settings_ui::SettingsTab;
use crate::strings::{fill, s as txt};
use crate::theme::mix;

/// Where the button of an error leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    /// No input or an interface error: the Audio tab, where the input is chosen.
    Input,
    /// The alarm sound: the Audio tab.
    AlarmSound,
    /// A missing model or an engine error: the Decoder tab.
    Decoder,
    /// A fault of the SDR: the tab "SDR".
    Sdr,
    /// An error with no settings tab to fix it (the TNC port: the other side, N1MM, has to be opened,
    /// and the port goes on by itself): no button.
    None,
}

/// One error of the banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BannerError {
    /// What failed, as the status bar named it (`interface`, `engine`); empty when the text says it all.
    pub kind: &'static str,
    /// The text the banner shows: the error itself, or its short Polish form for a known audio error (S-10).
    pub text: String,
    /// The error as the backend or the engine wrote it; the hover of the banner shows it when `text` is a short form.
    pub raw: String,
    /// The button of the error.
    pub fix: Fix,
}

impl BannerError {
    /// The line of the banner: `kind: text`, or the text alone.
    pub fn line(&self) -> String {
        if self.kind.is_empty() {
            self.text.clone()
        } else {
            format!("{}: {}", self.kind, self.text)
        }
    }

    /// The whole error as it came (`kind: raw`): the hover text of the banner and of the bar (S-10).
    /// When the shown text is a short form, the hover keeps it (the translated advice) above the raw text.
    pub fn full_line(&self) -> String {
        let head = if self.kind.is_empty() {
            self.text.clone()
        } else {
            format!("{}: {}", self.kind, self.text)
        };
        if self.text == self.raw {
            if self.kind.is_empty() {
                self.raw.clone()
            } else {
                format!("{}: {}", self.kind, self.raw)
            }
        } else {
            format!("{head}\n{}", self.raw)
        }
    }
}

/// The text of an audio error the banner shows (S-10): a device that is missing or cannot be opened says in Polish what to do;
/// the other errors keep their own text.
pub fn short_input_text(raw: &str) -> String {
    let device = raw.starts_with("audio backend:") || raw.starts_with("input device not found:");
    if device {
        txt().input_short.to_string()
    } else {
        raw.to_string()
    }
}

/// The text of a stream error of the audio input the banner shows (T39.62): a short form in the language of the program
/// for the errors it knows; any other error keeps the backend's words (the label already says it is the audio input).
pub fn short_stream_text(e: &cw_audio::StreamError) -> String {
    use cw_audio::StreamErrorKind as K;
    let s = txt();
    match e.kind {
        K::Overrun => s.stream_overrun.to_string(),
        K::Busy => s.stream_busy.to_string(),
        K::Lost => s.input_short.to_string(),
        K::PermissionDenied => s.stream_permission.to_string(),
        K::Other => e.text.clone(),
    }
}

/// The banner error of a stream error of the audio input (T39.62): own label, the short text, the backend's words as `raw`.
/// A lost input has no label: its short text already says "no audio input" (no "audio input: no audio input").
pub fn stream_banner_error(e: cw_audio::StreamError) -> BannerError {
    let lost = e.kind == cw_audio::StreamErrorKind::Lost;
    BannerError {
        kind: if lost { "" } else { txt().input_stream_error },
        text: short_stream_text(&e),
        raw: e.text,
        fix: Fix::Input,
    }
}

/// The button of an error.
fn fix_label(fix: Fix) -> Option<&'static str> {
    match fix {
        Fix::Input => Some(txt().pick_input_btn),
        Fix::AlarmSound => Some(txt().audio_settings_btn),
        Fix::Decoder => Some(txt().decoder_settings_btn),
        Fix::Sdr => Some(txt().sdr_settings_btn),
        Fix::None => None,
    }
}

/// The text of an error laid out in the room beside its `buttons` in a row of the width `w`: one line, or two when it needs them; what does not
/// fit then is cut with "…".
fn error_text(
    ui: &egui::Ui,
    text: String,
    color: egui::Color32,
    w: f32,
    buttons: &[&str],
) -> std::sync::Arc<egui::Galley> {
    let pad = 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
    let taken: f32 = buttons
        .iter()
        .map(|b| crate::topbar::body_width(ui, b) + pad)
        .sum();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let room = (w - taken - 2.0).max(60.0);
    let mut job = egui::text::LayoutJob::simple(text, font, color, room);
    job.wrap.max_rows = 2;
    ui.painter().layout_job(job)
}

/// The identity of a set of errors: the banner that was closed stays closed while the same errors are there.
pub fn errors_key(errors: &[BannerError]) -> String {
    errors
        .iter()
        .map(|e| format!("{}|{}", e.kind, e.raw))
        .collect::<Vec<_>>()
        .join("\n")
}

impl CwApp {
    /// The errors the banner shows, in order: the interface, the alarm sound, a missing model, the audio input's stream, the engine.
    pub(crate) fn banner_errors(&self) -> Vec<BannerError> {
        let s = txt();
        let mut v = Vec::new();
        if let Some(e) = &self.ui_error {
            // no system dialog for a file (T62.3): the advice is in the text, the button "Choose the input" has nothing to do with it
            let file_dialog = e == s.no_file_dialog;
            // a fault of the SDR says what it is about by itself (T44.38)
            let sdr = self.sdr_ui.fault.as_ref() == Some(e);
            v.push(BannerError {
                kind: match file_dialog || sdr {
                    true => "",
                    false => s.interface_error,
                },
                text: short_input_text(e),
                raw: e.clone(),
                fix: match (file_dialog, sdr) {
                    (true, _) => Fix::None,
                    (_, true) => Fix::Sdr,
                    _ => Fix::Input,
                },
            });
        }
        // not an interface error and no input to choose: the callsign and the input went back to the defaults (FUNC7.5)
        if let Some(raw) = &self.settings_note {
            v.push(BannerError {
                kind: "",
                text: if self.settings_held {
                    s.settings_held.to_string()
                } else {
                    fill(s.settings_unreadable, &[s.settings_backup_note])
                },
                raw: raw.clone(),
                fix: Fix::None,
            });
        }
        // "waiting for N1MM" is not an error: it is the state of the bar and the tab (N1MM is opened after the decoder)
        if let Some(e) = self.tnc_error.as_ref().filter(|_| !self.tnc_waiting()) {
            v.push(BannerError {
                kind: "",
                text: e.clone(),
                raw: e.clone(),
                fix: Fix::None,
            });
        }
        if let Some(e) = &self.sound_error {
            v.push(BannerError {
                kind: if self.sound_lost { "" } else { s.sound_error },
                text: if self.sound_lost {
                    s.sound_lost_note.to_string()
                } else {
                    e.clone()
                },
                raw: e.clone(),
                fix: Fix::AlarmSound,
            });
        }
        if let Some(m) = self.missing_model_message() {
            v.push(BannerError {
                kind: "",
                raw: m.clone(),
                text: m,
                fix: Fix::Decoder,
            });
        }
        // the error of the audio input's stream is not the engine's: its own label, the short text, the backend's words on hover
        if let Some(e) = self
            .capture
            .as_ref()
            .and_then(cw_audio::Capture::last_stream_error)
        {
            v.push(stream_banner_error(e));
        }
        if let Some(e) = &self.state.decoder_failed {
            v.push(BannerError {
                kind: "",
                text: s.decoder_failed_note.to_string(),
                raw: e.clone(),
                fix: Fix::None,
            });
        }
        if let Some(e) = self.state.last_error.clone() {
            v.push(BannerError {
                kind: s.engine_error,
                raw: e.clone(),
                text: e,
                fix: Fix::Decoder,
            });
        }
        v
    }

    /// The errors the banner shows now: none while an own-callsign alarm holds the place or the banner was closed.
    pub(crate) fn visible_errors(&self) -> Vec<BannerError> {
        if self.state.alert.banner_at(self.ui_time_s).is_some() {
            return Vec::new();
        }
        let errors = self.banner_errors();
        match &self.error_closed {
            Some(key) if *key == errors_key(&errors) => Vec::new(),
            _ => errors,
        }
    }

    /// The first error as the compact bar shows it in place of its left part, when the bar has no alarm and no closed error.
    pub(crate) fn bar_error(&self) -> Option<BannerError> {
        self.visible_errors().into_iter().next()
    }

    /// Esc (or the close button): puts the banner away until the errors change.
    pub(crate) fn close_error_banner(&mut self) {
        let errors = self.banner_errors();
        if !errors.is_empty() {
            self.error_closed = Some(errors_key(&errors));
        }
    }

    /// Takes the error of the alarm sound away. The other errors stay closed if they were, and the sound's own is said again when it
    /// comes back.
    pub(crate) fn sound_works(&mut self) {
        let closed =
            self.error_closed.as_deref() == Some(errors_key(&self.banner_errors()).as_str());
        self.sound_error = None;
        self.sound_lost = false;
        if closed {
            self.error_closed = Some(errors_key(&self.banner_errors()));
        }
    }

    /// The room the error banner covers: as it was drawn last, at least a row for each error.
    pub(crate) fn error_banner_height(&self) -> f32 {
        match self.visible_errors().len() {
            0 => 0.0,
            n => (n as f32 * BANNER_HEIGHT).max(self.error_banner_h),
        }
    }

    /// Draws the error banner over the picture, where the alarm banner is; it takes no room.
    pub(crate) fn error_banner(&mut self, ui: &mut egui::Ui) {
        let errors = self.visible_errors();
        if errors.is_empty() {
            self.error_banner_h = 0.0;
            return;
        }
        let rect = ui.available_rect_before_wrap();
        let theme = self.theme;
        let mut close = false;
        let mut open: Option<Fix> = None;
        let shown = egui::Area::new(egui::Id::unique("error-banner"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_width(rect.width());
                let framed = egui::Frame::new()
                    .fill(mix(theme.bg_panel, theme.error, 0.18))
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 10,
                        top: 4,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        for (i, e) in errors.iter().enumerate() {
                            let label = fix_label(e.fix);
                            let buttons: Vec<&str> = (i == 0)
                                .then(|| txt().close_error_btn)
                                .into_iter()
                                .chain(label)
                                .collect();
                            let text = error_text(ui, e.line(), theme.text, w, &buttons);
                            let row_h = (BANNER_HEIGHT - 8.0).max(text.size().y);
                            // a row of a fixed height: `horizontal_centered` takes all the height there is, and
                            // with two errors the banner covered the window
                            ui.allocate_ui_with_layout(
                                egui::vec2(w, row_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    // the buttons are laid out first from the right; the text has the rest (the hover has
                                    // the whole line)
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if i == 0 && ui.button(txt().close_error_btn).clicked()
                                            {
                                                close = true;
                                            }
                                            if label.is_some_and(|l| ui.button(l).clicked()) {
                                                open = Some(e.fix);
                                            }
                                            ui.with_layout(
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(text)
                                                            .show_tooltip_when_elided(false),
                                                    )
                                                    .on_hover_text(e.full_line());
                                                },
                                            );
                                        },
                                    );
                                },
                            );
                        }
                    });
                // the red edge of the banner, as the window's own errors have it (4 points), as tall as the banner
                let r = framed.response.rect;
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(r.min, egui::vec2(4.0, r.height())),
                    0.0,
                    theme.error,
                );
            });
        self.banner_bottom = Some(shown.response.rect.bottom());
        self.error_banner_h = shown.response.rect.height();
        if close {
            self.close_error_banner();
        }
        if let Some(fix) = open {
            self.settings_tab = match fix {
                Fix::Input | Fix::AlarmSound => SettingsTab::Audio,
                Fix::Decoder => SettingsTab::Decoder,
                Fix::Sdr => SettingsTab::Sdr,
                Fix::None => return,
            };
            self.settings_open = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn app() -> CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-error-ui-{}", std::process::id()));
        let mut a = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        // the classic decoder: the errors of these tests are the ones they set, not a model file that may be missing
        a.decoder_by_mode = [crate::models::DecoderChoice::Classic; 2];
        a
    }

    /// All the text a frame of `f` draws.
    fn drawn_text(a: &mut CwApp, f: impl Fn(&mut CwApp, &mut egui::Ui)) -> String {
        fn collect(shape: &egui::Shape, out: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push_str(t.galley.text());
                    out.push('\n');
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        // an area is laid out on the frame after it first appears: the second frame has its text
        let mut first = ctx.run_ui(input.clone(), |ui| f(a, ui));
        first.textures_delta.clear();
        let mut out = ctx.run_ui(input, |ui| f(a, ui));
        out.textures_delta.clear();
        let mut text = String::new();
        for c in &out.shapes {
            collect(&c.shape, &mut text);
        }
        text
    }

    /// The largest filled rectangle a frame of `f` draws, as (width, height).
    fn biggest_fill(a: &mut CwApp, f: impl Fn(&mut CwApp, &mut egui::Ui)) -> (f32, f32) {
        fn walk(shape: &egui::Shape, best: &mut (f32, f32)) {
            match shape {
                egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => {
                    let (w, h) = (r.rect.width(), r.rect.height());
                    if w * h > best.0 * best.1 {
                        *best = (w, h);
                    }
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, best)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            ..Default::default()
        };
        let mut first = ctx.run_ui(input.clone(), |ui| f(a, ui));
        first.textures_delta.clear();
        let mut out = ctx.run_ui(input, |ui| f(a, ui));
        out.textures_delta.clear();
        let mut best = (0.0, 0.0);
        for c in &out.shapes {
            walk(&c.shape, &mut best);
        }
        best
    }

    #[test]
    fn the_banner_fill_is_a_strip_not_the_window_for_any_error_text() {
        // B8 (2026-12-07): the red of a wrong TNC port name must not cover the window
        let mut a = app();
        for text in [
            "TNC port COM99: The system cannot find the file specified. (os error 2)",
            "TNC port COM99 not answering: is the other side (N1MM) open? Retrying",
            "x",
        ] {
            // the error of the TNC port is its own banner error (T12.6 review)
            a.tnc_error = Some(text.into());
            let (w, h) = biggest_fill(&mut a, |a, ui| a.error_banner(ui));
            assert!(
                w > 100.0 && h > 10.0,
                "{text}: the banner is drawn: {w} x {h}"
            );
            assert!(h < 120.0, "{text}: a fill {w} x {h}");
            assert!(w <= 1100.0, "{text}: a fill {w} x {h}");
        }
    }

    #[test]
    fn two_and_three_errors_make_a_strip_of_their_rows_not_a_window() {
        // K1 (2026-12-08): with a TNC error and a second error the fill covered the whole window
        let mut a = app();
        a.ui_error = Some("no input".into());
        a.tnc_error = Some("TNC port COM99: The system cannot find the file specified.".into());
        for (n, extra) in [(2usize, false), (3, true)] {
            if extra {
                a.sound_error = Some("no output".into());
            }
            assert_eq!(a.banner_errors().len(), n);
            let (w, h) = biggest_fill(&mut a, |a, ui| a.error_banner(ui));
            let rows = n as f32;
            assert!(w > 100.0 && w <= 1100.0, "{n} errors: {w} x {h}");
            assert!(
                h > rows * 20.0,
                "{n} errors: {w} x {h}: too small for the rows"
            );
            assert!(
                h < rows * BANNER_HEIGHT + 24.0,
                "{n} errors: {w} x {h}: the fill is as tall as the window"
            );
            let shown = drawn_text(&mut a, |a, ui| a.error_banner(ui));
            assert!(
                shown.contains("no input") && shown.contains("COM99"),
                "{shown}"
            );
            assert!(shown.contains(txt().close_error_btn), "{shown}");
        }
    }

    #[test]
    fn a_new_tnc_failure_opens_the_banner_again_after_it_was_closed() {
        let mut a = app();
        a.tnc_report(Some("TNC port COM15 not answering".into()));
        assert_eq!(a.visible_errors().len(), 1);
        a.close_error_banner();
        assert!(a.visible_errors().is_empty(), "closed with Esc");
        // N1MM comes back, then goes away again: the same text is a new failure
        a.tnc_error = None;
        a.tnc_report(Some("TNC port COM15 not answering".into()));
        assert_eq!(a.visible_errors().len(), 1, "shown again");
    }

    #[test]
    fn a_missing_file_dialog_has_no_pick_input_button() {
        let mut a = app();
        a.ui_error = Some(txt().no_file_dialog.to_string());
        let shown = drawn_text(&mut a, |a, ui| a.error_banner(ui));
        assert!(shown.contains(txt().no_file_dialog), "{shown}");
        assert!(!shown.contains(txt().pick_input_btn), "{shown}");
        assert_eq!(a.banner_errors()[0].fix, Fix::None);
        assert_eq!(a.banner_errors()[0].line(), txt().no_file_dialog);
    }

    /// T44.38: a text that has no room in one line has a second one, and the place under the banner knows its height; a longer one is cut.
    #[test]
    fn a_long_text_of_the_banner_takes_two_rows() {
        let mut a = app();
        let mut heights = Vec::new();
        for (text, whole) in [
            ("short".to_string(), true),
            ("Is it connected? ".repeat(9), true),
            ("Is it connected? ".repeat(40), false),
        ] {
            a.ui_error = Some(text.clone());
            a.sdr_ui.fault = Some(text.clone());
            let shown = drawn_text(&mut a, |a, ui| a.error_banner(ui));
            assert!(shown.contains(txt().sdr_settings_btn), "{shown}");
            let ctx = egui::Context::default();
            let mut cut = None;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let color = egui::Color32::WHITE;
                let buttons = [txt().close_error_btn, txt().sdr_settings_btn];
                let g = error_text(ui, text.clone(), color, 976.0, &buttons);
                assert!(g.rows.len() <= 2 && g.size().x <= 976.0);
                cut = Some(g.elided);
            });
            out.textures_delta.clear();
            assert_eq!(cut, Some(!whole), "{text}");
            heights.push(a.error_banner_height());
        }
        assert!(heights[0] <= BANNER_HEIGHT + 0.5, "{heights:?}");
        assert!(heights[1] > BANNER_HEIGHT + 2.0, "{heights:?}");
        assert!((heights[2] - heights[1]).abs() < 0.5, "{heights:?}");
        // the button leads to the tab of the receiver, and an error that is not of the SDR keeps its own
        assert_eq!(a.banner_errors()[0].fix, Fix::Sdr);
        a.ui_error = Some("no input".into());
        assert_eq!(a.banner_errors()[0].fix, Fix::Input);
    }

    #[test]
    fn a_tnc_error_has_no_pick_input_button() {
        let mut a = app();
        a.tnc_error = Some("TNC port COM15 not answering".into());
        let shown = drawn_text(&mut a, |a, ui| a.error_banner(ui));
        assert!(shown.contains("TNC port COM15 not answering"), "{shown}");
        assert!(!shown.contains(txt().pick_input_btn), "{shown}");
        assert!(shown.contains(txt().close_error_btn), "{shown}");
        assert_eq!(a.banner_errors()[0].fix, Fix::None);
    }

    #[test]
    fn the_errors_come_in_the_order_of_the_banner_each_with_its_button() {
        let mut a = app();
        assert!(a.banner_errors().is_empty());
        a.ui_error = Some("no input".into());
        a.sound_error = Some("no output".into());
        let v = a.banner_errors();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].fix, Fix::Input);
        assert_eq!(v[0].line(), format!("{}: no input", txt().interface_error));
        assert_eq!(v[1].fix, Fix::AlarmSound);
    }

    #[test]
    fn a_closed_banner_stays_closed_until_the_errors_change() {
        let mut a = app();
        a.ui_error = Some("no input".into());
        assert!(!a.visible_errors().is_empty());
        a.close_error_banner();
        assert!(a.visible_errors().is_empty(), "closed with Esc");
        a.ui_error = Some("another device".into());
        assert_eq!(
            a.visible_errors().len(),
            1,
            "a new error opens the banner again"
        );
    }

    #[test]
    fn a_device_error_shows_the_short_text_and_the_backend_words_on_hover() {
        // S-10: the words of the backend stay in the hover; an error that is not about the device keeps its text
        let mut a = app();
        a.ui_error = Some(
            "audio backend: The requested audio device is not available. It may have been disconnected."
                .into(),
        );
        let v = a.banner_errors();
        assert_eq!(v[0].text, txt().input_short, "{v:?}");
        assert!(v[0].line().ends_with(txt().input_short), "{}", v[0].line());
        assert!(
            v[0].full_line()
                .contains("The requested audio device is not available"),
            "{}",
            v[0].full_line()
        );
        a.ui_error = Some("unsupported sample rate: 44100 Hz".into());
        let v = a.banner_errors();
        assert_eq!(v[0].text, "unsupported sample rate: 44100 Hz");
        assert_eq!(v[0].full_line(), v[0].line());
    }

    #[test]
    fn a_stream_error_has_its_own_label_a_short_text_and_the_backend_words_on_hover() {
        // T39.62: not "engine: A buffer underrun or overrun occurred." but the audio input's label and a short text
        use cw_audio::{StreamError, StreamErrorKind as K};
        let raw = "A buffer underrun or overrun occurred.";
        let e = stream_banner_error(StreamError {
            kind: K::Overrun,
            text: raw.into(),
        });
        assert_eq!(e.kind, txt().input_stream_error);
        assert_ne!(e.kind, txt().engine_error);
        assert_eq!(e.text, txt().stream_overrun);
        assert_eq!(e.fix, Fix::Input);
        assert!(!e.line().contains(raw), "{}", e.line());
        assert_eq!(
            e.full_line(),
            format!(
                "{}: {}\n{raw}",
                txt().input_stream_error,
                txt().stream_overrun
            )
        );
        // a lost input has no label of its own: the short text already says it
        let lost = stream_banner_error(StreamError {
            kind: K::Lost,
            text: "gone".into(),
        });
        assert_eq!(lost.line(), txt().input_short);
        assert_eq!(lost.full_line(), format!("{}\ngone", txt().input_short));
        for (k, short) in [
            (K::Busy, txt().stream_busy),
            (K::Lost, txt().input_short),
            (K::PermissionDenied, txt().stream_permission),
        ] {
            let e = stream_banner_error(StreamError {
                kind: k,
                text: "x".into(),
            });
            assert_eq!(e.text, short, "{k:?}");
        }
        // an error without a short text keeps the backend's words, still under the audio input's label
        let e = stream_banner_error(StreamError {
            kind: K::Other,
            text: "The audio backend returned an unclassified error.".into(),
        });
        assert_eq!(e.text, "The audio backend returned an unclassified error.");
        assert_eq!(e.kind, txt().input_stream_error);
    }

    #[test]
    fn an_engine_error_keeps_the_engine_label() {
        let mut a = app();
        a.state.last_error = Some("no model".into());
        let v = a.banner_errors();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].kind, txt().engine_error);
        assert_eq!(v[0].fix, Fix::Decoder);
    }

    #[test]
    fn a_new_start_with_the_same_error_shows_the_banner_again() {
        // T39.57: the banner closed for an error comes back when the same error happens on the next start
        let mut a = app();
        let missing = cw_testkit::temp_dir().join(format!(
            "cw-app-error-ui-missing-{}.wav",
            std::process::id()
        ));
        std::fs::remove_file(&missing).ok();
        a.wav_path = missing.to_string_lossy().into_owned();
        a.start_file();
        a.wait_for_engine();
        assert!(
            !a.visible_errors().is_empty(),
            "the first start fails: {:?}",
            a.ui_error
        );
        a.close_error_banner();
        assert!(a.visible_errors().is_empty(), "closed");
        a.start_file();
        a.wait_for_engine();
        assert!(
            a.ui_error
                .as_deref()
                .is_some_and(|e| e.contains("cw-app-error-ui-missing")),
            "{:?}",
            a.ui_error
        );
        assert!(
            !a.visible_errors().is_empty(),
            "the same error after a new start is shown again"
        );
    }

    #[test]
    fn the_banner_shows_the_error_and_its_button_and_a_closed_one_is_gone() {
        let mut a = app();
        a.ui_error = Some("the device is busy".into());
        let shown = drawn_text(&mut a, |a, ui| a.error_banner(ui));
        assert!(shown.contains("the device is busy"), "{shown}");
        assert!(shown.contains(txt().pick_input_btn), "{shown}");
        assert!(shown.contains(txt().close_error_btn), "{shown}");
        a.close_error_banner();
        let closed = drawn_text(&mut a, |a, ui| a.error_banner(ui));
        assert!(!closed.contains("the device is busy"), "{closed}");
    }

    #[test]
    fn an_alarm_of_the_own_callsign_holds_the_place_before_the_error() {
        let mut a = app();
        a.ui_error = Some("no input".into());
        a.state.alert.register(
            crate::alert::PendingHit {
                hit: cw_lang::owncall::OwnCallHit {
                    kind: cw_lang::owncall::OwnCallKind::Exact,
                    channel: 0,
                    t_start: 1.0,
                    t_end: 2.0,
                    heard: "SP9XYZ".into(),
                    cost: 0.0,
                },
                freq_hz: 600.0,
                watched: None,
                t_para: 0.5,
                second: false,
            },
            None,
            1.0,
        );
        a.ui_time_s = 1.5;
        assert!(a.visible_errors().is_empty());
        assert!(a.bar_error().is_none());
    }
}
