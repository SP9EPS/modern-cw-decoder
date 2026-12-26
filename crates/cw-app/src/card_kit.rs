//! The parts the new cards of M66 are built of (T66.2): a card header that folds, a tile of a field, a chip, a segment, a row with the bar of a
//! group, and the frames of a fact and of a supposition. Every target is at least [`TOUCH_MIN`] (44 points) high; the colour of a group always
//! goes with its shape and its word. The twin of the page is `web/cardkit.js` (the same parts, the same sizes, the `.ck-*` rules of `style.css`).
//!
//! Nothing draws these parts before T66.3 (the Radar), so the module is `allow(dead_code)` until then; the tests draw every part and measure it.
#![allow(dead_code)]

use crate::theme::{Theme, TOUCH_MIN, WIDGET_RADIUS};
use cw_lang::sap::{Group, OUTSIDE_GLYPH};
use egui::{
    Align, Color32, CornerRadius, Layout, Rect, Response, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetText,
};

/// The size of the dashes of the frame of a supposition, points.
const DASH: f32 = 4.0;
/// The gap between two dashes, points.
const DASH_GAP: f32 = 3.0;
/// The width of the bar of a group in a row, points.
const BAR_W: f32 = 4.0;

/// A card header that folds its body: a heading (14 pt, strong) on a target of 44 points; returns whether the body is open after the click.
/// `open` is kept in the memory of `egui` under `id_source` and starts as `default_open`.
pub fn card_header(
    ui: &mut Ui,
    id_source: &str,
    title: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let id = ui.make_persistent_id(("card_kit_header", id_source));
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(id, default_open));
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), TOUCH_MIN), Sense::click());
    if response.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    let visuals = ui.style().interact(&response);
    let arrow = if open { "\u{25BE}" } else { "\u{25B8}" };
    ui.painter().text(
        egui::pos2(rect.left() + 4.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        arrow,
        egui::FontId::proportional(crate::theme::CARD_HEADING_PT),
        visuals.text_color(),
    );
    ui.painter().text(
        egui::pos2(rect.left() + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(crate::theme::CARD_HEADING_PT),
        visuals.text_color(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, title));
    if open {
        ui.scope(body);
    }
    open
}

/// A tile of a field: a small caption over the value, on a ground with an edge, at least 44 points high; clickable (a click copies or selects).
pub fn field_tile(ui: &mut Ui, theme: &Theme, caption: &str, value: &str) -> Response {
    let font = egui::FontId::monospace(18.0);
    let cap_font = egui::FontId::proportional(f32::from(theme.caption_pt));
    let galley_v = ui
        .painter()
        .layout_no_wrap(value.to_string(), font, theme.text);
    let galley_c = ui
        .painter()
        .layout_no_wrap(caption.to_string(), cap_font, theme.text_dim);
    let pad = 8.0;
    let w = galley_v.size().x.max(galley_c.size().x) + 2.0 * pad;
    let h = (galley_v.size().y + galley_c.size().y + 2.0 * pad).max(TOUCH_MIN);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w.max(TOUCH_MIN), h), Sense::click());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(WIDGET_RADIUS),
        theme.bg_widget,
        Stroke::new(1.0, theme.edge),
        StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(rect.left() + pad, rect.top() + pad),
        galley_c,
        theme.text_dim,
    );
    let below = rect.top() + pad + 14.0;
    painter.galley(egui::pos2(rect.left() + pad, below), galley_v, theme.text);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{caption}: {value}"))
    });
    response
}

/// A chip: a rounded toggle at least 44 points high and wide; `selected` is drawn with the callsign colour as its edge and a tint of it as its fill.
pub fn chip(ui: &mut Ui, theme: &Theme, text: impl Into<WidgetText>, selected: bool) -> Response {
    let text: WidgetText = text.into();
    let galley = text.into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let w = (galley.size().x + 24.0).max(TOUCH_MIN);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, TOUCH_MIN), Sense::click());
    let fill = if selected {
        crate::theme::mix(theme.bg_widget, theme.call, 0.22)
    } else {
        theme.bg_widget
    };
    let edge = if selected { theme.call } else { theme.edge };
    ui.painter().rect(
        rect,
        CornerRadius::same(22),
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let label = galley.text().to_string();
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, theme.text);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label));
    response
}

