//! The new look of the Radar card (M66, T66.3): a map strip of the pitches with a pin for every station (the frame marks the window of the
//! waterfall), the details card of one station, and a list of one line per station. The geometry (the range and the stacking of the pins) is
//! `cw_lang::radar_map`, shared with the page (`web/radar.js`); the words are those of the old rows (`radar_ui`).

use crate::radar_ui::{forecast_text, group_word, queue_mark, row_texts, sap_texts, RadarOut};
use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::radar::{ForecastView, RadarRow};
use cw_lang::radar_map::{
    detail_station, map_range, on_map, pin_levels, pin_x, strip_height, PIN_STEP_PX, PIN_WIDTH_PX,
};
use cw_lang::sap::{ActionKind, SapView, Score, OUTSIDE_GLYPH, WINDOW_S};
use egui::{Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind};

/// What the map needs besides the rows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapOpts {
    /// The window of the waterfall in Hz (`None`: not known).
    pub window_hz: Option<(f64, f64)>,
    /// The pills of the events of the line of a station are drawn in the details card (M66, T66.5; off with the labels of the waterfall).
    pub pills: bool,
    /// The card shows the choice of the queue this frame, its line in view in the list that scrolls on its own and nowhere else: after "Next", "Pin",
    /// "Skip" and "Back", which may choose a line out of what is seen. A new list alone moves nothing (the page's `RadarView.revealChosen`).
    pub reveal: bool,
}

/// The height of a pin, px.
const PIN_H: f32 = 24.0;
/// The room over the pins for the mark of the next station, px.
const TARGET_H: f32 = 9.0;
/// The height of the axis under the pins, px.
const AXIS_H: f32 = 20.0;

/// The text of a pin (the mock-up "A · Pas widma"): the place in the queue (`1`, `P`) or the shape of the group (`◐`); the callsign and the
/// pitch are its name ([`pin_name`]) and the axis shows the pitch.
pub fn pin_text(tag: Option<&str>, score: Option<&Score>) -> String {
    match tag {
        Some(t) => t.to_string(),
        None => group_glyph(score).to_string(),
    }
}

/// The name of a pin for a screen reader and the tooltip: the callsign, the pitch and the group.
pub fn pin_name(r: &RadarRow, score: Option<&Score>) -> String {
    let x = row_texts(r);
    let group = score
        .filter(|s| s.outside.is_none())
        .map(|s| group_word(s.group))
        .unwrap_or_default();
    format!("{}  {}  {}", x.call, x.freq, group)
        .trim_end()
        .to_string()
}

/// Puts the mark of a worked station after its callsign (N1MM, FUNC2.4).
fn mark_worked(call: &mut String, score: Option<&Score>) {
    if score.is_some_and(|s| s.outside == Some(cw_lang::sap::Outside::Worked)) {
        call.push(' ');
        call.push_str(crate::n1mm::WORKED_MARK);
    }
}

/// The shape of the group of a station (`–` outside the scoring).
fn group_glyph(score: Option<&Score>) -> char {
    match score {
        Some(s) if s.outside.is_none() => s.group.glyph(),
        _ => OUTSIDE_GLYPH,
    }
}

fn group_colour(theme: &Theme, score: Option<&Score>) -> Color32 {
    match score {
        Some(s) if s.outside.is_none() => theme.group_color(s.group),
        _ => theme.outside_color(),
    }
}

/// The step of the ticks of the axis: the smallest of 100, 200, 500, 1000 Hz that keeps the ticks at least 56 px apart.
pub fn tick_step(range: (f64, f64), width_px: f64) -> f64 {
    let span = (range.1 - range.0).max(1.0);
    [100.0, 200.0, 500.0, 1000.0]
        .into_iter()
        .find(|s| s / span * width_px >= 56.0)
        .unwrap_or(1000.0)
}

/// The pin the arrows of the map go to from `from` (T66.11; `pinStep` of `web/radar.js` is the twin): the pins in the order of pitch (then channel),
/// Next is the higher one, Prev the lower one, First and Last the ends; without `from` (or with a channel not on the map) Next and Prev start at
/// the lowest pin. `None` only for a map without pins.
pub fn pin_step(pins: &[(f64, u32)], from: Option<u32>, key: crate::cards::ListKey) -> Option<u32> {
    let mut sorted: Vec<(f64, u32)> = pins.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let at = from.and_then(|c| sorted.iter().position(|p| p.1 == c));
    let to = match at {
        Some(at) => crate::cards::next_line(sorted.len(), at, key),
        None if key == crate::cards::ListKey::Last => sorted.len().checked_sub(1)?,
        None => 0,
    };
    sorted.get(to).map(|p| p.1)
}

/// The order of the lines and of the pins: the queue first by its numbers (`[P]`, `[1]`, `[2]`, `[3]`), then by points, then by channel; the first
/// ones sit lowest on the map.
fn pin_order(rows: &[RadarRow], sap: &SapView) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..rows.len()).filter(|&i| on_map(&rows[i])).collect();
    let key = |i: usize| {
        let r = &rows[i];
        let q = sap.queue.rank(r.channel);
        let pts = sap
            .scores
            .iter()
            .find(|s| s.channel == r.channel)
            .and_then(|s| s.points)
            .unwrap_or(0);
        (q, std::cmp::Reverse(pts), r.channel)
    };
    idx.sort_by_key(|&i| key(i));
    idx
}

/// The channel the details card shows, with the focus kept in the memory of the frame loop under `id` (one for the pins and the lines, whose scroll
/// area has a scope of its own): a station clicked outside the queue sets it, a change of the queue's choice drops it.
fn focus_get(ui: &egui::Ui, id: egui::Id, sap: &SapView) -> Option<u32> {
    let (focus, selected): (Option<u32>, Option<u32>) =
        ui.data(|d| d.get_temp(id)).unwrap_or_default();
    if selected != sap.queue.selected {
        // forgotten, not hidden: it must not come back when the queue returns to that choice (as on the page)
        focus_set(ui, id, sap, None);
        return None;
    }
    focus
}

fn focus_set(ui: &egui::Ui, id: egui::Id, sap: &SapView, focus: Option<u32>) {
    ui.data_mut(|d| d.insert_temp(id, (focus, sap.queue.selected)));
}

/// What a click on a station does: in the queue it is the choice of the queue; outside the queue the details card follows the click.
fn click_station(
    ui: &egui::Ui,
    id: egui::Id,
    sap: &SapView,
    channel: u32,
) -> Option<(ActionKind, Option<u32>)> {
    if sap.queue.tag(channel).is_some() {
        focus_set(ui, id, sap, None);
        Some((ActionKind::Select, Some(channel)))
    } else {
        focus_set(ui, id, sap, Some(channel));
        None
    }
}

/// Whether the list that scrolls on its own takes the wheel (`delta` > 0: towards the top): not while the panel cuts it at the edge the wheel goes
/// to; the panel moves first then. `list` and `seen` are vertical ranges.
fn list_takes_wheel(delta: f32, list: egui::Rangef, seen: egui::Rangef) -> bool {
    if delta < 0.0 {
        list.max <= seen.max + 1.0
    } else {
        delta == 0.0 || list.min >= seen.min - 1.0
    }
}

/// The window height (points) up to which the Radar of the new look has no details card (T66.9; the page's `@media (max-height: 720px)`).
pub const NO_DETAILS_MAX_H: f32 = 720.0;

