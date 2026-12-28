//! Groups of buttons (UX review loop 3, U3): one Tab stop per group, and the arrow keys choose inside it. The
//! page does the same (`web/segmented.js`). A group is drawn button by button with [`Group::button`]; the chosen
//! button is the only one the Tab key stops at, and when it has the focus, Left/Right (and Up/Down, Home, End)
//! choose the neighbour and move the focus to it. While such a button has the focus the arrows do not tune
//! the frequency (see [`Groups::arrow_has_focus`]).

use egui::{
    Button, Color32, Context, Id, Key, Modifiers, Painter, Rect, Response, Sense, Shape, Stroke,
    Ui, WidgetText,
};

/// The ids of the buttons of all groups drawn in one frame, kept in the context so that the shortcuts of the
/// next frame can tell that a group button has the focus.
#[derive(Clone, Default)]
struct GroupIds(Vec<Id>);

/// Where the list of the frame is kept.
fn ids_key() -> Id {
    Id::unique("cw-group-ids")
}

/// Access to the groups of the frame for the code outside the groups.
pub struct Groups;

impl Groups {
    /// Hands over the ids of the group buttons drawn in the frame that ended, and starts a new list. Call once per
    /// frame before drawing.
    pub fn begin_frame(ctx: &Context) -> Vec<Id> {
        ctx.data_mut(|d| {
            let key = ids_key();
            let drawn = d.get_temp::<GroupIds>(key).unwrap_or_default();
            d.insert_temp(key, GroupIds::default());
            drawn.0
        })
    }

    /// Counts a widget of another kind as a button of a group for the frame: while it has the focus an arrow key (and Home and End)
    /// belongs to it and is not a shortcut (the lines of the list of channel cards, RU6-6).
    pub fn register(ctx: &Context, id: Id) {
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<GroupIds>(ids_key()).0.push(id);
        });
    }

    /// True when the focused widget is a button of a group (an arrow key then belongs to the group).
    pub fn arrow_has_focus(ctx: &Context, drawn: &[Id]) -> bool {
        ctx.memory(|m| m.focused())
            .is_some_and(|f| drawn.contains(&f))
    }
}

/// One group of buttons being drawn.
pub struct Group {
    buttons: Vec<Response>,
    selected: Option<usize>,
    first_enabled: Option<usize>,
    /// The chosen button is disabled: the first usable button is the Tab stop instead.
    selected_unusable: bool,
    /// The common ground of the group (T51.4): where it is painted (a place held behind the buttons), the colour and the
    /// rectangle of each button; the whole is set when the group is dropped, when its last button is known.
    ground: Option<Ground>,
}

/// The ground behind the buttons of a group, drawn as one rounded rectangle (as the page's `.segmented` has one).
struct Ground {
    painter: Painter,
    fill: Color32,
    slots: Vec<(egui::layers::ShapeIdx, Rect)>,
}

/// How far the ground reaches beyond the buttons, points (x, y).
const GROUND_PAD: (f32, f32) = (3.0, 2.0);

impl Drop for Group {
    fn drop(&mut self) {
        let Some(g) = self.ground.take() else { return };
        let Some(first) = g.slots.first() else { return };
        // a group on one row is one rectangle; one that wrapped (rows differ in height) gets a rectangle for each button
        let one_row = g
            .slots
            .iter()
            .all(|(_, r)| (r.center().y - first.1.center().y).abs() < 2.0);
        let radius = egui::CornerRadius::same(crate::theme::WIDGET_RADIUS);
        let pad = egui::vec2(GROUND_PAD.0, GROUND_PAD.1);
        if one_row {
            let all = g.slots.iter().fold(first.1, |a, (_, r)| a.union(*r));
            g.painter.set(
                first.0,
                Shape::rect_filled(all.expand2(pad), radius, g.fill),
            );
            for (idx, _) in g.slots.iter().skip(1) {
                g.painter.set(*idx, Shape::Noop);
            }
        } else {
            for (idx, r) in &g.slots {
                g.painter
                    .set(*idx, Shape::rect_filled(r.expand2(pad), radius, g.fill));
            }
        }
    }
}

impl Group {
    /// A group with no button yet; `selected` is the index of the chosen button (in the order of the calls of
    /// [`Group::button`]) or `None` when nothing is chosen.
    pub fn new(selected: Option<usize>) -> Group {
        Group {
            buttons: Vec::new(),
            selected,
            first_enabled: None,
            selected_unusable: false,
            ground: None,
        }
    }

