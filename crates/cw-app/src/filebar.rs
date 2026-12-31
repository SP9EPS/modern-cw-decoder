//! The bar of the audio file (T55.6): Pause or Resume, ten seconds back and forward, the slider of the place in the file and its time.
//! The page has the same row (`#file-progress`): the same buttons, the same words. It shows while a file plays and after it, until a
//! capture starts or the file is put away: a file stopped half way waits there for Start (T62.2).

use crate::app::{CwApp, FileResume};
use crate::strings::s as txt;
use cw_engine::FileControl;

/// The jump of the buttons, seconds.
pub(crate) const JUMP_S: f64 = 10.0;

/// `m:ss` (or `h:mm:ss` from an hour on) as the page writes the time of a file.
pub(crate) fn clock(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What the user did in the bar in one frame.
#[derive(Default)]
struct Acts {
    toggle_pause: bool,
    jump_s: Option<f64>,
    to_s: Option<f64>,
    close: bool,
}

impl CwApp {
    /// True when the bar of a file shows: a file plays, or one waits (stopped half way, or ended).
    pub(crate) fn file_bar_shown(&self) -> bool {
        self.file_ctl.is_some() || self.file_resume.is_some()
    }

    /// Draws the bar of the file and does what was asked in it.
    pub(crate) fn file_bar(&mut self, ui: &mut egui::Ui) {
        let playing = self.file_ctl.clone();
        // where the file is: from the control while it plays, else from the file that waits
        let (pos_s, dur_s, paused) = match (&playing, &self.file_resume) {
            (Some(c), _) => (c.position_s(), c.duration_s(), c.is_paused()),
            (None, Some(r)) => {
                let rate = f64::from(r.rate.max(1));
                (r.frame as f64 / rate, r.total as f64 / rate, false)
            }
            (None, None) => return,
        };
        let mut acts = Acts::default();
        ui.horizontal(|ui| {
            // a drag shows where the jump goes; the jump is made when the slider is let go
            let shown = self.file_scrub.unwrap_or(pos_s);
            let pause = ui.add_enabled(
                playing.is_some(),
                egui::Button::new(if paused {
                    txt().file_resume
                } else {
                    txt().file_pause
                }),
            );
            let pause = pause.on_hover_text(txt().file_pause_tip);
            if pause.clicked() {
                acts.toggle_pause = true;
            }
            if ui
                .button(txt().file_back)
                .on_hover_text(txt().file_back_tip)
                .clicked()
            {
                acts.jump_s = Some(-JUMP_S);
            }
            let mut value = shown;
            // the slider takes the room the buttons after it leave, as on the page (the rail is `slider_width`, not the size given
            // to `add_sized`: with the default 100 px the bar had a gap in the middle)
            let time_text = format!("{} / {}", clock(shown), clock(dur_s));
            let after = trailing_width(ui, &time_text, playing.is_none());
            ui.spacing_mut().slider_width = (ui.available_width() - after).max(60.0);
            let slider = ui.add(
                egui::Slider::new(&mut value, 0.0..=dur_s.max(0.1))
                    .show_value(false)
                    .trailing_fill(true),
            );
            if slider.changed() {
                self.file_scrub = Some(value);
            }
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                acts.to_s = Some(value);
                self.file_scrub = None;
            }
            if ui
                .button(txt().file_fwd)
                .on_hover_text(txt().file_fwd_tip)
                .clicked()
            {
                acts.jump_s = Some(JUMP_S);
            }
            ui.label(egui::RichText::new(time_text).monospace());
            // a file that waits can be put away (Start is the capture again); while it plays, Stop comes first
            if playing.is_none() && ui.button(txt().iq_close).clicked() {
                acts.close = true;
            }
        });
        self.apply_file_acts(acts, playing.as_ref());
    }

    /// The pause, the jump and the close of the bar.
    fn apply_file_acts(&mut self, acts: Acts, playing: Option<&FileControl>) {
        // a jump in the file is another place in time: the live picture comes back (FUNC8.5)
        if acts.jump_s.is_some() || acts.to_s.is_some() {
            self.back_live();
        }
        if let Some(ctl) = playing {
            if acts.toggle_pause {
                ctl.pause(!ctl.is_paused());
            }
            if let Some(d) = acts.jump_s {
                ctl.seek_by(d);
            }
            if let Some(to) = acts.to_s {
                ctl.seek_to((to * f64::from(self.source_rate.unwrap_or(1))) as u64);
            }
        } else if let Some(r) = self.file_resume.as_mut() {
            let rate = f64::from(r.rate.max(1));
            let now = r.frame as f64 / rate;
            // a jump moves the place Start goes on from; at the end it is done, and a jump back makes it Start's file again
            let to = match (acts.to_s, acts.jump_s) {
                (Some(to), _) => Some(to),
                (None, Some(d)) => Some(now + d),
                _ => None,
            };
            if let Some(to) = to {
                set_place(r, to);
            }
            if acts.close {
                self.close_waiting_file();
            }
        }
    }
}