/// Draws the map, the details card and the list; the action of a click on a pin or a line is in the output.
/// `list_max_h` puts the list in a scroll area of that height (a low window, T57.4) while the map and the details stay in view.
pub fn show_map_look(
    ui: &mut egui::Ui,
    rows: &[RadarRow],
    sap: &SapView,
    forecasts: &[ForecastView],
    opts: &MapOpts,
    theme: &Theme,
    list_max_h: Option<f32>,
) -> RadarOut {
    let mut out = RadarOut::default();
    ui.add_space(4.0);
    // a window up to 720 high has no details card (T66.9): the list line and the tooltip of a pin say the same in short
    let details_room = ui.ctx().content_rect().height() > NO_DETAILS_MAX_H;
    let scope = ui.scope_id();
    let focus_id = scope.with("radar-focus");
    if opts.reveal {
        // the action was one of the queue: a station outside it that was clicked before is not shown any more
        focus_set(ui, focus_id, sap, None);
    }
    let focus = focus_get(ui, focus_id, sap);
    let shown = detail_station(rows, &sap.queue, focus);
    // a pin carries no callsign, so a click on it brings the line of its station into view
    let mut pin_picked = None;
    let order = pin_order(rows, sap);
    let freqs: Vec<f64> = order.iter().map(|&i| rows[i].freq_hz).collect();
    let range = map_range(&freqs, opts.window_hz);
    let width = f64::from(ui.available_width());
    let xs: Vec<f64> = freqs.iter().map(|&f| pin_x(f, range)).collect();
    let levels = pin_levels(&xs, width);
    let h = strip_height(&levels) as f32 + AXIS_H + 6.0 + TARGET_H;
    // the map is one Tab stop and the arrows go from pin to pin in the order of pitch (T66.11, as `pinStep` of `web/radar.js`); the pins
    // themselves take the mouse only
    let (rect, map) = ui.allocate_exact_size(egui::vec2(width as f32, h), Sense::FOCUSABLE);
    let pins: Vec<(f64, u32)> = order
        .iter()
        .map(|&i| (rows[i].freq_hz, rows[i].channel))
        .collect();
    let stop_id = ui.scope_id().with("radar-pin-stop");
    let present = |c: Option<u32>| c.filter(|c| pins.iter().any(|p| p.1 == *c));
    let mut stop = present(ui.data(|d| d.get_temp::<u32>(stop_id)))
        .or(present(shown))
        .or_else(|| pin_step(&pins, None, crate::cards::ListKey::First));
    if map.has_focus() {
        crate::group::Groups::register(ui.ctx(), map.id);
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                map.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        let (key, pick) = ui.input_mut(|i| {
            let key = [
                (egui::Key::ArrowDown, crate::cards::ListKey::Next),
                (egui::Key::ArrowRight, crate::cards::ListKey::Next),
                (egui::Key::ArrowUp, crate::cards::ListKey::Prev),
                (egui::Key::ArrowLeft, crate::cards::ListKey::Prev),
                (egui::Key::Home, crate::cards::ListKey::First),
                (egui::Key::End, crate::cards::ListKey::Last),
            ]
            .into_iter()
            .find(|(k, _)| i.consume_key(egui::Modifiers::NONE, *k))
            .map(|(_, v)| v);
            let pick = [egui::Key::Enter, egui::Key::Space]
                .into_iter()
                .any(|k| i.consume_key(egui::Modifiers::NONE, k));
            (key, pick)
        });
        if let Some(k) = key {
            stop = pin_step(&pins, stop, k).or(stop);
        }
        if let Some(ch) = stop.filter(|_| pick) {
            out.act = click_station(ui, focus_id, sap, ch);
            pin_picked = Some(ch);
        }
    }
    if let Some(ch) = stop {
        ui.data_mut(|d| d.insert_temp(stop_id, ch));
    }
    let stop_name = stop
        .and_then(|ch| rows.iter().find(|r| r.channel == ch))
        .map(|r| pin_name(r, sap.scores.iter().find(|s| s.channel == r.channel)))
        .unwrap_or_default();
    let map_label = format!("{}: {stop_name}", txt().radar_map_label);
    let stop_chosen = stop.is_some() && stop == shown;
    map.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, stop_chosen, &map_label)
    });
    let painter = ui.painter_at(rect.expand2(egui::vec2(0.0, 2.0)));
    let axis_y = rect.bottom() - AXIS_H;
    let x_at = |hz: f64| rect.left() + pin_x(hz, range) as f32 * rect.width();
    // the window of the waterfall: a tinted band with its edges over the strip
    if let Some((a, b)) = opts.window_hz {
        let (l, r) = (x_at(a.max(range.0)), x_at(b.min(range.1)));
        if r > l && b > range.0 && a < range.1 {
            let band = Rect::from_min_max(egui::pos2(l, rect.top()), egui::pos2(r, axis_y));
            painter.rect_filled(band, CornerRadius::ZERO, theme.call.gamma_multiply(0.12));
            for x in [l, r] {
                painter.line_segment(
                    [egui::pos2(x, rect.top()), egui::pos2(x, axis_y)],
                    Stroke::new(1.0, theme.call),
                );
            }
        }
    }
    painter.line_segment(
        [
            egui::pos2(rect.left(), axis_y),
            egui::pos2(rect.right(), axis_y),
        ],
        Stroke::new(2.0, theme.edge),
    );
    let step = tick_step(range, width);
    let mut hz = (range.0 / step).ceil() * step;
    while hz <= range.1 + 1e-6 {
        let x = x_at(hz);
        painter.line_segment(
            [egui::pos2(x, axis_y), egui::pos2(x, axis_y + 4.0)],
            Stroke::new(1.0, theme.edge),
        );
        // the labels at the edges stay inside the strip
        let align = if x - 14.0 < rect.left() {
            egui::Align2::LEFT_TOP
        } else if x + 14.0 > rect.right() {
            egui::Align2::RIGHT_TOP
        } else {
            egui::Align2::CENTER_TOP
        };
        painter.text(
            egui::pos2(x, axis_y + 4.0),
            align,
            format!("{}", hz.round()),
            egui::FontId::proportional(f32::from(theme.caption_pt)),
            theme.text_dim,
        );
        hz += step;
    }
    let pin_at = |k: usize| {
        let cx = rect.left() + xs[k] as f32 * rect.width();
        let w = PIN_WIDTH_PX as f32 - 4.0;
        let left = (cx - w / 2.0).clamp(rect.left(), (rect.right() - w).max(rect.left()));
        let bottom = axis_y - 4.0 - levels[k] as f32 * PIN_STEP_PX as f32;
        (
            cx,
            Rect::from_min_size(egui::pos2(left, bottom - PIN_H), egui::vec2(w, PIN_H)),
        )
    };
    // the stems from the pins down to their pitch on the axis, all under the pins: the stem of a pin on a higher floor passes the floors under it
    // and must cross no pin there (UX review of M66, 2026-12-21)
    for (k, &i) in order.iter().enumerate() {
        let score = sap.scores.iter().find(|s| s.channel == rows[i].channel);
        let (cx, pin) = pin_at(k);
        painter.line_segment(
            [egui::pos2(cx, pin.bottom()), egui::pos2(cx, axis_y)],
            Stroke::new(1.0, group_colour(theme, score)),
        );
    }
    for (k, &i) in order.iter().enumerate() {
        let r = &rows[i];
        let score = sap.scores.iter().find(|s| s.channel == r.channel);
        let tag = sap.queue.tag(r.channel);
        let colour = group_colour(theme, score);
        let outside = score.is_none_or(|s| s.outside.is_some());
        let chosen = shown == Some(r.channel);
        let (_, pin) = pin_at(k);
        // not a tab stop of its own: the map is one, and its arrows go from pin to pin (T66.11)
        let resp = ui.interact(
            pin,
            ui.scope_id().with(("radar-pin", r.channel)),
            Sense::CLICK,
        );
        let name = pin_name(r, score);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &name));
        let fill_c = if chosen {
            colour
        } else if resp.hovered() {
            theme.bg_widget
        } else {
            theme.bg_panel
        };
        painter.rect_filled(pin, CornerRadius::same(6), fill_c);
        if outside && !chosen {
            crate::card_kit::dashed_rect(&painter, pin.shrink(0.5), Stroke::new(1.0, colour));
        } else {
            painter.rect_stroke(
                pin,
                CornerRadius::same(6),
                Stroke::new(1.0, colour),
                StrokeKind::Inside,
            );
        }
        // the station the radio would go to (FUNC2.9)
        if sap.queue.next_station() == Some(r.channel) {
            let (x, y) = (pin.center().x, pin.top() - 2.0);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(x - 5.0, y - TARGET_H + 2.0),
                    egui::pos2(x + 5.0, y - TARGET_H + 2.0),
                    egui::pos2(x, y),
                ],
                theme.ok,
                Stroke::NONE,
            ));
        }
        painter.text(
            pin.center(),
            egui::Align2::CENTER_CENTER,
            pin_text(tag.as_deref(), score),
            // the shape of the group larger than a digit of the queue: at 12 points ○ and ◐ told little apart at night (review T66.12)
            if tag.is_some() {
                egui::FontId::monospace(12.0)
            } else {
                egui::FontId::proportional(16.0)
            },
            if chosen { theme.bg_window } else { colour },
        );
        if map.has_focus() && stop == Some(r.channel) {
            ui.painter().rect_stroke(
                pin.expand(2.0),
                3.0,
                Stroke::new(2.0, ui.visuals().widgets.active.bg_stroke.color),
                StrokeKind::Outside,
            );
        }
        let resp = resp.on_hover_text(name);
        if resp.clicked() {
            // a click puts the stop of the map on the pin, as the page's button takes the focus
            ui.data_mut(|d| d.insert_temp(stop_id, r.channel));
            out.act = click_station(ui, focus_id, sap, r.channel);
            pin_picked = Some(r.channel);
        }
    }
    ui.add_space(8.0);
    if let Some(ch) = shown.filter(|_| details_room) {
        if let Some(r) = rows.iter().find(|r| r.channel == ch) {
            let score = sap.scores.iter().find(|s| s.channel == ch);
            let fc = forecasts.iter().find(|f| f.channel == ch);
            show_details(ui, r, score, fc, opts.pills, list_max_h.is_some(), theme);
        }
    }
    ui.add_space(8.0);
    // a line is known by its station, not by its place: when a new list changes the order, a press and the keyboard focus stay with the station
    let line_id = |ch: u32| scope.with(("radar-line", ch));
    let place_id = scope.with("radar-line-place");
    if let Some((ch, k)) = ui.data(|d| d.get_temp::<(u32, usize)>(place_id)) {
        let gone = !order.iter().any(|&i| rows[i].channel == ch);
        if let Some(&i) = order.get(k).or(order.last()).filter(|_| gone) {
            // the station of the focused line has left: the line in its place takes the focus (the page's `keepFocus`)
            ui.memory_mut(|m| {
                if m.has_focus(line_id(ch)) {
                    m.request_focus(line_id(rows[i].channel));
                }
            });
        }
    }
    let list = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (k, &i) in order.iter().enumerate() {
            let r = &rows[i];
            let score = sap.scores.iter().find(|s| s.channel == r.channel);
            let chosen = shown == Some(r.channel);
            let id = line_id(r.channel);
            let tag = sap.queue.tag(r.channel);
            let line = show_list_line(ui, id, r, score, tag, chosen, theme);
            if line.has_focus() {
                ui.data_mut(|d| d.insert_temp(place_id, (r.channel, k)));
            }
            if line.clicked() {
                out.act = click_station(ui, focus_id, sap, r.channel);
            }
            let reveal = (opts.reveal && chosen) || pin_picked == Some(r.channel);
            // a list with no scroll area of its own would hand this to the panel around the cards
            if reveal && list_max_h.is_some() {
                ui.scroll_to_rect(line.rect, None);
            }
        }
    };
    match list_max_h {
        Some(h) => {
            // the height of the list is that of the frame before
            let height_id = scope.with("radar-rows-height");
            let top = ui.cursor().top();
            let height = ui.data(|d| d.get_temp::<f32>(height_id)).unwrap_or(h);
            let mouse_wheel = list_takes_wheel(
                ui.input(|i| i.smooth_scroll_delta().y),
                egui::Rangef::new(top, top + height),
                ui.clip_rect().y_range(),
            );
            let area = egui::ScrollArea::vertical()
                .id_salt("radar-rows")
                .max_height(h)
                // a list low in the panel keeps its height too, as on the page: without this it is cut to the rest of the panel, down to 64 points
                .min_scrolled_height(h)
                .auto_shrink([false, true])
                .scroll_source(egui::scroll_area::ScrollSource {
                    mouse_wheel,
                    ..Default::default()
                })
                .show(ui, list);
            ui.data_mut(|d| d.insert_temp(height_id, area.inner_rect.height()));
        }
        None => ui.scope(list).inner,
    }
    out.focus = Some((focus_get(ui, focus_id, sap), sap.queue.selected));
    out
}