    /// Tells the group which buttons are usable before they are drawn. When the chosen button is disabled the first
    /// usable one is the Tab stop (the page does the same), so the group can still be reached with the keyboard.
    pub fn with_enabled(mut self, enabled: &[bool]) -> Group {
        self.selected_unusable = self
            .selected
            .is_some_and(|s| !enabled.get(s).copied().unwrap_or(true));
        self
    }

    /// Draws the next button. The chosen button is a Tab stop; the others are not (and when nothing is chosen the
    /// first button is, so that the group can be reached). Returns the response of the button.
    pub fn button(&mut self, ui: &mut Ui, enabled: bool, label: impl Into<WidgetText>) -> Response {
        let index = self.buttons.len();
        let selected = self.selected == Some(index);
        if enabled && self.first_enabled.is_none() {
            self.first_enabled = Some(index);
        }
        let fallback = self.selected.is_none() || self.selected_unusable;
        let sense = if (selected && enabled) || (fallback && self.first_enabled == Some(index)) {
            Sense::click()
        } else {
            Sense::CLICK
        };
        // the calm look (T51.4): one common ground behind the group, the buttons that are not chosen have no frame and no fill of their
        // own, the chosen one is the colour of the panel with an edge in the callsign colour (the page's `.segmented`)
        let ground = ui.visuals().widgets.inactive.weak_bg_fill;
        let (panel, call) = (ui.visuals().panel_fill, ui.visuals().hyperlink_color);
        let held = ui.painter().add(Shape::Noop);
        let r = ui
            .scope(|ui| {
                let v = ui.visuals_mut();
                v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                v.widgets.inactive.bg_stroke = Stroke::NONE;
                // the ring of the focus stands outside, with a gap (below): on the edge it looked like the frame of the choice (B13)
                v.widgets.active.bg_stroke = Stroke::NONE;
                v.selection.bg_fill = panel;
                ui.add_enabled(enabled, Button::selectable(selected, label).sense(sense))
            })
            .inner;
        if selected {
            ui.painter().rect_stroke(
                r.rect,
                egui::CornerRadius::same(crate::theme::WIDGET_RADIUS),
                Stroke::new(1.0, call),
                egui::StrokeKind::Inside,
            );
        }
        crate::theme::focus_ring(ui, &r);
        let g = self.ground.get_or_insert_with(|| Ground {
            painter: ui.painter().clone(),
            fill: ground,
            slots: Vec::new(),
        });
        g.slots.push((held, r.rect));
        ui.ctx().data_mut(|d| {
            d.get_temp_mut_or_default::<GroupIds>(ids_key())
                .0
                .push(r.id);
        });
        self.buttons.push(r.clone());
        r
    }

    /// The button an arrow key chose, when a button of the group has the focus (counted from that button): Right and Down go to the
    /// next enabled button, Left and Up to the previous one (round the ends), Home and End to the first and the
    /// last. The focus moves to that button, and the key is used up. `None` when no key was pressed.
    pub fn arrow_choice(&self, ui: &Ui, enabled: &[bool]) -> Option<usize> {
        let n = self.buttons.len();
        // from the button that has the focus (the Tab stop is the first usable one when the chosen one is disabled)
        let from = self.buttons.iter().position(Response::has_focus)?;
        if n < 2 {
            return None;
        }
        let key = |k: Key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let ok = |i: usize| enabled.get(i).copied().unwrap_or(true);
        let step = |dir: isize| -> Option<usize> {
            (1..n as isize)
                .map(|d| (from as isize + dir * d).rem_euclid(n as isize) as usize)
                .find(|&i| ok(i))
        };
        let to = if key(Key::ArrowRight) || key(Key::ArrowDown) {
            step(1)
        } else if key(Key::ArrowLeft) || key(Key::ArrowUp) {
            step(-1)
        } else if key(Key::Home) {
            (0..n).find(|&i| ok(i))
        } else if key(Key::End) {
            (0..n).rev().find(|&i| ok(i))
        } else {
            return None;
        }?;
        if to == from {
            return None;
        }
        ui.memory_mut(|m| m.request_focus(self.buttons[to].id));
        Some(to)
    }
}

