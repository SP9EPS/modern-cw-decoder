//! The reception-state indicator (T51.2): one of five states, and the recording beside it. The definition (thresholds, order) is
//! in `docs/QUESTIONS.md` (2026-12-15) and `docs/SPEC.md`; the page has the same function in `web/rxstate.js` and the same vectors.

use crate::strings::s as txt;

/// Seconds of stream time without a decoded character after which a live input is "waiting for signal".
pub const WAIT_S: f64 = 10.0;

/// What the program knows about the input, as the indicator reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RxInputs {
    /// Something runs: the engine or the band scanner.
    pub running: bool,
    /// The signal comes from a file (WAV or IQ), not from the sound card or an SDR.
    pub file: bool,
    /// The overload light of the input is on (peak above -1 dBFS in the last 2 s, or the SDR's own light).
    pub overload: bool,
    /// Seconds of stream time since the later of the session start and the last decoded character; 0 before the stream has begun.
    pub quiet_s: f64,
    /// The stream has begun (a first status event arrived).
    pub started: bool,
}

/// The state of reception.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RxState {
    /// Nothing runs.
    Stopped,
    /// A file plays.
    File,
    /// A live input is overloaded.
    Overload,
    /// A live input runs and nothing was decoded for [`WAIT_S`] seconds (or the stream has not begun).
    Waiting,
    /// A live input runs and text comes.
    Receiving,
}

/// The state for the inputs: the first matching condition of the list in the definition.
pub fn rx_state(i: &RxInputs) -> RxState {
    if !i.running {
        RxState::Stopped
    } else if i.file {
        RxState::File
    } else if i.overload {
        RxState::Overload
    } else if !i.started || i.quiet_s >= WAIT_S {
        RxState::Waiting
    } else {
        RxState::Receiving
    }
}

/// The symbol that goes before the word, so the state does not depend on the colour alone.
pub fn rx_symbol(s: RxState) -> &'static str {
    match s {
        RxState::Stopped => "○",
        RxState::File => "▶",
        RxState::Overload => "▲",
        RxState::Waiting => "◐",
        RxState::Receiving => "●",
    }
}

/// Diameter of the round symbols as a share of the font size (T51.9): `●` of the fonts and the painted `◐` have this ink size, so that
/// all five symbols stand at one size whatever font the glyph comes from.
pub const SYMBOL_DIAMETER: f32 = 0.7;

/// Draws the symbol of `s` at the font size `size` in `colour` (T51.9). The glyphs `○ ● ▲ ▶` come from the fonts; `◐` is painted (circle
/// outline with the left half filled) in the box of a `●`, because the fallback font draws it as a small crescent in some systems.
pub fn symbol_ui(
    ui: &mut egui::Ui,
    s: RxState,
    colour: egui::Color32,
    size: f32,
) -> egui::Response {
    if s != RxState::Waiting {
        return ui.label(egui::RichText::new(rx_symbol(s)).color(colour).size(size));
    }
    let font = egui::FontId::proportional(size);
    let box_w = ui.fonts_mut(|f| f.layout_no_wrap("\u{25cf}".into(), font, colour).size().x);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(
            box_w,
            ui.text_style_height(&egui::TextStyle::Body).max(size),
        ),
        egui::Sense::hover(),
    );
    let r = SYMBOL_DIAMETER * size / 2.0;
    let c = rect.center();
    let stroke = egui::Stroke::new((size * 0.09).max(1.0), colour);
    let painter = ui.painter();
    painter.circle_stroke(c, r - stroke.width / 2.0, stroke);
    let half: Vec<egui::Pos2> = (0..=16)
        .map(|i| {
            let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 16.0;
            c + egui::vec2(a.cos(), -a.sin()) * (r - stroke.width / 2.0)
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(
        half,
        colour,
        egui::Stroke::NONE,
    ));
    response
}

