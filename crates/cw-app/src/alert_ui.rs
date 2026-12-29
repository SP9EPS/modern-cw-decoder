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

/// Title of the banner of an alarm: the kind, and for a watched callsign its name. One for a callsign that only the second opinion has says so (T67.16).
pub fn alert_title(a: &cw_lang::alert::Alert) -> String {
    let title = match &a.watched {
        None => kind_title(a.kind).to_string(),
        Some(call) => fill(
            match a.kind {
                OwnCallKind::Exact => txt().alert_watch_exact,
                OwnCallKind::Near => txt().alert_watch_near,
                OwnCallKind::Partial => txt().alert_watch_partial,
            },
            &[call],
        ),
    };
    if a.second {
        format!("{title} ({})", txt().rev_second)
    } else {
        title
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

    /// When the alarm on the screen was sent: `clock`, or how long ago for one of the second opinion, which comes seconds later (T67.16).
    pub(crate) fn alert_when(&self, a: &cw_lang::alert::Alert, clock: String) -> String {
        match a.second {
            true => crate::cards::ago_text(self.ages().of(a.t_end, self.state.stream_time_s)),
            false => clock,
        }
    }

    fn open_sounder(&mut self) {
        match (self.sound_factory)(self.extra.alert_device.as_deref()) {
            Ok(s) => {
                self.sounder = Some(s);
                self.sound_works();
            }
            Err(e) => self.sound_error = Some(e),
        }
    }

    /// Notices that the output of the beep was lost (unplugged headphones) without waiting for an alarm that nobody would hear:
    /// it is opened again once, and when that fails the banner says so. Every alarm that follows tries again.
    pub(crate) fn check_sounder(&mut self) {
        if self.sounder.as_ref().is_some_and(|s| s.error().is_some()) {
            self.sounder = None;
            self.sound_lost = true;
            self.open_sounder();
        }
    }

    /// Plays the beep for an alarm of `kind`, opening the output on first use. An error (no
    /// output device, say) goes to the status bar; the program carries on and does not retry
    /// until the sound settings change. An output that worked and was lost (unplugged headphones) is
    /// opened again at once and, when that fails, at every alarm that follows.
    pub(crate) fn play_beep(&mut self, kind: OwnCallKind) {
        self.check_sounder();
        if self.sounder.is_none() && (self.sound_error.is_none() || self.sound_lost) {
            self.open_sounder();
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
        self.banner_bottom = None;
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
        let has_film = self.alarm_has_film(&alert);
        let (mut film, mut show) = (false, false);
        // the banner lies over the top of the waterfall: the window under it does not jump when it comes and goes
        let rect = ui.available_rect_before_wrap();
        let shown = egui::Area::new(egui::Id::unique("alert-banner"))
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
                                let clock =
                                    self.alert_clock(alert.utc_word_unix_s(), alert.t_start);
                                let line = alert_line_text(
                                    &alert.heard,
                                    &self.alert_when(&alert, clock),
                                    alert.freq_hz,
                                );
                                ui.label(egui::RichText::new(line).monospace().color(fg));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button(txt().alert_dismiss).clicked() {
                                            dismiss = true;
                                        }
                                        if has_film
                                            && ui
                                                .button(txt().replay_btn)
                                                .on_hover_text(txt().replay_tip)
                                                .clicked()
                                        {
                                            film = true;
                                        }
                                        // one of the second opinion has no film: its place in the text
                                        if alert.second
                                            && ui
                                                .button(txt().alert_show)
                                                .on_hover_text(txt().alert_hist_tip)
                                                .clicked()
                                        {
                                            show = true;
                                        }
                                    },
                                );
                            },
                        );
                    });
            });
        self.banner_bottom = Some(shown.response.rect.bottom());
        if film {
            let ctx = ui.ctx().clone();
            self.open_replay(&ctx, Some(alert.t_end));
        }
        if show {
            // as a click on its row in the list
            self.alert_goto = Some((alert.channel, alert.t_end));
        }
        if dismiss {
            self.state.alert.dismiss_banner();
        }
    }
}