/// A plain group: one button for each item, the chosen one marked; returns the item the person picked this frame
/// (a click on another button, or an arrow key on the chosen one). `current` is `None` when none is chosen.
pub fn pick<T: Copy + PartialEq>(
    ui: &mut Ui,
    items: &[(T, WidgetText)],
    current: Option<T>,
) -> Option<T> {
    let mut g = Group::new(current.and_then(|c| items.iter().position(|(t, _)| *t == c)));
    let mut picked = None;
    for (i, (t, label)) in items.iter().enumerate() {
        if g.button(ui, true, label.clone()).clicked() && current != Some(*t) {
            picked = Some(i);
        }
    }
    let enabled = vec![true; items.len()];
    picked
        .or_else(|| g.arrow_choice(ui, &enabled))
        .map(|i| items[i].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, events: Vec<egui::Event>, mut run: impl FnMut(&mut Ui)) {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| run(ui));
        out.textures_delta.clear();
    }

    fn key(k: Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    /// Draws a group of three buttons with `chosen` selected; returns the response ids, the choice made by
    /// an arrow and which buttons took part in the Tab order.
    fn draw(
        ctx: &Context,
        events: Vec<egui::Event>,
        chosen: usize,
    ) -> (Vec<Id>, Option<usize>, Vec<bool>) {
        let mut out = (Vec::new(), None, Vec::new());
        frame(ctx, events, |ui| {
            let mut g = Group::new(Some(chosen));
            for name in ["A", "B", "C"] {
                let r = g.button(ui, true, name);
                out.0.push(r.id);
                out.2.push(r.sense.is_focusable());
            }
            out.1 = g.arrow_choice(ui, &[true, true, true]);
        });
        out
    }

    #[test]
    fn only_the_chosen_button_is_a_tab_stop() {
        let ctx = Context::default();
        let (_, _, stops) = draw(&ctx, vec![], 1);
        assert_eq!(stops, vec![false, true, false]);
        // nothing chosen: the first button is the stop
        let mut stops = Vec::new();
        frame(&ctx, vec![], |ui| {
            let mut g = Group::new(None);
            for name in ["A", "B"] {
                stops.push(g.button(ui, true, name).sense.is_focusable());
            }
        });
        assert_eq!(stops, vec![true, false]);
    }

    #[test]
    fn a_disabled_chosen_button_leaves_the_first_usable_one_as_the_tab_stop() {
        let ctx = Context::default();
        let mut stops = Vec::new();
        frame(&ctx, vec![], |ui| {
            let enabled = [true, true, false];
            let mut g = Group::new(Some(2)).with_enabled(&enabled);
            for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
                stops.push(g.button(ui, enabled[i], name).sense.is_focusable());
            }
        });
        assert_eq!(stops, vec![true, false, false]);
    }

    #[test]
    fn the_arrows_choose_the_neighbour_when_the_chosen_button_has_the_focus() {
        let ctx = Context::default();
        let (ids, _, _) = draw(&ctx, vec![], 1);
        // no focus: the arrows are not the group's
        let (_, chose, _) = draw(&ctx, vec![key(Key::ArrowRight)], 1);
        assert_eq!(chose, None);
        ctx.memory_mut(|m| m.request_focus(ids[1]));
        let _ = draw(&ctx, vec![], 1);
        assert!(ctx.memory(|m| m.has_focus(ids[1])));
        let (_, chose, _) = draw(&ctx, vec![key(Key::ArrowRight)], 1);
        assert_eq!(chose, Some(2));
        assert_eq!(ctx.memory(|m| m.focused()), Some(ids[2]));
        // round the end, and Home / End
        ctx.memory_mut(|m| m.request_focus(ids[2]));
        let _ = draw(&ctx, vec![], 2);
        let (_, chose, _) = draw(&ctx, vec![key(Key::ArrowRight)], 2);
        assert_eq!(chose, Some(0), "wraps round");
        ctx.memory_mut(|m| m.request_focus(ids[0]));
        let _ = draw(&ctx, vec![], 0);
        let (_, chose, _) = draw(&ctx, vec![key(Key::End)], 0);
        assert_eq!(chose, Some(2));
    }

    #[test]
    fn pick_returns_the_item_of_an_arrow_key_on_the_chosen_button() {
        let ctx = Context::default();
        let items: Vec<(u8, WidgetText)> =
            vec![(1, "one".into()), (2, "two".into()), (3, "three".into())];
        let mut ids = Vec::new();
        frame(&ctx, vec![], |ui| {
            let mut g = Group::new(Some(0));
            ids.clear();
            for (_, l) in &items {
                ids.push(g.button(ui, true, l.clone()).id);
            }
        });
        ctx.memory_mut(|m| m.request_focus(ids[0]));
        let mut got = None;
        frame(&ctx, vec![], |ui| got = pick(ui, &items, Some(1)));
        assert_eq!(got, None, "nothing was pressed");
        frame(&ctx, vec![key(Key::ArrowRight)], |ui| {
            got = pick(ui, &items, Some(1))
        });
        assert_eq!(got, Some(2));
    }

    /// T67.46c, B13: the ring of the focus round the chosen button stands outside its edge with a gap, as the page's outline does, so the
    /// button with the focus differs from one that is only chosen.
    #[test]
    fn the_focus_ring_of_the_chosen_button_stands_apart_from_its_edge() {
        let ctx = Context::default();
        let theme = crate::theme::Theme::dark();
        ctx.set_visuals(theme.visuals());
        let (ids, _, _) = draw(&ctx, vec![], 1);
        let rings = |ctx: &Context| -> Vec<(Rect, Rect)> {
            let mut button = Rect::NOTHING;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut g = Group::new(Some(1));
                for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
                    let r = g.button(ui, true, name);
                    if i == 1 {
                        button = r.rect;
                    }
                }
            });
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    Shape::Rect(r) if r.stroke.color == theme.focus && r.stroke.width >= 2.0 => {
                        Some((r.rect, button))
                    }
                    _ => None,
                })
                .collect()
        };
        assert!(rings(&ctx).is_empty(), "no ring without the focus");
        ctx.memory_mut(|m| m.request_focus(ids[1]));
        let _ = rings(&ctx);
        let got = rings(&ctx);
        assert_eq!(got.len(), 1, "one ring, none on the edge: {got:?}");
        let (ring, button) = got[0];
        assert!(button.left() - ring.left() >= 1.0 && ring.right() - button.right() >= 1.0);
    }

    #[test]
    fn a_disabled_neighbour_is_skipped() {
        let ctx = Context::default();
        let mut ids = Vec::new();
        frame(&ctx, vec![], |ui| {
            let mut g = Group::new(Some(0));
            for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
                ids.push(g.button(ui, i != 1, name).id);
            }
        });
        ctx.memory_mut(|m| m.request_focus(ids[0]));
        let mut chose = None;
        frame(&ctx, vec![], |ui| {
            let mut g = Group::new(Some(0));
            for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
                g.button(ui, i != 1, name);
            }
            chose = g.arrow_choice(ui, &[true, false, true]);
        });
        assert_eq!(chose, None, "the focus is taken a frame later");
        let mut chose = None;
        frame(&ctx, vec![key(Key::ArrowRight)], |ui| {
            let mut g = Group::new(Some(0));
            for (i, name) in ["A", "B", "C"].into_iter().enumerate() {
                g.button(ui, i != 1, name);
            }
            chose = g.arrow_choice(ui, &[true, false, true]);
        });
        assert_eq!(chose, Some(2));
    }

    #[test]
    fn the_shortcuts_can_tell_that_a_group_button_has_the_focus() {
        let ctx = Context::default();
        let mut ids = Vec::new();
        frame(&ctx, vec![], |ui| {
            let mut g = Group::new(Some(0));
            for name in ["A", "B"] {
                ids.push(g.button(ui, true, name).id);
            }
        });
        let drawn = Groups::begin_frame(&ctx);
        assert_eq!(drawn.len(), 2);
        assert_eq!(Groups::begin_frame(&ctx).len(), 0);
        assert!(!Groups::arrow_has_focus(&ctx, &drawn));
        ctx.memory_mut(|m| m.request_focus(ids[0]));
        frame(&ctx, vec![], |ui| {
            let mut g = Group::new(Some(0));
            for name in ["A", "B"] {
                g.button(ui, true, name);
            }
        });
        assert!(Groups::arrow_has_focus(&ctx, &drawn));
    }

    #[test]
    fn the_arrows_work_from_the_fallback_button_when_the_chosen_one_is_disabled() {
        // the chosen button (2) cannot be used: Tab stops at the first usable one, and the arrows go on from there
        let ctx = Context::default();
        let run = |ctx: &Context, events: Vec<egui::Event>, focus: Option<usize>| {
            let mut ids = Vec::new();
            let mut got = None;
            frame(ctx, events, |ui| {
                let mut g = Group::new(Some(2)).with_enabled(&[true, true, false]);
                for (i, name) in ["A", "B", "C"].iter().enumerate() {
                    ids.push(g.button(ui, i < 2, *name).id);
                }
                if let Some(f) = focus {
                    ui.memory_mut(|m| m.request_focus(ids[f]));
                }
                got = g.arrow_choice(ui, &[true, true, false]);
            });
            got
        };
        run(&ctx, vec![], Some(0));
        run(&ctx, vec![], None);
        assert_eq!(run(&ctx, vec![key(Key::ArrowRight)], None), Some(1));
    }
}