/// The word of a state in the language of the window.
pub fn rx_word(s: RxState) -> &'static str {
    match s {
        RxState::Stopped => txt().rx_stopped,
        RxState::File => txt().rx_file,
        RxState::Overload => txt().rx_overload,
        RxState::Waiting => txt().rx_waiting,
        RxState::Receiving => txt().rx_receiving,
    }
}

/// The hover text of a state: what it means and what to do.
pub fn rx_tip(s: RxState) -> &'static str {
    match s {
        RxState::Stopped => txt().rx_stopped_tip,
        RxState::File => txt().rx_file_tip,
        RxState::Overload => txt().rx_overload_tip,
        RxState::Waiting => txt().rx_waiting_tip,
        RxState::Receiving => txt().rx_receiving_tip,
    }
}

/// The recording beside the state: `● Recording 01:23` (the time of the recording, mm:ss).
pub fn rec_label(seconds: f64) -> String {
    format!("● {} {}", txt().recording, crate::recording::mmss(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(overload: bool, quiet_s: f64, started: bool) -> RxInputs {
        RxInputs {
            running: true,
            file: false,
            overload,
            quiet_s,
            started,
        }
    }

    /// The vectors the page's `web/rxstate.js` is tested with (`tools/web/test-rxstate.mjs` has the same list).
    #[test]
    fn the_states_follow_the_definition() {
        let stopped = RxInputs {
            running: false,
            file: false,
            overload: true,
            quiet_s: 99.0,
            started: true,
        };
        assert_eq!(rx_state(&stopped), RxState::Stopped);
        let file = RxInputs {
            running: true,
            file: true,
            overload: true,
            quiet_s: 99.0,
            started: true,
        };
        assert_eq!(
            rx_state(&file),
            RxState::File,
            "a file's overload is not a state"
        );
        assert_eq!(rx_state(&live(true, 99.0, true)), RxState::Overload);
        assert_eq!(rx_state(&live(false, 0.0, false)), RxState::Waiting);
        assert_eq!(rx_state(&live(false, 9.9, true)), RxState::Receiving);
        assert_eq!(rx_state(&live(false, 10.0, true)), RxState::Waiting);
        assert_eq!(rx_state(&live(false, 0.0, true)), RxState::Receiving);
    }

    #[test]
    fn every_state_has_a_symbol_a_word_and_a_tip() {
        use RxState::*;
        let all = [Stopped, File, Overload, Waiting, Receiving];
        for s in all {
            assert!(!rx_symbol(s).is_empty() && !rx_word(s).is_empty() && !rx_tip(s).is_empty());
        }
        let symbols: std::collections::HashSet<_> = all.iter().map(|&s| rx_symbol(s)).collect();
        assert_eq!(
            symbols.len(),
            5,
            "the symbols differ, so colour is not the only cue"
        );
    }

    #[test]
    fn the_recording_label_has_the_counter() {
        assert!(rec_label(83.0).ends_with("01:23"), "{}", rec_label(83.0));
        assert!(rec_label(0.0).starts_with('●'));
    }

    /// T51.9: the five symbols stand at one size: the painted half circle takes the box of `●` and its ink is the size of the filled circle.
    #[test]
    fn the_half_circle_has_the_box_of_the_filled_one() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut sizes = std::collections::HashMap::new();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 100.0),
                )),
                ..Default::default()
            };
            let mut full = ctx.run_ui(input, |ui| {
                for s in [RxState::Receiving, RxState::Waiting, RxState::Overload] {
                    let r = symbol_ui(ui, s, egui::Color32::WHITE, 13.0);
                    sizes.insert(s as u8, r.rect.size());
                }
            });
            full.textures_delta.clear();
        }
        let filled = sizes[&(RxState::Receiving as u8)];
        let half = sizes[&(RxState::Waiting as u8)];
        assert!(
            (filled.x - half.x).abs() < 0.5,
            "the same width: {filled:?} {half:?}"
        );
        assert!(SYMBOL_DIAMETER * 13.0 <= half.x, "the circle fits its box");
    }
}