/// A segment of buttons (the plain group of the program, [`crate::group::pick`]) with a target of 44 points; returns the item picked this frame.
pub fn segment<T: Copy + PartialEq>(
    ui: &mut Ui,
    items: &[(T, WidgetText)],
    current: Option<T>,
) -> Option<T> {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = TOUCH_MIN;
        ui.spacing_mut().interact_size.x = TOUCH_MIN;
        crate::group::pick(ui, items, current)
    })
    .inner
}

/// The shape, the word and the colour of a group (`None`: outside the scoring), the way a row writes it: `◐ get ready`.
pub fn group_mark(theme: &Theme, group: Option<Group>, word: &str) -> RichText {
    let (glyph, colour) = match group {
        Some(g) => (g.glyph(), theme.group_color(g)),
        None => (OUTSIDE_GLYPH, theme.outside_color()),
    };
    RichText::new(format!("{glyph} {word}"))
        .strong()
        .color(colour)
}

/// A row with the bar of a group on its left: at least 44 points high, the bar in the colour of the group, then the shape, the word and the
/// content. Returns the response of the whole row (a click selects it).
pub fn group_row(
    ui: &mut Ui,
    theme: &Theme,
    group: Option<Group>,
    word: &str,
    content: impl FnOnce(&mut Ui),
) -> Response {
    let colour = group.map_or(theme.outside_color(), |g| theme.group_color(g));
    let width = ui.available_width();
    let inner = ui.allocate_ui_with_layout(
        egui::vec2(width, TOUCH_MIN),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(BAR_W + 8.0);
            ui.label(group_mark(theme, group, word));
            content(ui);
        },
    );
    let rect = Rect::from_min_size(
        inner.response.rect.min,
        egui::vec2(width, inner.response.rect.height().max(TOUCH_MIN)),
    );
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min, egui::vec2(BAR_W, rect.height())),
        CornerRadius::ZERO,
        colour,
    );
    ui.interact(rect, inner.response.id.with("row"), Sense::click())
}

/// A frame around what the words say (a fact: a solid frame) or around a conclusion (a supposition: a dashed frame, and the content in italics is the
/// caller's choice, see [`supposition_text`]).
pub fn evidence_frame<R>(
    ui: &mut Ui,
    theme: &Theme,
    supposition: bool,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let held = ui.painter().add(Shape::Noop);
    let inner = ui.scope(content);
    let rect = inner.response.rect.expand(6.0);
    let stroke = Stroke::new(1.0, theme.edge);
    if supposition {
        let corners = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ];
        ui.painter().set(
            held,
            Shape::Vec(Shape::dashed_line(&corners, stroke, DASH, DASH_GAP)),
        );
    } else {
        ui.painter().set(
            held,
            Shape::rect_stroke(
                rect,
                CornerRadius::same(WIDGET_RADIUS),
                stroke,
                StrokeKind::Inside,
            ),
        );
    }
    inner.inner
}

/// The frame of a card of the side panel (the mock-ups of M66: a rounded panel a step lighter than the panel ground, a quiet edge,
/// 12 points of margin).
pub fn card_frame(theme: &Theme) -> egui::Frame {
    egui::Frame::new()
        .fill(crate::theme::mix(theme.bg_panel, theme.bg_widget, 0.22))
        .stroke(Stroke::new(1.0, theme.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
}

/// The outline of `rect` in dashes (the frame of a supposition and of a station outside the scoring).
pub fn dashed_rect(painter: &egui::Painter, rect: Rect, stroke: Stroke) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.add(Shape::Vec(Shape::dashed_line(
        &corners, stroke, DASH, DASH_GAP,
    )));
}

/// A small framed word (a reason, a pill of an event): the frame is part of the size, so two of them in a row never touch; a supposition has a
/// dashed frame. Not a target: it is read, not pressed (its tooltip is the caller's).
pub fn tag(ui: &mut Ui, text: RichText, edge: Color32, dashed: bool, round: bool) -> Response {
    let galley = WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.0, 2.0);
    let (rect, response) = ui.allocate_exact_size(galley.size() + 2.0 * pad, Sense::hover());
    let stroke = Stroke::new(1.0, edge);
    if dashed {
        dashed_rect(ui.painter(), rect.shrink(0.5), stroke);
    } else {
        let r = if round {
            (rect.height() / 2.0) as u8
        } else {
            4
        };
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(r), stroke, StrokeKind::Inside);
    }
    let colour = ui.visuals().text_color();
    ui.painter().galley(rect.min + pad, galley, colour);
    response
}