/// The word of an event pill: the word of the phase, with `?` after a supposition (a probable end is not what the words say), and `×n` when it stands
/// for `n` transmissions in a row.
pub fn pill_text(e: &cw_lang::radar::EventPill) -> String {
    let w = crate::radar_ui::phase_word(e.kind);
    let w = if e.supposition {
        format!("{w}?")
    } else {
        w.to_string()
    };
    if e.count > 1 {
        format!("{w} ×{}", e.count)
    } else {
        w
    }
}

/// The score as the details card words it: without the reason "probably ends the contact" while the line of the phase says the probable end already
/// (UX review of M66, 2026-12-21; `detailScore` of `web/radar.js` is the twin).
pub fn detail_score(s: &Score, phase: Option<&cw_lang::radar::RadarPhase>) -> Score {
    let mut s = s.clone();
    if phase.is_some_and(|p| p.kind == cw_lang::radar::PhaseKind::Closing) {
        let ending = |x: &cw_lang::sap::Reason| x.kind != cw_lang::sap::ReasonKind::Ending;
        s.reasons.retain(ending);
        s.caveats.retain(ending);
    }
    s
}

/// The pills of the events of the line of a station (M66, T66.5; `cw_lang::radar::event_pills`: newest first, folded, without the phase the card
/// shows): a fact has a solid frame, a supposition a dashed one and italics.
fn show_pills(ui: &mut egui::Ui, r: &RadarRow, theme: &Theme) {
    let pills = cw_lang::radar::event_pills(&r.events, r.phase.as_ref());
    if pills.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for e in &pills {
            let text = egui::RichText::new(pill_text(e)).monospace().size(11.0);
            let (text, edge) = if e.supposition {
                (text.italics().color(theme.warn), theme.warn)
            } else {
                (text.color(theme.text), theme.edge)
            };
            crate::card_kit::tag(ui, text, edge, e.supposition, true)
                .on_hover_text(fill(txt().quoted, &[&e.quote]));
        }
    });
}

/// The gap between the callsign and the group word of the head of the details card (points).
pub const HEAD_GAP: f32 = 12.0;

/// Whether the group word stands beside the callsign in the head of the details card: both widths and the gap fit the width of the card.
/// Otherwise the word goes whole to the next line (long languages, T66.10; the page wraps the same way).
pub fn head_on_one_line(call_w: f32, word_w: f32, available: f32) -> bool {
    call_w + HEAD_GAP + word_w <= available
}

