//! "My callsign" in the bars of the window (T24.2): always visible, edited in place.
//! One source of truth: `Settings::my_call`, changed through the same `change` as the
//! settings window, so the alarm follows at once.

use crate::app::CwApp;
use crate::settings_ui::Setting;
use crate::strings::s as txt;
use cw_engine::valid_call;

/// Narrowest window (points) in which the bar mode offers editing; narrower: display only.
pub const BAR_EDIT_MIN_WIDTH: f32 = 480.0;

/// What a typed callsign becomes when committed: trimmed and upper case; empty switches the
/// alarm off; text with white space inside or that is not a callsign is refused (`None`).
pub fn commit_my_call(input: &str) -> Option<String> {
    let call = input.trim().to_uppercase();
    if call.is_empty() {
        return Some(call);
    }
    if call.chars().any(char::is_whitespace) {
        return None;
    }
    valid_call(&call).then_some(call)
}

/// Memory key of the width of the callsign label (the field that replaces it has the same width).
fn label_width_id() -> egui::Id {
    egui::Id::unique("my-call-label-width")
}

/// The id of the callsign field: the same wherever the bar puts it, so that a new layout does not lose its focus.
pub(crate) fn edit_id() -> egui::Id {
    egui::Id::unique("my-call-edit")
}

impl CwApp {
    /// Saves a callsign typed in a bar: the same `change` as the settings window (so the
    /// settings file and the alarm follow at once). A refused text changes nothing.
    pub(crate) fn save_my_call(&mut self, input: &str) -> bool {
        match commit_my_call(input) {
            Some(call) => {
                self.change(Setting::MyCall(call));
                true
            }
            None => false,
        }
    }

    /// Draws the callsign: big letters (or the invitation when empty); a click turns it into a
    /// text field, Enter saves, Esc or a click elsewhere goes back. `compact` is the bar mode:
    /// small type, and editing only when the window is wide enough.
    pub(crate) fn my_call_widget(&mut self, ui: &mut egui::Ui, compact: bool) {
        self.my_call_widget_sized(ui, compact, crate::compact::BAR_SMALL_PT);
    }