/// The list of the last alarms; returns the (channel, time) of a clicked row, so the caller can
/// scroll the transcript there. `films` is the button of the films beside the heading (FUNC5.5). With `hide_empty` (the narrow window, where the list shares the panel of the callsigns) an empty list
/// takes no place (RU6-1).
pub fn alert_history(
    ui: &mut egui::Ui,
    alerts: &AlertCenter,
    theme: &Theme,
    hide_empty: bool,
    films: &mut crate::replay_ui::ReplayLink,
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
                // the time of the callsign itself: a paragraph can be minutes long (T67.46a)
                let clock = match a.utc_word_unix_s() {
                    Some(u) => utc_hms(u),
                    None => crate::recording::mmss(a.t_start),
                };
                // one line, as the page's list: the kind as a sign, then the sentence of the banner in the language of the window
                // (its quotation marks too), the kind in words in the tooltip (L8-d5, L8-b21); at the end whose reading it is (T67.16)
                let mut line = format!(
                    "{} {}",
                    match a.kind {
                        OwnCallKind::Exact => "●",
                        OwnCallKind::Near => "◐",
                        OwnCallKind::Partial => "○",
                    },
                    alert_line_text(&a.heard, &clock, a.freq_hz)
                );
                if a.second {
                    line = format!("{line} · {}", txt().rev_second);
                }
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
    films.button_at(ui, head.header_response.rect);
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
        let d = cw_testkit::temp_dir().join(format!("cw-app-alert-ui-{}", std::process::id()));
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
                second: false,
            },
            None,
            1.0,
        );
    }

    /// All the text a frame of `f` draws.
    fn drawn_text(a: &mut CwApp, f: impl Fn(&mut CwApp, &mut egui::Ui)) -> String {
        let ctx = egui::Context::default();
        let texts = drawn_texts(a, &ctx, Vec::new(), f);
        texts.into_iter().map(|t| t.0 + "\n").collect()
    }

    /// The texts that a frame of `f` draws, each with its middle.
    fn drawn_texts(
        a: &mut CwApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        f: impl Fn(&mut CwApp, &mut egui::Ui),
    ) -> Vec<(String, egui::Pos2)> {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(t) => {
                    let at = t.visual_bounding_rect().center();
                    out.push((t.galley.text().to_string(), at));
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| f(a, ui));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &out.shapes {
            collect(&c.shape, &mut texts);
        }
        texts
    }

    /// T67.16: an alarm of the second opinion comes seconds after the callsign was sent: the banner and the bar say how long ago, a button leads to the place
    /// in the text, and its row in the list says whose reading it is. An alarm of the first reading is as it was.
    #[test]
    fn t6716_an_alarm_of_the_second_opinion_says_how_late_it_is_and_leads_to_its_place() {
        for second in [false, true] {
            let mut a = app(|_| Err("no device".into()));
            a.extra.side_card = "exchange".into();
            a.ui_time_s = 2.0;
            a.state.stream_time_s = 17.2;
            register(&mut a, OwnCallKind::Exact);
            if second {
                let mut hit = a.state.alert.history().next().unwrap().clone();
                hit.second = true;
                a.state.alert.dismiss_banner();
                a.state.alert = Default::default();
                a.configure_alerts();
                let hit = crate::alert::PendingHit {
                    hit: OwnCallHit {
                        kind: hit.kind,
                        channel: 3,
                        t_start: hit.t_start,
                        t_end: hit.t_end,
                        heard: hit.heard,
                        cost: 0.0,
                    },
                    freq_hz: hit.freq_hz,
                    watched: None,
                    t_para: hit.t_para,
                    second: true,
                };
                assert!(a.state.alert.register(hit, None, 1.0));
            }
            let ctx = egui::Context::default();
            let banner = |a: &mut CwApp, events: Vec<egui::Event>| {
                drawn_texts(a, &ctx, events, |a, ui| a.alert_banner(ui))
            };
            // (the first frame of an area is not painted)
            banner(&mut a, Vec::new());
            let texts = banner(&mut a, Vec::new());
            let line = |when: &str| alert_line_text("SP9XYZ", when, 600.0);
            let has = |t: &str| texts.iter().any(|x| x.0 == t);
            assert_eq!(has(&line("15 s temu")), second, "{texts:?}");
            assert_eq!(has(&line("00:01")), !second, "{texts:?}");
            let shown = a.state.alert.history().next().unwrap().clone();
            let bar = a.alert_when(&shown, "00:02".into());
            assert_eq!(bar, if second { "15 s temu" } else { "00:02" });
            let row = drawn_text(&mut a, |a, ui| a.side_panel(ui));
            // the time of the callsign, not of the paragraph it is in, which began at 0.5 s (T67.46a)
            assert!(row.contains(&line("00:01")), "{row}");
            let end = format!("600 Hz · {}", txt().rev_second);
            assert_eq!(row.contains(&end), second, "{row}");
            let button = texts.iter().find(|t| t.0 == txt().alert_show);
            assert_eq!(button.is_some(), second);
            let Some((_, at)) = button.cloned() else {
                continue;
            };
            let press = |pressed: bool| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            banner(&mut a, vec![egui::Event::PointerMoved(at)]);
            banner(&mut a, vec![press(true)]);
            assert_eq!(a.alert_goto, None);
            banner(&mut a, vec![press(false)]);
            assert_eq!(a.alert_goto, Some((3, 2.0)), "as a click on its row");
            assert!(a.state.alert.banner_at(2.0).is_some(), "it stays");
        }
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

    /// FUNC7.7: headphones pulled out during a contest and put back later.
    #[test]
    fn a_lost_output_is_opened_again_at_the_next_alarms() {
        static PLUGGED: Mutex<bool> = Mutex::new(true);
        static PLAYED: Mutex<u32> = Mutex::new(0);
        struct Headphones;
        impl Sounder for Headphones {
            fn play(&mut self, _: BeepPattern, _: f32) {
                *PLAYED.lock().unwrap() += 1;
            }
            fn error(&self) -> Option<String> {
                (!*PLUGGED.lock().unwrap()).then(|| "gone".into())
            }
        }
        let mut a = app(|_| {
            if *PLUGGED.lock().unwrap() {
                Ok(Box::new(Headphones))
            } else {
                Err("no output device".into())
            }
        });
        let alarm = |a: &mut CwApp| {
            a.play_beep(OwnCallKind::Exact);
            *PLAYED.lock().unwrap()
        };
        assert_eq!(alarm(&mut a), 1);
        *PLUGGED.lock().unwrap() = false;
        a.drain_while_hidden(&egui::Context::default());
        assert_eq!(a.banner_errors()[0].text, txt().sound_lost_note, "at once");
        a.close_error_banner();
        assert_eq!(alarm(&mut a), 1);
        assert!(a.visible_errors().is_empty(), "closed is closed");
        assert_eq!(a.sound_error.as_deref(), Some("no output device"), "said");
        *PLUGGED.lock().unwrap() = true;
        assert_eq!(alarm(&mut a), 2, "back again");
        assert!(a.sound_error.is_none());
        *PLUGGED.lock().unwrap() = false;
        a.check_sounder();
        assert_eq!(
            a.visible_errors()[0].text,
            txt().sound_lost_note,
            "the second loss is said too"
        );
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

    /// FUNC7.6: a minimized window gets only `App::logic`: the alarm beeps then, not when the window comes back.
    #[test]
    fn the_alarm_beeps_while_the_window_is_hidden() {
        static PLAYED: Mutex<u32> = Mutex::new(0);
        struct Count;
        impl Sounder for Count {
            fn play(&mut self, _: BeepPattern, _: f32) {
                *PLAYED.lock().unwrap() += 1;
            }
        }
        let mut a = app(|_| Ok(Box::new(Count)));
        let ctx = egui::Context::default();
        a.ui_clock = (
            std::time::Instant::now() - std::time::Duration::from_secs(60),
            5.0,
        );
        register(&mut a, OwnCallKind::Exact);
        a.drain_while_hidden(&ctx);
        assert_eq!(*PLAYED.lock().unwrap(), 1);
        assert!(a.ui_time_s >= 65.0, "the clock goes on: {}", a.ui_time_s);
        a.alert_attention(&ctx);
        assert_eq!(*PLAYED.lock().unwrap(), 1, "once for one alarm");
    }

    /// The button of the banner says "(Esc)": the key puts the banner away and does nothing else in that frame.
    #[test]
    fn esc_puts_the_banner_away_as_its_button_says() {
        let mut a = app(|_| Err("no device".into()));
        a.ui_time_s = 2.0;
        register(&mut a, OwnCallKind::Exact);
        a.ui_error = Some("no input".into());
        let ctx = egui::Context::default();
        // whether the key is still there for something else
        let esc = |a: &mut CwApp| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut left = false;
            let mut out = ctx.run_ui(input, |ui| {
                a.handle_shortcuts(ui.ctx());
                left = ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
            out.textures_delta.clear();
            left
        };
        assert!(!esc(&mut a));
        assert!(a.state.alert.banner_at(2.0).is_none(), "the alarm");
        assert!(!a.visible_errors().is_empty(), "the error waited behind it");
        assert!(!esc(&mut a));
        assert!(a.visible_errors().is_empty(), "then the error");
        assert!(esc(&mut a), "then the key is free");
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
            second: false,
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

    /// T67.16: the alarm for a callsign that the first reading did not have names the second opinion.
    #[test]
    fn the_title_says_when_only_the_second_opinion_has_the_callsign() {
        for watched in [None, Some("3Y0J")] {
            let first = alert(OwnCallKind::Exact, watched);
            let second = cw_lang::alert::Alert {
                second: true,
                ..first.clone()
            };
            let title = format!("{} ({})", alert_title(&first), txt().rev_second);
            assert_eq!(alert_title(&second), title);
        }
    }
}