/// The details card of one station (the mock-up "A · Pas widma"): the callsign large with the shape and word of its group, the measures in one
/// line, the bar of the window with the seconds left and the points, the phase in the colour of a fact or a supposition, the reasons as tags.
#[allow(clippy::too_many_arguments)]
fn show_details(
    ui: &mut egui::Ui,
    r: &RadarRow,
    score: Option<&Score>,
    forecast: Option<&ForecastView>,
    pills: bool,
    compact: bool,
    theme: &Theme,
) {
    let mut x = row_texts(r);
    mark_worked(&mut x.call, score);
    let detail = score.map(|s| detail_score(s, r.phase.as_ref()));
    let sx = detail.as_ref().and_then(sap_texts);
    let colour = group_colour(theme, score);
    let outside = sx.is_none();
    let frame = egui::Frame::new()
        .fill(crate::theme::mix(theme.bg_panel, theme.bg_widget, 0.45))
        .stroke(Stroke::new(1.0, if outside { theme.edge } else { colour }))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(if compact { 8 } else { 12 }));
    let resp = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = if compact { 2.0 } else { 6.0 };
        // the group word with the seconds left beside it: no line of its own for them (UX review of M66, 2026-12-21); when it does not fit
        // beside the callsign (long languages), it goes whole to the next line, as on the page (T66.10). No points (T66.12b).
        let word = match &sx {
            Some(sx) => {
                let mut w = format!("{} {}", sx.group.glyph(), group_word(sx.group));
                if let Some(l) = &sx.left {
                    w.push_str(&format!(" · {l}"));
                }
                w
            }
            _ => format!("{OUTSIDE_GLYPH} {}", x.fresh_word),
        };
        let call = egui::RichText::new(&x.call)
            .monospace()
            .size(if compact { 18.0 } else { 24.0 })
            .strong()
            .color(theme.call);
        let word = egui::RichText::new(word).strong().color(colour);
        let width = |t: &egui::RichText| {
            egui::WidgetText::from(t.clone())
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x
        };
        let one_line = head_on_one_line(width(&call), width(&word), ui.available_width());
        let word_label = |ui: &mut egui::Ui| {
            ui.label(word.clone());
        };
        // a callsign that is not sure yet says so in its tooltip, as on the page (`detailsItem` of `web/radar.js`)
        let unsure = r.call.as_ref().is_some_and(|c| c.uncertain);
        let call_label = |ui: &mut egui::Ui| {
            let resp = ui.label(call.clone());
            if unsure {
                resp.on_hover_text(txt().radar_call_unsure);
            }
        };
        if one_line {
            ui.horizontal(|ui| {
                call_label(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), word_label);
            });
        } else {
            call_label(ui);
            word_label(ui);
        }
        // the facts: each one whole, a line breaks only between them; the separator goes with the fact after it and is left out at the start of a
        // line, so no line ends on a dot (review T66.12; `factsLine` of `web/radar.js`); the lines are as tight as the text
        let facts: Vec<String> = [
            x.freq.replace(' ', "\u{a0}"),
            x.rate.clone(),
            // no level without a reading: "— dB" said nothing and took room (review T66.12)
            if r.snr_db.is_some() {
                x.level.clone()
            } else {
                String::new()
            },
            format!("{} {}", x.mark, x.age),
        ]
        .into_iter()
        .filter(|f| !f.trim().is_empty())
        .collect();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            ui.spacing_mut().interact_size.y = 0.0;
            let text = |t: String| {
                egui::RichText::new(t)
                    .monospace()
                    .size(12.0)
                    .color(theme.text_dim)
            };
            for (i, f) in facts.iter().enumerate() {
                let with_sep = format!("  ·  {f}");
                let fits = i > 0
                    && egui::WidgetText::from(text(with_sep.clone()))
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Body,
                        )
                        .size()
                        .x
                        <= ui.available_size_before_wrap().x;
                if i > 0 && !fits {
                    ui.end_row();
                }
                let shown = if fits { with_sep } else { f.clone() };
                ui.add(egui::Label::new(text(shown)).wrap_mode(egui::TextWrapMode::Extend))
                    .on_hover_text(txt().radar_level_tip);
            }
        });
        if let (false, Some(s)) = (compact, score.filter(|_| sx.is_some())) {
            if let Some(n) = s.window_left_s {
                let w = ui.available_width();
                window_bar(ui, n, w, colour, theme);
            }
        }
        if compact {
            return;
        }
        match &x.phase {
            Some(p) => {
                ui.horizontal_wrapped(|ui| {
                    let head = egui::RichText::new(&p.head).strong();
                    let how = egui::RichText::new(&p.how);
                    if p.guess {
                        ui.label(head.italics().color(theme.warn));
                        ui.label(how.italics().color(theme.warn));
                    } else {
                        ui.label(head.color(theme.text));
                        ui.label(how.color(theme.text_dim));
                    }
                    ui.label(egui::RichText::new(&p.quote).color(theme.text));
                });
            }
            // no phase: the card says so before the end of the transmission, as on the page (the words of a fact, without its source)
            None => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(txt().radar_phase_none)
                            .strong()
                            .color(theme.text),
                    );
                    if !x.tail.is_empty() {
                        ui.label(egui::RichText::new(fill(txt().quoted, &[&x.tail])).monospace());
                    }
                });
            }
        }
        if let Some(d) = &x.doubt {
            ui.label(egui::RichText::new(d).color(theme.warn));
        }
        if let Some(f) = forecast {
            ui.label(
                egui::RichText::new(forecast_text(f))
                    .italics()
                    .color(theme.warn),
            )
            .on_hover_text(fill(txt().fc_tip, &[&f.cycles.to_string()]));
        }
        if let Some(sx) = &sx {
            if !sx.reasons.is_empty() || !sx.caveats.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                    for (text, fact) in &sx.reasons {
                        if *fact {
                            crate::card_kit::tag(
                                ui,
                                egui::RichText::new(text).color(theme.text),
                                theme.edge,
                                false,
                                false,
                            );
                        } else {
                            crate::card_kit::tag(
                                ui,
                                egui::RichText::new(text).italics().color(theme.warn),
                                theme.warn,
                                true,
                                false,
                            )
                            .on_hover_text(txt().radar_guess);
                        }
                    }
                    for c in &sx.caveats {
                        crate::card_kit::tag(
                            ui,
                            egui::RichText::new(c).color(theme.text_dim),
                            theme.line,
                            false,
                            false,
                        );
                    }
                });
            }
        }
        if pills {
            show_pills(ui, r, theme);
        }
    });
    // a low window draws the card in two lines (T57.4: the queue and the list stay in view); the phase and the reasons are in its tooltip
    if compact {
        let mut tip = Vec::new();
        if let Some(p) = &x.phase {
            tip.push(format!("{} {} {}", p.head, p.how, p.quote));
        }
        if let Some(sx) = &sx {
            tip.extend(sx.reasons.iter().map(|(t, _)| t.clone()));
            tip.extend(sx.caveats.iter().cloned());
        }
        if !tip.is_empty() {
            resp.response.on_hover_text(tip.join("\n"));
        }
    }
}

/// The bar of the window, `width` wide: the share of [`WINDOW_S`] that is left, in the colour of the group (the seconds are written beside it).
fn window_bar(ui: &mut egui::Ui, left_s: u32, width: f32, colour: Color32, theme: &Theme) {
    let frac = (f64::from(left_s) / WINDOW_S).clamp(0.0, 1.0) as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), theme.bg_widget);
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac, rect.height())),
        CornerRadius::same(3),
        colour,
    );
}