/// The width of what follows the slider in the bar: `+10 s`, the time and, for a file that waits, "Close file" (with the gaps).
fn trailing_width(ui: &egui::Ui, time_text: &str, waiting: bool) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let pad = 2.0 * ui.spacing().button_padding.x;
    let text_w = |text: &str, style: egui::TextStyle| {
        ui.painter()
            .layout_no_wrap(
                text.to_owned(),
                style.resolve(ui.style()),
                egui::Color32::WHITE,
            )
            .size()
            .x
    };
    let mut w = gap + text_w(txt().file_fwd, egui::TextStyle::Button) + pad;
    w += gap + text_w(time_text, egui::TextStyle::Monospace);
    if waiting {
        w += gap + text_w(txt().iq_close, egui::TextStyle::Button) + pad;
    }
    // a little room so that the last item is never pushed past the edge by rounding
    w + gap
}

impl CwApp {
    /// Puts the file that waits for Start away; when it is being read already, that is given up too (T44.42).
    pub(crate) fn close_waiting_file(&mut self) {
        self.file_resume = None;
        self.reading = None;
    }
}

/// Puts the waiting file at `seconds` (not before its start, not past its end).
fn set_place(r: &mut FileResume, seconds: f64) {
    let frame = (seconds.max(0.0) * f64::from(r.rate.max(1))) as u64;
    r.frame = frame.min(r.total);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_time_is_written_as_the_page_writes_it() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(4.9), "0:04");
        assert_eq!(clock(61.0), "1:01");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(f64::NAN), "0:00");
        assert_eq!(clock(-3.0), "0:00");
    }

    #[test]
    fn the_bar_fills_the_window_width_and_stays_inside_it() {
        // UX review 2026-12-16: the slider was 100 px whatever the window, with a gap before `+10 s`
        let dir = cw_testkit::temp_dir().join(format!("cw-app-filebar-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        for width in [800.0_f32, 1366.0] {
            let mut app = CwApp::with_settings(
                crate::settings::Settings::default(),
                dir.join("settings.json"),
            );
            app.file_resume = Some(FileResume {
                path: PathBuf::from("a.wav"),
                frame: 8000,
                total: 560_000,
                rate: 8000,
                offer: false,
            });
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut used = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    app.file_bar(ui);
                    used = ui.min_rect();
                    // what the slider leaves for the items after it: "Close file" only while the file waits
                    let playing = trailing_width(ui, "0:01 / 1:10", false);
                    let waiting = trailing_width(ui, "0:01 / 1:10", true);
                    assert!(playing > 60.0 && playing < 300.0, "{playing}");
                    assert!(waiting > playing + 40.0, "{waiting} vs {playing}");
                },
            );
            out.textures_delta.clear();
            let avail = width - 2.0 * 8.0; // the panel margin of egui
            assert!(
                used.right() <= width + 0.5,
                "{width}: the bar ends at {}",
                used.right()
            );
            assert!(
                used.width() > 0.9 * avail,
                "{width}: the bar is {} wide",
                used.width()
            );
        }
    }

    #[test]
    fn the_status_time_of_a_waiting_file_is_its_place_not_zero() {
        // UX decision D4 (T57.1): after Stop in the middle of a file the bar says where Start goes on from
        let dir =
            cw_testkit::temp_dir().join(format!("cw-app-filebar-time-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        let mut r = FileResume {
            path: PathBuf::from("a.wav"),
            frame: 9 * 8000,
            total: 560_000,
            rate: 8000,
            offer: false,
        };
        app.file_resume = Some(r.clone());
        let t = app.time_status_text();
        assert!(t.contains("9.0") || t.contains("9,0"), "{t}");
        // a file that was played to its end does not wait: the time is the session's again
        r.frame = r.total;
        app.file_resume = Some(r);
        assert!(
            !app.time_status_text().contains("70"),
            "{}",
            app.time_status_text()
        );
    }

    #[test]
    fn a_jump_in_the_file_brings_the_live_picture_back() {
        let mut b = crate::wf_zoom::tests::Bench::new("filebar-jump");
        crate::wf_zoom::tests::play(&mut b.app, &[700.0], 20.0);
        for (jump_s, to_s) in [(Some(10.0), None), (None, Some(3.0))] {
            b.app.file_resume = Some(FileResume {
                path: PathBuf::from("a.wav"),
                frame: 8000,
                total: 560_000,
                rate: 8000,
                offer: false,
            });
            b.app.back_stop();
            assert!(b.app.past_end().is_some());
            let acts = Acts {
                jump_s,
                to_s,
                ..Default::default()
            };
            b.app.apply_file_acts(acts, None);
            assert!(b.app.past_end().is_none(), "{jump_s:?} {to_s:?}");
        }
        // the other buttons of the bar leave it
        b.app.back_stop();
        b.app.apply_file_acts(Acts::default(), None);
        assert!(b.app.past_end().is_some());
    }

    #[test]
    fn a_waiting_file_is_moved_within_its_length() {
        let mut r = FileResume {
            path: PathBuf::from("a.wav"),
            frame: 8000,
            total: 80_000,
            rate: 8000,
            offer: false,
        };
        set_place(&mut r, 5.0);
        assert_eq!(r.frame, 40_000);
        assert!(!r.ended());
        set_place(&mut r, -4.0);
        assert_eq!(r.frame, 0);
        set_place(&mut r, 99.0);
        assert_eq!(r.frame, 80_000);
        assert!(r.ended());
    }
}
