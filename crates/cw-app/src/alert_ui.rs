//! The drawing of the "my callsign" alarm (T15.9): the banner, the history, the request for the
//! window's attention. The decisions are in `alert.rs`.

use crate::alert::{flash_level, AlertCenter, AlertState};
use crate::app::CwApp;
use crate::strings::{fill, s as txt};
use crate::theme::{mix, Theme};
use crate::transcript::utc_hms;
use cw_lang::owncall::OwnCallKind;

/// Height of the banner, points.
pub const BANNER_HEIGHT: f32 = 34.0;

/// The sentence of an alarm (`"SP9XYZ"   01:22   600 Hz`, the quotation marks of the language of the window): the banner and the list
/// say it the same way.
pub fn alert_line_text(heard: &str, clock: &str, freq_hz: f64) -> String {
    fill(txt().alert_line, &[heard, clock, &format!("{freq_hz:.0}")])
}

/// Title of the banner of this kind.
pub fn kind_title(kind: OwnCallKind) -> &'static str {
    match kind {
        OwnCallKind::Exact => txt().alert_exact,
        OwnCallKind::Near => txt().alert_near,
        OwnCallKind::Partial => txt().alert_partial,
    }
}

/// Title of the banner of an alarm: the kind, and for a watched callsign its name.
pub fn alert_title(a: &cw_lang::alert::Alert) -> String {
    match &a.watched {
        None => kind_title(a.kind).to_string(),
        Some(call) => fill(
            match a.kind {
                OwnCallKind::Exact => txt().alert_watch_exact,
                OwnCallKind::Near => txt().alert_watch_near,
                OwnCallKind::Partial => txt().alert_watch_partial,
            },
            &[call],
        ),
    }
}

impl CwApp {
    /// The time stamp of an alarm: UTC when known, else the stream time as `mm:ss`.
    fn alert_clock(&self, utc: Option<f64>, t: f64) -> String {
        match utc {
            Some(u) => utc_hms(u),
            None => crate::recording::mmss(t),
        }
    }

    /// Plays the beep for an alarm of `kind`, opening the output on first use. An error (no
    /// output device, say) goes to the status bar; the program carries on and does not retry
    /// until the sound settings change.
    pub(crate) fn play_beep(&mut self, kind: OwnCallKind) {
        if self.sounder.is_none() && self.sound_error.is_none() {
            match (self.sound_factory)(self.extra.alert_device.as_deref()) {
                Ok(s) => self.sounder = Some(s),
                Err(e) => self.sound_error = Some(e),
            }
        }
        let volume = self.extra.alert_volume;
        if let Some(s) = &mut self.sounder {
            s.play(crate::alert::pattern_for(kind), volume);
        }
    }

    /// Asks the window system for attention once per alarm, only when the window is not focused.
    pub(crate) fn alert_attention(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.state.alert.take_attention() else {
            return;
        };
        if self.extra.alert_sound {
            self.play_beep(kind);
        }
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        if self.extra.alert_attention && !focused {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
    }

    /// Draws the banner under the top bar while an alarm is current.
    pub(crate) fn alert_banner(&mut self, ui: &mut egui::Ui) {
        let now = self.ui_time_s;
        let Some(alert) = self.state.alert.banner_at(now).cloned() else {
            return;
        };
        let age = self.state.alert.banner_age(now).unwrap_or(10.0);
        let mut bg = self.theme.mycall_bg;
        if alert.kind == OwnCallKind::Exact {
            bg = mix(bg, self.theme.mycall_fg, 0.55 * flash_level(age) as f32);
            ui.ctx().request_repaint();
        }
        let mut dismiss = false;
        // the banner lies over the top of the waterfall: it does not push the picture down and
        // back up when it comes and goes
        let rect = ui.available_rect_before_wrap();
        egui::Area::new(egui::Id::unique("alert-banner"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_width(rect.width());
                egui::Frame::new()
                    .fill(bg)
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        // a row of a fixed height (`horizontal_centered` would take all the height there is)
                        let w = ui.available_width();
                        ui.allocate_ui_with_layout(
                            egui::vec2(w, BANNER_HEIGHT - 8.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let fg =
                                    if alert.kind == OwnCallKind::Exact && flash_level(age) > 0.5 {
                                        self.theme.bg_window
                                    } else {
                                        self.theme.mycall_fg
                                    };
                                ui.label(
                                    egui::RichText::new(alert_title(&alert)).strong().color(fg),
                                );
                                let line = alert_line_text(
                                    &alert.heard,
                                    &self.alert_clock(alert.utc_para_unix_s, alert.t_para),
                                    alert.freq_hz,
                                );
                                ui.label(egui::RichText::new(line).monospace().color(fg));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button(txt().alert_dismiss).clicked() {
                                            dismiss = true;
                                        }
                                    },
                                );
                            },
                        );
                    });
            });
        if dismiss {
            self.state.alert.dismiss_banner();
        }
    }
}