    /// [`Self::my_call_widget`] with the size of the type in the bar mode (`compact_pt`, points): the one-row bar has the small
    /// size, the second row of the two-row bar has the size of the other items of that row (U22).
    pub(crate) fn my_call_widget_sized(
        &mut self,
        ui: &mut egui::Ui,
        compact: bool,
        compact_pt: f32,
    ) {
        let can_edit = !compact || ui.ctx().content_rect().width() >= BAR_EDIT_MIN_WIDTH;
        if let Some(mut text) = self.my_call_edit.take() {
            let bad = commit_my_call(&text).is_none();
            // the field has the width of the label it replaces (at least what a callsign needs), so that the bar does not
            // change its width, wrap or drop a part when it opens (L8-F1)
            let slot = ui
                .ctx()
                .data(|d| d.get_temp::<f32>(label_width_id()))
                .unwrap_or(80.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(edit_id())
                    .hint_text(txt().my_call_hint)
                    .desired_width(if compact { 80.0 } else { slot.max(64.0) })
                    .text_color(if bad {
                        self.theme.error
                    } else {
                        self.theme.text
                    }),
            );
            crate::topbar::report(ui, "call", r.rect);
            if self.my_call_fresh {
                // asked again until it has had the focus once: the bar may be laid out again in between (L8-F1)
                r.request_focus();
                if r.has_focus() {
                    self.my_call_fresh = false;
                }
            }
            let (enter, esc) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            let r = if bad {
                r.on_hover_text(txt().my_call_invalid)
            } else {
                r
            };
            if esc {
                // back to the saved value
            } else if r.lost_focus() {
                // Enter, Tab or a click elsewhere saves a callsign that is valid (L8-b3, as the page does); a text that is
                // not one stays in the field in red after Enter, and is put away by Tab or a click, which must not trap the
                // keyboard
                match self.save_my_call(&text) {
                    true => {}
                    false if enter => {
                        self.my_call_edit = Some(text);
                        self.my_call_fresh = true;
                    }
                    false => {}
                }
            } else if r.has_focus() || self.my_call_fresh {
                self.my_call_edit = Some(text);
            }
            return;
        }
        let call = self.extra.my_call.trim().to_uppercase();
        let (label, tip) = if call.is_empty() {
            // a listener without a callsign is not asked for one in the colour of a warning (PL-7)
            let colour = if self.extra.listen_only {
                self.theme.text_dim
            } else {
                self.theme.warn
            };
            let mut t = egui::RichText::new(txt().my_call_invite).color(colour);
            if compact {
                t = t.size(compact_pt);
            }
            (t, txt().my_call_tip)
        } else {
            let t = egui::RichText::new(&call).strong().color(self.theme.text);
            (
                if compact {
                    t.size(compact_pt)
                } else {
                    t.size(18.0)
                },
                txt().my_call_tip,
            )
        };
        let r = ui
            .add(egui::Label::new(label).sense(egui::Sense::click()))
            .on_hover_text(tip);
        crate::theme::focus_ring(ui, &r);
        ui.ctx()
            .data_mut(|d| d.insert_temp(label_width_id(), r.rect.width()));
        crate::topbar::report(ui, "call", r.rect);
        if can_edit {
            let r = r.on_hover_cursor(egui::CursorIcon::Text);
            if r.clicked() {
                self.my_call_edit = Some(call);
                self.my_call_fresh = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert::AlertState;
    use crate::settings::Settings;
    use cw_engine::EngineEvent;

    #[test]
    fn a_committed_callsign_is_upper_case_and_valid() {
        assert_eq!(commit_my_call(" sp9xyz "), Some("SP9XYZ".to_string()));
        assert_eq!(commit_my_call("dl1abc/p"), Some("DL1ABC/P".to_string()));
        assert_eq!(
            commit_my_call("   "),
            Some(String::new()),
            "empty = alarm off"
        );
        assert_eq!(commit_my_call("sp9 xyz"), None, "no spaces inside");
        assert_eq!(commit_my_call("hello"), None, "not a callsign");
        assert_eq!(commit_my_call("12"), None);
    }

    fn app() -> CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-mycall-bar-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        CwApp::with_settings(Settings::default(), d.join("settings.json"))
    }

    fn hear(a: &mut CwApp, text: &str) -> usize {
        a.state.apply(EngineEvent::Status {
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
        for (i, c) in text.chars().enumerate() {
            a.state.apply(EngineEvent::Char {
                channel: 0,
                ch: cw_core::decoder::DecodedChar::new(
                    cw_core::token::encode(&c.to_string()).unwrap()[0],
                    2.0 + 0.1 * i as f64,
                    0.9,
                ),
            });
        }
        a.state.alert.take_pending().len()
    }

    #[test]
    fn the_callsign_of_the_second_row_has_the_size_of_the_row_and_not_the_small_one() {
        // U22: 11 points next to 14 points was a callsign smaller than the speed and the level beside it
        let width = |compact: bool, pt: f32| {
            let mut a = app();
            assert!(a.save_my_call("sp9xyz"));
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 120.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.horizontal(|ui| a.my_call_widget_sized(ui, compact, pt));
                },
            );
            out.textures_delta.clear();
            ctx.data(|d| d.get_temp::<f32>(label_width_id()))
                .expect("the width of the label was kept")
        };
        let small = width(true, crate::compact::BAR_SMALL_PT);
        let row2 = width(true, crate::compact::BAR_ROW2_PT);
        assert!(
            row2 > small * 1.15,
            "{row2} against {small}: the second row draws its callsign larger"
        );
        // the one-row bar keeps the small size
        assert!((width(true, crate::compact::BAR_SMALL_PT) - small).abs() < 0.01);
    }

    #[test]
    fn the_bar_changes_the_setting_and_the_alarm_without_a_restart() {
        let mut a = app();
        assert_eq!(a.state.alert.state(), AlertState::Off);
        assert!(a.save_my_call(" sp9xyz "));
        assert_eq!(a.extra.my_call, "SP9XYZ");
        assert_eq!(a.state.alert.state(), AlertState::Active);
        // the same setting the settings window shows and saves
        assert_eq!(a.current_settings().my_call, "SP9XYZ");
        assert_eq!(
            hear(&mut a, "SP9XYZ"),
            1,
            "the new callsign raises the alarm"
        );
        // a refused entry changes nothing
        assert!(!a.save_my_call("sp9 xyz"));
        assert!(!a.save_my_call("nonsense"));
        assert_eq!(a.extra.my_call, "SP9XYZ");
        assert_eq!(a.state.alert.state(), AlertState::Active);
        // empty switches the alarm off
        assert!(a.save_my_call(""));
        assert_eq!(a.state.alert.state(), AlertState::Off);
        assert_eq!(a.extra.my_call, "");
    }

    #[test]
    fn the_tracker_knows_the_own_call_whatever_card_is_drawn() {
        // L7-5: no card was drawn, yet the first event already finds the operator in the tracker
        let mut a = app();
        assert!(a.save_my_call("dl1abc"));
        a.apply_event(EngineEvent::Status {
            stream_time_s: 1.0,
            channels: Vec::new(),
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
        assert_eq!(a.state.exch.own_call(), Some("DL1ABC"));
        assert!(a.save_my_call(""));
        a.apply_event(EngineEvent::Status {
            stream_time_s: 2.0,
            channels: Vec::new(),
            recording_s: None,
            input_peak_dbfs: -120.0,
        });
        assert_eq!(a.state.exch.own_call(), None);
    }

    #[test]
    fn the_tracker_knows_the_countries_whatever_card_is_drawn() {
        // T67.18: both stations are in zone 14, so only their countries tell that the second 14 is the number of DK5AB and not the
        // repeat of the first
        let table = "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\n";
        let table = std::sync::Arc::new(cw_lang::cty::CtyTable::parse(table).expect("a table"));
        for (cty, want) in [(None, None), (Some(table), Some("14"))] {
            let mut a = app();
            a.cty = cty;
            let format = cw_lang::exchange::ExchangeFormat::RstZone;
            a.state.exch.set_format(format);
            a.apply_event(EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 600.0,
                time_s: 0.0,
            });
            for (t0, text) in [
                (1.0, "CQ TEST DL1ABC TEST "),
                (8.0, "DK5AB DK5AB 5NN 14 5NN 14 TU "),
            ] {
                let letters = cw_core::token::encode(text).expect("tokens");
                for (i, token) in letters.into_iter().enumerate() {
                    let at = t0 + 0.1 * i as f64;
                    let ch = cw_core::decoder::DecodedChar::new(token, at, 0.9);
                    a.apply_event(EngineEvent::Char { channel: 0, ch });
                }
            }
            let caller = a.state.exch.areas(None).caller;
            assert_eq!(caller.call.as_deref(), Some("DK5AB"));
            let field = caller.exchange.and_then(|v| v.field);
            assert_eq!(field.as_deref(), want);
        }
    }
}