/// The one line of a station in the list (the mock-up): the colour bar of the group on the left, the shape, the place in the queue, the pitch,
/// the callsign and the age in columns (no points, T66.12b). The word of the group is in its name and its tooltip (the details card shows it).
/// `id` is that of the station: a press and the focus stay with it when the lines change their order.
pub(crate) fn show_list_line(
    ui: &mut egui::Ui,
    id: egui::Id,
    r: &RadarRow,
    score: Option<&Score>,
    tag: Option<String>,
    chosen: bool,
    theme: &Theme,
) -> egui::Response {
    let mut x = row_texts(r);
    mark_worked(&mut x.call, score);
    let group = score.filter(|s| s.outside.is_none()).map(|s| s.group);
    let word = group.map_or(x.fresh_word, group_word);
    let colour = group_colour(theme, score);
    let age = if r.closed_for_s.is_some() {
        "\u{d7}".to_string()
    } else {
        short_age(r.age_s)
    };
    let size = egui::vec2(ui.available_width(), crate::theme::TOUCH_MIN);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui.interact(rect, id, Sense::click());
    let painter = ui.painter_at(rect);
    if chosen || resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), theme.bg_widget);
    }
    painter.rect_filled(
        Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())),
        CornerRadius::same(1),
        colour,
    );
    if chosen {
        // the frame in the colour of the group, as the filled pin: the ground alone told it hardly from the others
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, colour),
            StrokeKind::Inside,
        );
    }
    let mono = egui::FontId::monospace(12.0);
    let y = rect.center().y;
    let put = |x0: f32, text: &str, c: Color32, align: egui::Align2| {
        painter.text(egui::pos2(x0, y), align, text, mono.clone(), c);
    };
    let l = rect.left() + 8.0;
    let glyph = group.map_or(OUTSIDE_GLYPH, |g| g.glyph()).to_string();
    put(l, &glyph, colour, egui::Align2::LEFT_CENTER);
    if let Some(t) = &tag {
        put(l + 12.0, &queue_mark(t), colour, egui::Align2::LEFT_CENTER);
    }
    put(
        l + 36.0,
        &x.freq.replace(' ', "\u{a0}"),
        theme.text,
        egui::Align2::LEFT_CENTER,
    );
    let right = rect.right() - 6.0;
    let age_r = painter.text(
        egui::pos2(right, y),
        egui::Align2::RIGHT_CENTER,
        &age,
        mono.clone(),
        theme.text_dim,
    );
    let call_c = if group.is_some() {
        theme.call
    } else {
        theme.text_dim
    };
    // the callsign takes the room left between the pitch and the age (cut, not drawn over it); a pitch of four digits is 50 wide
    let call_l = l + 96.0;
    let call_clip = Rect::from_min_max(
        egui::pos2(call_l, rect.top()),
        egui::pos2((age_r.left() - 10.0).max(call_l), rect.bottom()),
    );
    ui.painter_at(call_clip).text(
        egui::pos2(call_l, y),
        egui::Align2::LEFT_CENTER,
        &x.call,
        mono.clone(),
        call_c,
    );
    crate::theme::focus_ring(ui, &resp);
    let name = format!("{} {} {}", x.call, x.freq, word);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &name));
    resp.on_hover_text(format!("{glyph} {word}"))
}