/// The list of the last alarms; returns the (channel, time) of a clicked row, so the caller can
/// scroll the transcript there. With `hide_empty` (the narrow window, where the list shares the panel of the callsigns) an empty list
/// takes no place (RU6-1).
pub fn alert_history(
    ui: &mut egui::Ui,
    alerts: &AlertCenter,
    theme: &Theme,
    hide_empty: bool,
) -> Option<(u32, f64)> {
    if (alerts.state() == AlertState::Off || hide_empty) && alerts.history().next().is_none() {
        return None;
    }
    let rows: Vec<_> = alerts.history().cloned().collect();
    let mut clicked = None;
    let head = egui::CollapsingHeader::new(txt().alerts_header)
        .default_open(true)
        .show(ui, |ui| {
            if rows.is_empty() {
                ui.weak(txt().none);
                return;
            }
            for a in rows {
                // the time the text shows for the transmission the match is in (L7-B4)
                let clock = match a.utc_para_unix_s {
                    Some(u) => utc_hms(u),
                    None => crate::recording::mmss(a.t_para),
                };
                // one line, as the page's list: the kind as a sign, then the sentence of the banner in the language of the window
                // (its quotation marks too), the kind in words in the tooltip (L8-d5, L8-b21)
                let line = format!(
                    "{} {}",
                    match a.kind {
                        OwnCallKind::Exact => "●",
                        OwnCallKind::Near => "◐",
                        OwnCallKind::Partial => "○",
                    },
                    alert_line_text(&a.heard, &clock, a.freq_hz)
                );
                let r = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(line).monospace().color(theme.mycall_fg),
                        )
                        .sense(egui::Sense::click()),
                    )
                    .on_hover_text(format!(
                        "{}\n{}",
                        alert_title(&a).trim_start_matches("⚑ "),
                        txt().alert_hist_tip
                    ))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if r.clicked() {
                    clicked = Some((a.channel, a.t_end));
                }
            }
        });
    crate::theme::focus_ring(ui, &head.header_response);
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert::Sounder;
    use crate::settings::Settings;
    use cw_audio::BeepPattern;
    use cw_lang::owncall::OwnCallHit;
    use std::sync::Mutex;

    fn app(factory: crate::alert::SounderFactory) -> CwApp {
        let d = std::env::temp_dir().join(format!("cw-app-alert-ui-{}", std::process::id()));
        let mut a = CwApp::with_settings(
            Settings {
                my_call: "SP9XYZ".into(),
                alert_sound: true,
                alert_volume: 0.4,
                ..Settings::default()
            },
            d.join("settings.json"),
        );
        a.sound_factory = factory;
        a.configure_alerts();
        a
    }

    fn register(a: &mut CwApp, kind: OwnCallKind) {
        a.state.alert.register(
            crate::alert::PendingHit {
                hit: OwnCallHit {
                    kind,
                    channel: 0,
                    t_start: 1.0,
                    t_end: 2.0,
                    heard: "SP9XYZ".into(),
                    cost: 0.0,
                },
                freq_hz: 600.0,
                watched: None,
                t_para: 0.5,
            },
            None,
            1.0,
        );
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
        let mut out = ctx.run_ui(input, |ui| f(a, ui));
        out.textures_delta.clear();
        let mut text = String::new();
        for c in &out.shapes {
            collect(&c.shape, &mut text);
        }
        text
    }

    #[test]
    fn the_history_of_the_alarms_has_its_own_card_in_the_side_panel() {
        for card in ["dx", "exchange"] {
            let mut a = app(|_| Err("no device".into()));
            a.extra.side_card = card.into();
            register(&mut a, OwnCallKind::Exact);
            let text = drawn_text(&mut a, |a, ui| a.side_panel(ui));
            assert!(text.contains(txt().alerts_header), "{card}: {text}");
            assert!(text.contains("SP9XYZ"), "{card}: the row of the alarm");
        }
        // a window without the side panel keeps the history where it was, under the chips
        assert!(!crate::cards::side_card_shown(800.0, "dx", true));
        assert!(!crate::cards::side_card_shown(1000.0, "qso", false));
        assert!(crate::cards::side_card_shown(1000.0, "qso", true));
    }

    #[test]
    fn no_output_device_shows_an_error_and_the_alarm_still_works() {
        let mut a = app(|_| Err("no output device".into()));
        register(&mut a, OwnCallKind::Exact);
        let ctx = egui::Context::default();
        a.alert_attention(&ctx);
        assert_eq!(a.sound_error.as_deref(), Some("no output device"));
        assert!(a.sounder.is_none());
        // the banner and history are unaffected
        assert!(a.state.alert.banner_at(2.0).is_some());
        assert_eq!(a.state.alert.history().count(), 1);
        // the failure is not retried on every alarm
        register(&mut a, OwnCallKind::Exact);
        a.alert_attention(&ctx);
        assert!(a.sounder.is_none());
    }

    #[test]
    fn the_beep_follows_the_kind_and_the_volume() {
        static PLAYED: Mutex<Vec<(BeepPattern, f32)>> = Mutex::new(Vec::new());
        struct Shared;
        impl Sounder for Shared {
            fn play(&mut self, p: BeepPattern, v: f32) {
                PLAYED.lock().unwrap().push((p, v));
            }
        }
        let mut a = app(|_| Ok(Box::new(Shared)));
        let ctx = egui::Context::default();
        register(&mut a, OwnCallKind::Near);
        a.alert_attention(&ctx);
        register(&mut a, OwnCallKind::Exact);
        a.alert_attention(&ctx);
        let played = PLAYED.lock().unwrap().clone();
        assert_eq!(played.len(), 2);
        assert_eq!(played[0].0, BeepPattern::Soft);
        assert_eq!(played[1].0, BeepPattern::Exact);
        assert!((played[1].1 - 0.4).abs() < 1e-6);
        assert!(a.sound_error.is_none());
    }

    #[test]
    fn the_banner_lies_over_the_picture_and_takes_no_room() {
        let mut a = app(|_| Err("no device".into()));
        a.ui_time_s = 2.0;
        register(&mut a, OwnCallKind::Exact);
        assert!(a.state.alert.banner_at(2.0).is_some());
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 400.0),
            )),
            ..Default::default()
        };
        let mut rects = None;
        let mut out = ctx.run_ui(input, |ui| {
            let before = ui.available_rect_before_wrap();
            a.alert_banner(ui);
            rects = Some((before, ui.available_rect_before_wrap()));
        });
        out.textures_delta.clear();
        let (before, after) = rects.unwrap();
        assert_eq!(
            before, after,
            "the banner takes no room: the waterfall does not jump"
        );
    }

    #[test]
    fn sound_off_plays_nothing() {
        let mut a = app(|_| Err("must not be opened".into()));
        a.extra.alert_sound = false;
        register(&mut a, OwnCallKind::Exact);
        a.alert_attention(&egui::Context::default());
        assert!(a.sound_error.is_none() && a.sounder.is_none());
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;
    use cw_lang::owncall::OwnCallKind;

    fn alert(kind: OwnCallKind, watched: Option<&str>) -> cw_lang::alert::Alert {
        cw_lang::alert::Alert {
            kind,
            channel: 0,
            t_start: 1.0,
            t_end: 2.0,
            t_para: 0.5,
            heard: "3Y0J".into(),
            freq_hz: 600.0,
            utc_unix_s: None,
            utc_para_unix_s: None,
            watched: watched.map(str::to_string),
            quiet: false,
        }
    }

    #[test]
    fn the_title_names_a_watched_callsign_and_keeps_the_own_one_as_it_was() {
        for kind in [OwnCallKind::Exact, OwnCallKind::Near, OwnCallKind::Partial] {
            assert_eq!(alert_title(&alert(kind, None)), kind_title(kind));
            let t = alert_title(&alert(kind, Some("3Y0J")));
            assert!(t.contains("3Y0J") && t != kind_title(kind), "{t}");
        }
    }
}