/// The text of a supposition: italic and in the dimmed colour, so that it is not mistaken for what the words say.
pub fn supposition_text(theme: &Theme, text: &str) -> RichText {
    RichText::new(text).italics().color(theme.text_dim)
}

/// The colour of a frame of a fact or a supposition is the edge colour of the palette (3 : 1 on the window and the panel, T51.4).
pub fn frame_colour(theme: &Theme) -> Color32 {
    theme.edge
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: impl FnOnce(&mut Ui)) -> Vec<Rect> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut rects = Vec::new();
        let mut f = Some(f);
        let mut out = ctx.run_ui(input, |ui| {
            if let Some(f) = f.take() {
                f(ui);
            }
            rects.push(ui.min_rect());
        });
        out.textures_delta.clear();
        rects
    }

    #[test]
    fn every_part_is_at_least_44_points_high() {
        let theme = Theme::dark();
        let mut heights: Vec<(&str, f32)> = Vec::new();
        run(|ui| {
            let t = ui.next_widget_position().y;
            card_header(ui, "h", "Radar", true, |_| {});
            heights.push(("header", ui.min_rect().bottom() - t));
            let r = field_tile(ui, &theme, "RST", "5NN");
            heights.push(("tile", r.rect.height()));
            let r = chip(ui, &theme, "DL1ABC", false);
            heights.push(("chip", r.rect.height()));
            heights.push(("chip width", r.rect.width()));
            let r = chip(ui, &theme, "1", true);
            heights.push(("short chip width", r.rect.width()));
            let r = group_row(ui, &theme, Some(Group::Window), "window", |_| {});
            heights.push(("row", r.rect.height()));
            let r = group_row(ui, &theme, None, "no score", |_| {});
            heights.push(("row outside", r.rect.height()));
        });
        for (name, v) in heights {
            assert!(v >= TOUCH_MIN - 0.01, "{name}: {v}");
        }
    }

    #[test]
    fn the_segment_buttons_are_44_points_high() {
        let mut h = 0.0_f32;
        run(|ui| {
            let items = [(1, WidgetText::from("One")), (2, WidgetText::from("Many"))];
            segment(ui, &items, Some(1));
            h = ui.min_rect().height();
        });
        assert!(h >= TOUCH_MIN - 0.01, "{h}");
    }

    #[test]
    fn a_header_folds_its_body_and_remembers_it() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let mut drawn = Vec::new();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut body_drawn = false;
            let mut out = ctx.run_ui(input, |ui| {
                card_header(ui, "fold", "Card", false, |_| body_drawn = true);
            });
            out.textures_delta.clear();
            drawn.push(body_drawn);
        }
        // closed by default, and still closed on the next frame (nothing clicked)
        assert_eq!(drawn, vec![false, false]);
        let mut open = false;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                open = card_header(ui, "open", "Card", true, |_| {});
            },
        );
        out.textures_delta.clear();
        assert!(open);
    }

    #[test]
    fn the_mark_of_a_group_has_its_shape_and_its_word() {
        let theme = Theme::light();
        for (g, word) in [
            (Some(Group::Window), "window"),
            (Some(Group::Prepare), "get ready"),
            (Some(Group::Watch), "watch"),
            (None, "no score"),
        ] {
            let m = group_mark(&theme, g, word);
            let text = m.text();
            assert!(text.ends_with(word), "{text}");
            let glyph = text.chars().next().unwrap();
            assert_eq!(glyph, g.map_or(OUTSIDE_GLYPH, Group::glyph));
        }
        assert_eq!(frame_colour(&theme), theme.edge);
    }
}