/// The age of a reading in the units alone (`2 s`, `3 min`), for the narrow column of the list; empty before the first reading.
pub fn short_age(age: Option<f64>) -> String {
    match age {
        None => String::new(),
        Some(a) if a < 60.0 => format!("{} s", a.round()),
        Some(a) => format!("{} min", (a / 60.0).round()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ticks_keep_their_distance() {
        assert_eq!(tick_step((400.0, 1600.0), 1200.0), 100.0);
        assert_eq!(tick_step((400.0, 1600.0), 600.0), 200.0);
        assert_eq!(tick_step((0.0, 4000.0), 400.0), 1000.0);
        assert_eq!(tick_step((700.0, 2300.0), 300.0), 500.0);
    }

    #[test]
    fn the_short_age_has_the_units_alone() {
        assert_eq!(short_age(None), "");
        assert_eq!(short_age(Some(2.4)), "2 s");
        assert_eq!(short_age(Some(150.0)), "3 min");
    }

    #[test]
    fn t6610_the_group_word_leaves_the_line_of_the_callsign_when_it_does_not_fit() {
        assert!(head_on_one_line(80.0, 120.0, 260.0));
        assert!(head_on_one_line(80.0, 168.0, 260.0));
        assert!(!head_on_one_line(80.0, 169.0, 260.0));
        assert!(!head_on_one_line(80.0, 240.0, 260.0));
    }

    #[test]
    fn the_group_shapes_differ() {
        assert_ne!(group_glyph(None), cw_lang::sap::Group::Window.glyph());
    }
}

#[cfg(test)]
mod draw_tests {
    use super::*;
    use cw_lang::radar::{Freshness, RadarMode};

    fn row(channel: u32, freq: f64, mode: RadarMode) -> RadarRow {
        RadarRow {
            channel,
            mode,
            freq_hz: freq,
            call: None,
            first_call: false,
            last_read_s: Some(9.0),
            age_s: Some(1.0),
            freshness: Freshness::Live,
            closed_for_s: None,
            wpm: (mode == RadarMode::Cw).then_some(24.0),
            last_wpm: None,
            baud: (mode == RadarMode::Rtty).then_some(45.45),
            shift_hz: (mode == RadarMode::Rtty).then_some(170.0),
            snr_db: Some(12.0),
            doubt: None,
            tail: "CQ TEST".to_string(),
            phase: None,
            cq_count: 0,
            events: Vec::new(),
        }
    }

    fn nine() -> Vec<RadarRow> {
        let f = [702.0, 710.0, 718.0, 731.0, 745.0, 760.0, 802.0, 815.0];
        let mut v: Vec<RadarRow> = f
            .iter()
            .enumerate()
            .map(|(i, &h)| row(i as u32 + 1, h, RadarMode::Cw))
            .collect();
        v.push(row(9, 2210.0, RadarMode::Rtty));
        v
    }

    #[test]
    fn the_map_look_draws_nine_stations_with_and_without_a_window() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let rows = nine();
        for window in [None, Some((300.0, 1200.0)), Some((5000.0, 6000.0))] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                let o = show_map_look(
                    ui,
                    &rows,
                    &view,
                    &[],
                    &MapOpts {
                        window_hz: window,
                        pills: false,
                        reveal: false,
                    },
                    &theme,
                    None,
                );
                assert_eq!(o.act, None, "no click, no action");
            });
            out.textures_delta.clear();
        }
    }

    /// T66.12b: the points order the queue and are not shown: neither the details card nor the line of the list
    /// carries the number of a scored station or the unit of the points.
    #[test]
    fn t6612b_the_details_card_and_the_list_line_show_no_points() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let mut r = row(1, 702.0, RadarMode::Cw);
        r.call = Some(cw_lang::radar::RadarCall {
            text: "DL1ABC".into(),
            uncertain: false,
            in_book: true,
        });
        let score = cw_lang::sap::score_row(&r, &cw_lang::sap::Profile::default());
        let pts = score.points.expect("the row is scored").to_string();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            show_details(ui, &r, Some(&score), None, false, false, &theme);
            let id = ui.scope_id().with("line");
            show_list_line(ui, id, &r, Some(&score), Some("1".into()), false, &theme);
        });
        out.textures_delta.clear();
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains("DL1ABC")), "{texts:?}");
        assert!(
            !texts
                .iter()
                .any(|t| t.split_whitespace().any(|w| w == pts) || t.contains("pkt")),
            "{texts:?}"
        );
    }

    /// The texts drawn by one frame of the details card of `r`, with the pointer at `at` (a tooltip needs the pointer to rest over its widget).
    fn details_texts(
        ctx: &egui::Context,
        r: &RadarRow,
        at: Option<egui::Pos2>,
    ) -> Vec<(String, egui::Pos2)> {
        let theme = Theme::dark();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(380.0, 600.0),
            )),
            events: at.map(egui::Event::PointerMoved).into_iter().collect(),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            show_details(ui, r, None, None, false, false, &theme);
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos)),
                _ => None,
            })
            .collect()
    }

    /// The details card says "no phase recognised" before the end of the transmission when no phase is known, and a callsign that is not sure
    /// yet has the tooltip that says so: as the page's `detailsItem` (code review of T66.15: the program had neither).
    #[test]
    fn the_details_card_says_when_no_phase_is_recognised_and_when_the_callsign_is_unsure() {
        let mut r = row(1, 702.0, RadarMode::Cw);
        r.call = Some(cw_lang::radar::RadarCall {
            text: "DL1AB".into(),
            uncertain: true,
            in_book: false,
        });
        let none = crate::strings::s().radar_phase_none;
        let unsure = crate::strings::s().radar_call_unsure;
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
        let first = details_texts(&ctx, &r, None);
        assert!(first.iter().any(|(t, _)| t == none), "{first:?}");
        assert!(
            first.iter().any(|(t, _)| t.contains("CQ TEST")),
            "the end of the transmission stays: {first:?}"
        );
        assert!(
            !first.iter().any(|(t, _)| t == unsure),
            "no tooltip without the pointer: {first:?}"
        );
        let (_, call_at) = first
            .iter()
            .find(|(t, _)| t == "DL1AB?") // the text of an unsure callsign ends with `?` (`call_text`)
            .unwrap_or_else(|| panic!("the callsign is drawn: {first:?}"));
        let over = *call_at + egui::vec2(6.0, 8.0);
        let mut shown = false;
        for _ in 0..4 {
            shown |= details_texts(&ctx, &r, Some(over))
                .iter()
                .any(|(t, _)| t == unsure);
        }
        assert!(shown, "the unsure callsign has its tooltip");
        // a sure callsign has no such tooltip, and a recognised phase replaces the words of "no phase"
        r.call = Some(cw_lang::radar::RadarCall {
            text: "DL1ABC".into(),
            uncertain: false,
            in_book: true,
        });
        r.phase = Some(cw_lang::radar::RadarPhase {
            kind: cw_lang::radar::PhaseKind::Cq,
            source: cw_lang::radar::PhaseSource::Words,
            t_end: 0.0,
            ongoing: false,
            quote: "CQ TEST".into(),
        });
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
        let first = details_texts(&ctx, &r, None);
        assert!(!first.iter().any(|(t, _)| t == none), "{first:?}");
        let (_, call_at) = first
            .iter()
            .find(|(t, _)| t == "DL1ABC")
            .unwrap_or_else(|| panic!("the callsign is drawn: {first:?}"));
        let over = *call_at + egui::vec2(6.0, 8.0);
        for _ in 0..4 {
            assert!(!details_texts(&ctx, &r, Some(over))
                .iter()
                .any(|(t, _)| t == unsure));
        }
    }

    /// Up to 720 points of window there is no details card (T66.9).
    #[test]
    fn t669_a_low_window_has_no_details() {
        let theme = Theme::dark();
        let rows = nine();
        let at = |h: f32| {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, h),
                )),
                ..Default::default()
            };
            let (mut start, mut end) = (0.0, 0.0);
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    let mut view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                    view.queue.selected = Some(1);
                    start = ui.cursor().top();
                    show_map_look(
                        ui,
                        &rows,
                        &view,
                        &[],
                        &MapOpts {
                            window_hz: None,
                            pills: false,
                            reveal: false,
                        },
                        &theme,
                        Some(40.0),
                    );
                    end = ui.cursor().top();
                });
                out.textures_delta.clear();
            }
            end - start
        };
        let low_h = at(720.0);
        let high_h = at(721.0);
        assert!(
            low_h + 40.0 < high_h,
            "no details card in a low window: {low_h} vs {high_h}"
        );
    }

    /// The card in a window with a panel that scrolls around it: a list of two whole lines (100 points) in a low window, all lines in a high one.
    struct Scene {
        ctx: egui::Context,
        rows: Vec<RadarRow>,
        view: SapView,
        window_h: f32,
        list_h: Option<f32>,
    }

    /// What one frame of the [`Scene`] drew.
    struct Seen {
        act: Option<(ActionKind, Option<u32>)>,
        /// The station outside the queue the card shows.
        outside: Option<u32>,
        /// The offset of the panel.
        panel: f32,
        /// The pitches whose lines are whole on the screen, in their order.
        lines: Vec<String>,
        /// The texts with their centres.
        texts: Vec<(String, egui::Pos2)>,
        /// The name of the widget with the keyboard focus.
        focused: String,
    }

    impl Seen {
        fn at(&self, text: &str) -> egui::Pos2 {
            let t = self.texts.iter().find(|t| t.0 == text);
            t.unwrap_or_else(|| panic!("{text} is not drawn")).1
        }
    }

    impl Scene {
        /// Eight CW stations and an RTTY one; the first three are the queue, the first one is chosen.
        fn new(window_h: f32, list_h: Option<f32>) -> Self {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            ctx.enable_accesskit();
            ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
            let rows = nine();
            let mut view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
            view.queue.pinned = None;
            view.queue.slots = vec![1, 2, 3];
            view.queue.selected = Some(1);
            let mut scene = Self {
                ctx,
                rows,
                view,
                window_h,
                list_h,
            };
            scene.frame(false, vec![]);
            scene.view.queue.epoch += 1;
            scene
        }

        fn frame(&self, reveal: bool, events: Vec<egui::Event>) -> Seen {
            let size = egui::vec2(300.0, self.window_h);
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let (mut act, mut outside, mut panel) = (None, None, 0.0_f32);
            let mut out = self.ctx.run_ui(input, |ui| {
                let opts = MapOpts {
                    window_hz: None,
                    pills: false,
                    reveal,
                };
                let area = egui::ScrollArea::vertical().show(ui, |ui| {
                    let (rows, view, theme) = (&self.rows, &self.view, Theme::dark());
                    act = show_map_look(ui, rows, view, &[], &opts, &theme, self.list_h).act;
                    outside = focus_get(ui, ui.scope_id().with("radar-focus"), view);
                    ui.add_space(600.0);
                });
                panel = area.state.clamped_offset().y;
            });
            out.textures_delta.clear();
            let texts = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t, c.clip_rect)),
                _ => None,
            });
            let whole = |clip: &Rect| clip.height() >= crate::theme::TOUCH_MIN - 1.0;
            Seen {
                act,
                outside,
                panel,
                lines: texts
                    .clone()
                    .filter(|(text, _, clip)| text.ends_with("\u{a0}Hz") && whole(clip))
                    .map(|(text, ..)| text.replace("\u{a0}Hz", ""))
                    .collect(),
                texts: texts
                    .map(|(text, t, _)| (text, t.pos + t.galley.size() / 2.0))
                    .collect(),
                focused: out
                    .platform_output
                    .accesskit_update
                    .and_then(|u| {
                        let node = u.nodes.iter().find(|(id, _)| *id == u.focus);
                        node.and_then(|(_, n)| n.label().map(str::to_string))
                    })
                    .unwrap_or_default(),
            }
        }

        fn button(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]
        }

        /// A click: the action it gives, and what is seen after it (egui draws the new place one frame after it has scrolled).
        fn click(&self, at: egui::Pos2) -> (Option<(ActionKind, Option<u32>)>, Seen) {
            self.frame(false, vec![egui::Event::PointerMoved(at)]);
            self.frame(false, Self::button(at, true));
            let act = self.frame(false, Self::button(at, false)).act;
            self.frame(false, vec![]);
            (act, self.frame(false, vec![]))
        }

        fn tab(&self) -> Seen {
            let key = egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(false, vec![key]);
            self.frame(false, vec![])
        }

        /// A new list in which the station leads its group: the queue when it has a place there, else the others.
        fn lead(&mut self, channel: u32) {
            let slots = &mut self.view.queue.slots;
            if let Some(i) = slots.iter().position(|&c| c == channel) {
                slots[..=i].rotate_right(1);
            }
            for s in &mut self.view.scores {
                s.points = s.points.map(|p| {
                    if s.channel == channel {
                        1000
                    } else {
                        p.min(999)
                    }
                });
            }
        }
    }

    /// The lines go by the numbers of the queue (`[P]`, `[1]`, `[2]`, `[3]`) whatever the points say, then the others by points (decision
    /// 2026-12-22).
    #[test]
    fn the_lines_go_by_the_numbers_of_the_queue() {
        let mut high = Scene::new(2000.0, None);
        high.view.queue.slots = vec![3, 1, 2];
        high.view.queue.pinned = Some(5);
        for s in &mut high.view.scores {
            // the more points the later the place: in the queue they must not count, outside it they lead
            s.points = Some(s.channel);
        }
        let lines = high.frame(false, vec![]).lines;
        // the first pitch is that of the details card
        assert_eq!(lines[..5], ["702", "745", "718", "702", "710"]);
        assert_eq!(lines[5..], ["2210", "815", "802", "760", "731"]);
    }

    /// The wheel over the list of a low window moves the panel while the panel cuts the list at the edge the wheel goes to, then the lines
    ///.
    #[test]
    fn the_wheel_moves_the_panel_until_the_list_is_whole_in_view() {
        let low = |window_h: f32| {
            let s = Scene::new(window_h, Some(100.0));
            // the pointer over the first line
            let at = s.frame(false, vec![]).at("702\u{a0}Hz");
            s.frame(false, vec![egui::Event::PointerMoved(at)]);
            s
        };
        let wheel = |s: &Scene, y: f32| {
            let e = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, y),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            };
            s.frame(false, vec![e]);
            // the scrolling is spread over some frames
            for _ in 0..30 {
                s.frame(false, vec![]);
            }
            s.frame(false, vec![])
        };
        let whole = low(400.0);
        let list_top = whole.frame(false, vec![]).at("702\u{a0}Hz").y - 22.0;
        let seen = wheel(&whole, -46.0);
        assert!(seen.panel.abs() < 0.5, "the panel moved: {}", seen.panel);
        assert_eq!(seen.lines, ["710", "718"], "the lines move");
        // a window that shows the first line and 16 points of the second one: the panel comes first
        let cut = low(list_top + 60.0);
        let seen = wheel(&cut, -20.0);
        assert!((seen.panel - 20.0).abs() < 1.0, "panel {}", seen.panel);
        assert!(
            (cut.frame(false, vec![]).at("702\u{a0}Hz").y - (list_top + 2.0)).abs() < 1.5,
            "the first line moved with the panel only"
        );
        let seen = wheel(&cut, -64.0);
        assert!((38.0..60.0).contains(&seen.panel), "panel {}", seen.panel);
        assert_eq!(
            seen.lines,
            ["710", "718"],
            "then the lines, the list is whole"
        );
        // and back: the lines first; the panel takes only what they leave
        let back = wheel(&cut, 46.0);
        assert!(seen.panel - back.panel < 10.0, "panel {}", back.panel);
        assert_eq!(back.lines, ["702", "710"]);
    }

    /// A station clicked outside the queue is forgotten when the choice changes: it does not come back with the old choice (as on the page).
    #[test]
    fn an_old_click_does_not_come_back_with_the_old_choice() {
        let mut high = Scene::new(2000.0, None);
        let at = high.frame(false, vec![]).at("815\u{a0}Hz");
        assert_eq!(high.click(at).1.outside, Some(8));
        for choice in [2, 1] {
            high.view.queue.selected = Some(choice);
            assert_eq!(high.frame(false, vec![]).outside, None, "choice {choice}");
        }
    }

    /// The line of the station the card shows has a frame in the colour of its group; the others have none.
    #[test]
    fn the_chosen_line_has_a_frame_in_the_colour_of_its_group() {
        let theme = Theme::dark();
        let frames = |chosen: bool| {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let id = ui.scope_id().with("line");
                show_list_line(ui, id, &nine()[0], None, None, chosen, &theme);
            });
            out.textures_delta.clear();
            let rects = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.stroke),
                _ => None,
            });
            rects.collect::<Vec<_>>()
        };
        assert_eq!(frames(true), [Stroke::new(1.0, theme.outside_color())]);
        assert!(frames(false).is_empty());
    }

    /// The list of a low window stays where it is scrolled when the choice changes with a new list, and shows the line of the choice after an action
    /// of the queue (`MapOpts::reveal`); the panel around the cards does not move (UX review of 2026-12-22; the page's `RadarView.revealChosen`).
    #[test]
    fn the_line_of_the_choice_comes_into_view_after_an_action_only() {
        let mut low = Scene::new(400.0, Some(100.0));
        // the lines: the queue (702, 710, 718 Hz), then the others by points and channel
        assert_eq!(low.frame(false, vec![]).lines, ["702", "710"]);
        // the choice goes to the last line of the queue with a new list: nothing moves; after an action its line is in view
        for (choice, before, after) in [
            (3, ["702", "710"], ["710", "718"]),
            (1, ["710", "718"], ["702", "710"]),
        ] {
            low.view.queue.selected = Some(choice);
            let kept = low.frame(false, vec![]).lines;
            assert_eq!(kept, before, "a new list moves nothing");
            low.frame(true, vec![]);
            low.frame(false, vec![]); // egui draws the new place one frame after it has scrolled
            let seen = low.frame(false, vec![]);
            assert_eq!(seen.lines, after, "after an action");
            assert!(seen.panel.abs() < 0.5, "the panel stays: {}", seen.panel);
        }
    }

    /// A pin carries no callsign and a low window has no details card, so a click on a pin brings the line of its station into view, be it of the
    /// queue or not (UX review of 2026-12-22).
    #[test]
    fn a_click_on_a_pin_brings_the_line_of_its_station_into_view() {
        let low = Scene::new(400.0, Some(100.0));
        let seen = low.frame(false, vec![]);
        // the pin of the RTTY station, which has no place in the queue, stands alone at the right end of the map
        let shape = |t: &&(String, egui::Pos2)| {
            let mut c = t.0.chars();
            c.next().is_some_and(|x| !x.is_ascii_digit()) && c.next().is_none()
        };
        let shapes = seen.texts.iter().filter(shape).map(|t| t.1);
        let rtty = shapes.max_by(|a, b| a.x.total_cmp(&b.x));
        let (act, after) = low.click(seen.at("3"));
        assert_eq!(act, Some((ActionKind::Select, Some(3))));
        assert_eq!(after.lines, ["710", "718"]);
        let (act, after) = low.click(rtty.expect("a pin with a shape"));
        assert_eq!((act, after.outside), (None, Some(9)));
        assert_eq!(after.lines.last().map(String::as_str), Some("2210"));
        assert!(after.panel.abs() < 0.5, "the panel stays: {}", after.panel);
    }

    /// A click on a line of a station outside the queue shows that station, in the list that scrolls and in the one that does not (its scroll area has
    /// a scope of its own, and the click was stored there and lost); an action of the queue goes back to the choice of the queue.
    #[test]
    fn a_click_on_a_line_outside_the_queue_shows_its_station_until_an_action() {
        for (window_h, list_h) in [(400.0, Some(100.0)), (1400.0, None)] {
            let mut scene = Scene::new(window_h, list_h);
            scene.view.queue.slots = vec![1];
            let seen = scene.frame(false, vec![]);
            let last = seen.lines.last().expect("a line").clone();
            let station = scene.rows.iter().find(|r| r.freq_hz.to_string() == last);
            let channel = station.map(|r| r.channel);
            assert_ne!(channel, Some(1), "not the station of the queue");
            let (act, after) = scene.click(seen.at(&format!("{last}\u{a0}Hz")));
            assert_eq!((act, after.outside), (None, channel), "{window_h}");
            assert_eq!(after.lines.last(), Some(&last), "the lines stand");
            assert_eq!(scene.frame(true, vec![]).outside, None, "{window_h}");
        }
    }

    /// A line is known by its station, not by its place: when a new list changes the order while the button is down, the station that was pressed is
    /// chosen, not the one that has come under the pointer (UX review of 2026-12-22).
    #[test]
    fn a_press_on_a_line_is_one_on_its_station_when_the_order_changes() {
        let mut low = Scene::new(400.0, Some(100.0));
        let at = low.frame(false, vec![]).at("702\u{a0}Hz");
        low.frame(false, vec![egui::Event::PointerMoved(at)]);
        low.frame(false, Scene::button(at, true));
        low.lead(2);
        let seen = low.frame(false, vec![]);
        assert_eq!(
            seen.lines,
            ["710", "702"],
            "another line is under the pointer"
        );
        let act = low.frame(false, Scene::button(at, false)).act;
        assert_eq!(act, Some((ActionKind::Select, Some(1))));
    }

    /// The keyboard focus of a line stays with its station when the order changes; when the station leaves, the line in its place takes it, or the
    /// last one (SPEC §26.2b; the page's `keepFocus`).
    #[test]
    fn the_focus_of_a_line_stays_with_its_station_or_in_its_place() {
        let mut low = Scene::new(400.0, Some(100.0));
        let on = |s: &Seen, hz: &str| assert!(s.focused.contains(hz), "{hz}: {:?}", s.focused);
        low.tab(); // the map
        on(&low.tab(), "702 Hz");
        on(&low.tab(), "710 Hz");
        low.lead(2);
        on(&low.frame(false, vec![]), "710 Hz");
        low.lead(1);
        on(&low.frame(false, vec![]), "710 Hz");
        low.rows.retain(|r| r.channel != 2);
        on(&low.frame(false, vec![]), "718 Hz");
        on(&low.frame(false, vec![]), "718 Hz");
        low.rows.retain(|r| r.channel == 1);
        on(&low.frame(false, vec![]), "702 Hz");
    }

    /// The pitch and the callsign of a line have room between them, also from 1000 Hz on (UX review of 2026-12-22: "1400 HzI2CCC").
    #[test]
    fn the_pitch_of_a_line_does_not_touch_the_callsign() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let mut r = row(1, 3456.0, RadarMode::Cw);
        r.call = Some(cw_lang::radar::RadarCall {
            text: "I2CCC".into(),
            uncertain: false,
            in_book: true,
        });
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let id = ui.scope_id().with("line");
            show_list_line(ui, id, &r, None, None, false, &theme);
        });
        out.textures_delta.clear();
        let place = |text: &str| {
            out.shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some((t.pos.x, t.pos.x + t.galley.size().x))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{text} is not drawn"))
        };
        let (pitch, call) = (place("3456\u{a0}Hz"), place("I2CCC"));
        assert!(call.0 - pitch.1 >= 4.0, "{pitch:?} {call:?}");
    }

    /// T66.11: the arrows of the map go from pin to pin in the order of pitch, whatever the order the pins are placed in.
    #[test]
    fn t6611_the_arrows_of_the_map_go_in_the_order_of_pitch() {
        use crate::cards::ListKey::{First, Last, Next, Prev};
        let pins = [(1200.0, 1), (700.0, 4), (900.0, 2), (1500.0, 3)];
        assert_eq!(pin_step(&pins, None, First), Some(4));
        assert_eq!(pin_step(&pins, None, Next), Some(4));
        assert_eq!(pin_step(&pins, None, Last), Some(3));
        assert_eq!(pin_step(&pins, Some(4), Next), Some(2));
        assert_eq!(pin_step(&pins, Some(2), Next), Some(1));
        assert_eq!(pin_step(&pins, Some(1), Prev), Some(2));
        assert_eq!(
            pin_step(&pins, Some(3), Next),
            Some(3),
            "stays at the top end"
        );
        assert_eq!(
            pin_step(&pins, Some(4), Prev),
            Some(4),
            "stays at the bottom end"
        );
        assert_eq!(
            pin_step(&pins, Some(99), Next),
            Some(4),
            "a channel gone starts low"
        );
        assert_eq!(pin_step(&[], None, First), None);
        // the same pitch: by channel
        assert_eq!(pin_step(&[(700.0, 5), (700.0, 2)], None, First), Some(2));
    }

    /// T66.11: the map is one Tab stop; while it has the focus the arrows move the stop of the pins and keep the focus on the map, and Enter
    /// picks the pin (as a click on it).
    #[test]
    fn t6611_the_map_takes_the_keyboard() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let rows = nine();
        let key = |k: egui::Key| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |events: Vec<egui::Event>| {
            let mut res = (None, None);
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                    let o = show_map_look(
                        ui,
                        &rows,
                        &view,
                        &[],
                        &MapOpts {
                            window_hz: None,
                            pills: false,
                            reveal: false,
                        },
                        &theme,
                        None,
                    );
                    res = (
                        o.act,
                        focus_get(ui, ui.scope_id().with("radar-focus"), &view),
                    );
                },
            );
            out.textures_delta.clear();
            // the name of the focused widget for the screen reader: the map's starts with its label
            let focused_name = out.platform_output.accesskit_update.and_then(|u| {
                u.nodes
                    .iter()
                    .find(|(id, _)| *id == u.focus)
                    .and_then(|(_, n)| n.label().map(str::to_string))
            });
            (res, ctx.memory(|m| m.focused()), focused_name)
        };
        ctx.enable_accesskit();
        let named = |events| frame(events);
        let frame = |events| {
            let (res, f, _) = named(events);
            (res, f)
        };
        frame(vec![]);
        let (_, map, name) = named(vec![key(egui::Key::Tab)]);
        assert!(map.is_some(), "Tab reaches a widget");
        assert!(
            name.as_deref()
                .is_some_and(|n| n.starts_with(txt().radar_map_label)),
            "the first Tab stop is the map: {name:?}"
        );
        frame(vec![]);
        for k in [
            egui::Key::Home,
            egui::Key::ArrowRight,
            egui::Key::ArrowRight,
        ] {
            let (_, f) = frame(vec![key(k)]);
            assert_eq!(f, map, "{k:?} keeps the focus on the map");
        }
        let ((act, focus), f) = frame(vec![key(egui::Key::Enter)]);
        assert_eq!(f, map);
        // the third pin from the bottom of the band is channel 3 (718 Hz): in the queue Enter chooses it, outside the details card shows it
        assert!(
            act == Some((ActionKind::Select, Some(3))) || focus == Some(3),
            "Enter picks channel 3: {act:?} {focus:?}"
        );
        let (_, f) = frame(vec![key(egui::Key::Tab)]);
        assert_ne!(f, map, "Tab leaves the map at once");
    }

    #[test]
    fn a_pin_has_a_mark_the_shape_of_its_group_and_a_name_with_the_pitch() {
        let r = row(1, 612.4, RadarMode::Cw);
        assert_eq!(pin_text(Some("1"), None), "1");
        assert!(pin_text(None, None).starts_with(OUTSIDE_GLYPH));
        assert!(pin_name(&r, None).contains("612"));
    }

    #[test]
    fn the_pins_of_the_cluster_are_ordered_best_first_and_all_on_the_map() {
        let rows = nine();
        let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
        let order = pin_order(&rows, &view);
        assert_eq!(order.len(), 9, "CW and RTTY are on equal terms");
    }

    #[test]
    fn a_pill_is_the_word_of_the_phase_and_a_supposition_has_a_question_mark() {
        use cw_lang::radar::{EventPill, PhaseKind};
        let ev = |kind: PhaseKind| EventPill {
            kind,
            supposition: kind.is_supposition(),
            count: 1,
            quote: "TU".into(),
        };
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(
                pill_text(&ev(PhaseKind::Cq)),
                crate::strings::s().radar_phase_cq
            );
            let end = pill_text(&ev(PhaseKind::Closing));
            assert!(end.ends_with('?'), "{end}");
            assert!(!pill_text(&ev(PhaseKind::Exchange)).ends_with('?'));
            // two transmissions in a row with the same phase are one pill with a count
            let two = EventPill {
                count: 2,
                ..ev(PhaseKind::Exchange)
            };
            assert!(pill_text(&two).ends_with(" ×2"), "{}", pill_text(&two));
        });
    }

    #[test]
    fn the_details_card_does_not_repeat_the_probable_end_of_the_phase_line() {
        use cw_lang::radar::{PhaseKind, PhaseSource, RadarPhase};
        use cw_lang::sap::{Group, Reason, ReasonKind};
        let r = |kind, fact| Reason {
            kind,
            value: None,
            fact,
        };
        let s = Score {
            channel: 1,
            outside: None,
            free: cw_lang::chase::Free::Unknown,
            group: Group::Prepare,
            window_left_s: None,
            points: Some(41),
            coverage: 1.0,
            parts: Vec::new(),
            reasons: vec![r(ReasonKind::Ending, false), r(ReasonKind::TempoOk, true)],
            caveats: vec![r(ReasonKind::Ending, false)],
        };
        let phase = |kind| RadarPhase {
            kind,
            source: PhaseSource::WordsAndStation,
            t_end: 1.0,
            ongoing: false,
            quote: "TU".into(),
        };
        let d = detail_score(&s, Some(&phase(PhaseKind::Closing)));
        assert_eq!(d.reasons, vec![r(ReasonKind::TempoOk, true)]);
        assert!(d.caveats.is_empty());
        // another phase, or none: the reasons stay as they are
        assert_eq!(detail_score(&s, Some(&phase(PhaseKind::Cq))), s);
        assert_eq!(detail_score(&s, None), s);
    }
}
