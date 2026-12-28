//! The card of the next stations (FUNC2.9), the first thing of the panel of the Contest area: where the radio is, up to three stations to go to
//! with what is heard of them and whether they can be called, the button that tunes the radio, the buttons of the queue, and what was left out.
//! Its height does not change with what it says: no button may move away from under the pointer. Only until the first station of a session has stood in
//! it, and while no radio is connected, is it one line ([`has_stations`], T67.33a), so that an empty card does not push the exchange card down. The page has the
//! same card without the radio (`QueueView` of `web/radar.js`).

use crate::home::{home_text, HOME_KEY};
use crate::radar_ui::{left_text, sap_texts};
use crate::rig::NoteTone;
use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::chase::Free;
use cw_lang::exch_card::ListedCall;
use cw_lang::radar::RadarRow;
use cw_lang::sap::{ActionKind, AwayView, QueueView, SapView, Score};
use eframe::egui;
use egui::{Align2, FontId, Rect, Sense, Stroke, StrokeKind};

/// A window lower than this has two stations in the card and the buttons in one line (the page: `max-height: 699px`).
pub const LOW_CARD_H: f32 = 700.0;
/// The height of a station, and in a low window, points.
const ROW_H: [f32; 2] = [44.0, 38.0];
/// The height of the two lines of the radio, points.
const HERE_H: f32 = 38.0;
/// The height of the button that tunes the radio, and in a low window, points.
const TUNE_H: [f32; 2] = [32.0, 28.0];
/// The height of the line of what was left out, points.
const AWAY_H: f32 = 20.0;
/// The key of the button.
pub const TUNE_KEY: &str = "Ctrl+Enter";

/// The stations for which the exchange card shows a callsign of the list, by their channel (T67.20).
pub type ListedStations = std::collections::BTreeMap<u32, cw_lang::exch_card::ListedCall>;

/// Where the radio is, in words.
#[derive(Clone, Debug, PartialEq)]
pub struct HereLine {
    /// The station it was tuned to from the queue, empty when there is none.
    pub name: String,
    /// The frequency, kHz.
    pub khz: String,
    /// What the check says, and what it knows more.
    pub word: String,
    /// How it is meant.
    pub tone: NoteTone,
    /// The SDR in the background should bring stations and does not (FUNC2.12).
    pub sdr_off: bool,
    /// Where the radio stood before the jump, kHz (FUNC2.13).
    pub home: Option<String>,
}

/// What the card asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextOut {
    /// An action of the queue.
    Act(ActionKind, Option<u32>),
    /// The button that tunes the radio: the same thing as the key.
    Tune,
    /// The button that takes the radio back: the same thing as its key.
    Back,
}

/// Whether the station can be called, in words.
pub fn free_text(f: Free) -> &'static str {
    match f {
        Free::Waiting => txt().next_free_waiting,
        Free::CallingCq => txt().next_free_cq,
        Free::RepeatsCq => txt().next_free_repeats,
        Free::Ending => txt().next_free_ending,
        Free::InContact => txt().next_free_busy,
        Free::Unknown => txt().next_free_unknown,
    }
}

/// The level of a station in words, empty without one. A station that only the SDR in the background hears says so: the radio does not.
pub fn heard_text(r: &RadarRow) -> String {
    if crate::ears::is_far(r.channel) {
        return r
            .snr_db
            .map_or("SDR".into(), |db| format!("SDR {db:.0} dB"));
    }
    r.snr_db.map_or(String::new(), |db| {
        fill(txt().next_heard, &[&format!("{db:.0}")])
    })
}

/// The callsign as it is shown: `?` when it is not sure, and for a station without one.
pub fn call_text(r: &RadarRow) -> String {
    match &r.call {
        Some(c) if c.uncertain => format!("{}?", c.text),
        Some(c) => c.text.clone(),
        None => "?".into(),
    }
}

/// The places of the card: the pinned station and the queue, `n` of them, the next station always among them.
pub fn places(q: &QueueView, n: usize) -> Vec<u32> {
    let all: Vec<u32> = q
        .pinned
        .into_iter()
        .chain(q.slots.iter().copied())
        .collect();
    let at = q
        .next_station()
        .and_then(|c| all.iter().position(|x| *x == c))
        .unwrap_or(0);
    let from = (at + 1).saturating_sub(n);
    all.into_iter().skip(from).take(n).collect()
}

/// Whether the card has more to show than that there is no station yet: a place, a station that was left out, a lost one, the way back, or stations
/// that are all worked. Once it has, the card stays open to the end of the session (`CwApp::next_open`), whatever leaves it.
pub fn has_stations(sap: &SapView) -> bool {
    let q = &sap.queue;
    let worked = |s: &Score| s.outside == Some(cw_lang::sap::Outside::Worked);
    q.pinned.is_some()
        || !q.slots.is_empty()
        || !q.away.is_empty()
        || q.lost.is_some()
        || q.can_back
        || sap.scores.iter().any(worked)
}

/// The card while no station has stood in it: the title with "none yet" at its end, one line; the tooltip says when one comes.
pub fn show_empty_card(ui: &mut egui::Ui, theme: &Theme) {
    title_line(ui, None, true, theme);
}

/// The title of the card; at its right end that the SDR in the background is off, else, in an empty card, that there is no station yet.
fn title_line(ui: &mut egui::Ui, here: Option<&HereLine>, empty: bool, theme: &Theme) {
    let size = egui::vec2(ui.available_width(), AWAY_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let title = txt().next_title;
    let sdr_off = here.is_some_and(|h| h.sdr_off);
    // in the room of the title, so that nothing moves; without it the band would only look empty
    let end = if sdr_off {
        Some((txt().ears_card_off, txt().ears_card_off_tip, theme.warn))
    } else {
        empty.then(|| (txt().next_empty, txt().next_none, theme.text_dim))
    };
    let name = match (empty, end) {
        (true, Some((text, tip, _))) => format!("{title}: {text}. {tip}"),
        _ => title.to_string(),
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &name));
    let mut right = rect.right();
    if let Some((text, tip, ink)) = end {
        let small = FontId::proportional(f32::from(theme.caption_pt));
        let at = egui::pos2(rect.right() - 2.0, rect.center().y);
        let drawn = ui
            .painter()
            .text(at, Align2::RIGHT_CENTER, text, small, ink);
        right = drawn.left() - 6.0;
        resp.on_hover_text(tip);
    }
    let form = egui::TextFormat::simple(FontId::proportional(14.0), theme.text);
    let at = egui::pos2(rect.left() + 2.0, rect.center().y);
    cut(ui, at, right - at.x, title, form);
}

/// What a station is called where its frequency does not stand beside it: the callsign, and the frequency while it has none.
pub fn name_text(r: &RadarRow, freq: &dyn Fn(&RadarRow) -> String) -> String {
    match r.call {
        Some(_) => call_text(r),
        None => freq(r),
    }
}

/// A station that was left out, in words: `OH0X · 74 s`, or until its next CQ.
pub fn away_text(a: &AwayView, rows: &[RadarRow], freq: &dyn Fn(&RadarRow) -> String) -> String {
    let name = rows
        .iter()
        .find(|r| r.channel == a.channel)
        .map_or("?".into(), |r| name_text(r, freq));
    match a.left_s {
        Some(s) => format!("{name} · {s} s"),
        None => format!("{name} · {}", txt().next_away_cq),
    }
}

/// Whether the next station can be called now, as a fact: only then is the line of the compact bar green. The end of a contact is a supposition, and
/// over a CQ that goes on nobody calls.
pub fn next_is_free(sap: &SapView) -> bool {
    let next = sap.queue.next_station();
    let score = sap.scores.iter().find(|s| Some(s.channel) == next);
    matches!(score.map(|s| s.free), Some(Free::Waiting))
}

/// The lines of the compact bar with the next station, the longest first: the bar takes the first one it has room for. `freq` words the frequency,
/// `key` says that the key works. Empty while there is no next station.
pub fn bar_lines(
    rows: &[RadarRow],
    sap: &SapView,
    freq: &dyn Fn(&RadarRow) -> String,
    key: bool,
) -> Vec<String> {
    let Some(r) = sap
        .queue
        .next_station()
        .and_then(|c| rows.iter().find(|r| r.channel == c))
    else {
        return Vec::new();
    };
    let score = sap.scores.iter().find(|s| s.channel == r.channel);
    let free = match score.map(|s| s.free) {
        Some(Free::InContact) => txt().bar_busy.to_string(),
        Some(Free::Waiting) => txt().bar_free.to_string(),
        Some(Free::Ending) => format!("{}?", txt().bar_free),
        Some(f @ (Free::CallingCq | Free::RepeatsCq)) => free_text(f).to_string(),
        Some(Free::Unknown) | None => String::new(),
    };
    let head = format!("{}  {}", call_text(r), freq(r));
    let join = |parts: &[&str]| {
        let parts: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
        format!("· {}", fill(txt().bar_next, &[&parts.join("  ")]))
    };
    let left = score.and_then(left_text).unwrap_or_default();
    let key = if key { TUNE_KEY } else { "" };
    let mut out = vec![
        join(&[&head, &heard_text(r), &free, &left, key]),
        join(&[&head, &free, &left]),
        join(&[&head]),
        format!("\u{25b6} {head}"),
    ];
    out.dedup();
    out
}

fn text_w(ui: &egui::Ui, text: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
        .size()
        .x
}

/// Writes `text` from `at` in at most `room` points, cut with `…`.
fn cut(ui: &egui::Ui, at: egui::Pos2, room: f32, text: &str, mut format: egui::TextFormat) -> f32 {
    format.valign = egui::Align::Center;
    let colour = format.color;
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(1.0));
    let galley = ui.painter().layout_job(job);
    let size = galley.size();
    ui.painter()
        .galley(egui::pos2(at.x, at.y - size.y / 2.0), galley, colour);
    size.x
}

/// What stands at the left of the second line of a station: the callsign that the exchange card shows when it is one of the list, for the queue keeps what
/// the channel has read and the operator would send and log that (T67.20); else the level, which the tooltip always has.
pub fn under_call(heard: &str, listed: Option<&ListedCall>) -> String {
    listed.map_or_else(|| heard.to_string(), |l| fill(txt().next_card, &[&l.shown]))
}

/// One station of the card, two lines. A click chooses it.
#[allow(clippy::too_many_arguments)]
fn station_row(
    ui: &mut egui::Ui,
    r: &RadarRow,
    score: Option<&Score>,
    tag: &str,
    next: bool,
    freq: &str,
    listed: Option<&ListedCall>,
    high: f32,
    theme: &Theme,
) -> bool {
    let id = ui.scope_id().with(("next-station", r.channel));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), high), Sense::hover());
    let resp = ui.interact(rect, id, Sense::click());
    let call = call_text(r);
    let heard = heard_text(r);
    let free = score.map_or(Free::Unknown, |s| s.free);
    let state = free_text(free);
    let under = under_call(&heard, listed);
    let name = match listed {
        Some(_) => format!("{tag}  {call}  {under}  {freq}  {heard}  {state}"),
        None => format!("{tag}  {call}  {freq}  {heard}  {state}"),
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, next, &name));
    if next {
        ui.painter().rect(
            rect,
            8.0,
            crate::theme::mix(theme.bg_panel, theme.call, 0.15),
            Stroke::new(1.0, theme.call),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 8.0, theme.bg_widget);
    }
    crate::theme::focus_ring(ui, &resp);
    let small = FontId::proportional(f32::from(theme.caption_pt));
    let mono = |pt: f32| FontId::monospace(pt);
    let (y1, y2) = (rect.center().y - 8.0, rect.center().y + 9.0);
    let (left, right) = (rect.left() + 26.0, rect.right() - 8.0);
    let tag_colour = if next { theme.call } else { theme.text_dim };
    let p = ui.painter().clone();
    let at = egui::pos2(rect.left() + 8.0, y1);
    p.text(at, Align2::LEFT_CENTER, tag, mono(12.0), tag_colour);
    let f = p.text(
        egui::pos2(right, y1),
        Align2::RIGHT_CENTER,
        freq,
        mono(14.0),
        theme.text,
    );
    let form = egui::TextFormat::simple(mono(16.0), theme.call);
    cut(ui, egui::pos2(left, y1), f.left() - 6.0 - left, &call, form);
    // a supposition is written in italics, as on the other cards
    let mut form = egui::TextFormat::simple(
        small.clone(),
        if free.is_free() {
            theme.ok
        } else {
            theme.text_dim
        },
    );
    form.italics = free == Free::Ending;
    let under_w = text_w(ui, &under, small.clone());
    let room = right - left - under_w - 8.0;
    let w = text_w(ui, state, small.clone()).min(room);
    p.text(
        egui::pos2(left, y2),
        Align2::LEFT_CENTER,
        &under,
        small,
        listed.map_or(theme.text_dim, |_| theme.text),
    );
    cut(ui, egui::pos2(right - w - 1.0, y2), w + 1.0, state, form);
    let why = score.and_then(sap_texts).map_or(Vec::new(), |x| {
        let facts = x.reasons.into_iter().map(|r| r.0);
        facts.chain(x.caveats).chain(x.left).collect()
    });
    let resp = resp.on_hover_ui(|ui| {
        ui.label(egui::RichText::new(&call).monospace().strong());
        ui.label(format!("{heard}  {state}").trim());
        if let Some(l) = listed {
            ui.label(format!("• {under}: {}", crate::listed::tip(&l.read)));
        }
        for w in &why {
            ui.label(format!("• {w}"));
        }
        if crate::ears::is_far(r.channel) {
            ui.label(format!("• {}", txt().ears_row_tip));
        }
    });
    resp.clicked()
}

/// The two lines of the radio.
fn here_lines(ui: &mut egui::Ui, h: &HereLine, theme: &Theme) {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), HERE_H), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 7.0, theme.bg_widget);
    let (l, r) = (rect.left() + 8.0, rect.right() - 8.0);
    let (y1, y2) = (rect.top() + 11.0, rect.top() + 27.0);
    let small = FontId::proportional(f32::from(theme.caption_pt));
    let at = egui::pos2(l, y1);
    let lead = p.text(
        at,
        Align2::LEFT_CENTER,
        txt().here_radio,
        small.clone(),
        theme.text_dim,
    );
    let f = p.text(
        egui::pos2(r, y1),
        Align2::RIGHT_CENTER,
        &h.khz,
        FontId::monospace(14.0),
        theme.text,
    );
    let x = lead.right() + 6.0;
    let form = egui::TextFormat::simple(FontId::monospace(14.0), theme.call);
    cut(ui, egui::pos2(x, y1), f.left() - 6.0 - x, &h.name, form);
    let form = egui::TextFormat::simple(small, h.tone.colour(theme));
    cut(ui, egui::pos2(l, y2), r - l, &h.word, form);
    let all = format!("{} {} {}  {}", txt().here_radio, h.name, h.khz, h.word);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &all));
    if !h.word.is_empty() {
        resp.on_hover_text(&h.word);
    }
}

/// The button that tunes the radio to `name`.
fn tune_button(ui: &mut egui::Ui, name: Option<&str>, high: f32, theme: &Theme) -> bool {
    let on = name.is_some();
    let sense = if on { Sense::click() } else { Sense::hover() };
    let size = egui::vec2(ui.available_width(), high);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    // names of their own: the focus stays on the button it is on
    let resp = ui.interact(rect, ui.scope_id().with("next-radio-tune"), sense);
    crate::topbar::report(ui, "radio-tune", rect);
    let text = fill(txt().next_tune, &[name.unwrap_or("\u{2013}")]);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, &text));
    let (edge, colour) = if on {
        (theme.call, theme.text)
    } else {
        (theme.edge, theme.text_dim.gamma_multiply(0.7))
    };
    let ground = if on && resp.hovered() {
        crate::theme::mix(theme.bg_widget, theme.call, 0.15)
    } else {
        theme.bg_widget
    };
    let p = ui.painter().clone();
    p.rect(
        rect,
        8.0,
        ground,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    crate::theme::focus_ring(ui, &resp);
    let (l, r) = (rect.left() + 10.0, rect.right() - 10.0);
    let key_font = FontId::monospace(12.0);
    let key_w = text_w(ui, TUNE_KEY, key_font.clone());
    let font = FontId::proportional(14.0);
    // the callsign is worth more than the name of the key, which the tooltip says too
    let both = text_w(ui, &text, font.clone()) + 10.0 + key_w <= r - l;
    if both {
        let at = egui::pos2(r, rect.center().y);
        p.text(at, Align2::RIGHT_CENTER, TUNE_KEY, key_font, theme.text_dim);
    }
    // beside the button of the way back the key goes under the text
    let two = !both && high >= TUNE_H[0];
    let y = rect.center().y - if two { 6.0 } else { 0.0 };
    if two {
        key_under(
            &p,
            egui::pos2(l, rect.bottom() - 8.0),
            Align2::LEFT_CENTER,
            TUNE_KEY,
            theme.text_dim,
        );
    }
    let form = egui::TextFormat::simple(font, colour);
    cut(ui, egui::pos2(l, y), r - l, &text, form);
    let held = held_click(ui);
    resp.on_hover_text(format!("{TUNE_KEY}  ·  {}", txt().sc_tune_next))
        .clicked()
        && !held
}

/// The name of a key in the lower line of a button.
fn key_under(p: &egui::Painter, at: egui::Pos2, align: Align2, key: &str, ink: egui::Color32) {
    p.text(at, align, key, FontId::monospace(10.0), ink);
}

/// The button that takes the radio back to `khz`, `wide` points. Without a place to come back to it keeps its room: the button beside it must not
/// grow under a second click, which would send the radio away again.
fn back_button(ui: &mut egui::Ui, khz: Option<&str>, wide: f32, high: f32, theme: &Theme) -> bool {
    let on = khz.is_some();
    let sense = if on { Sense::click() } else { Sense::hover() };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(wide, high), Sense::hover());
    let resp = ui.interact(rect, ui.scope_id().with("next-radio-back"), sense);
    crate::topbar::report(ui, "radio-back", rect);
    let text = home_text(khz);
    let name = format!("{text}  {}", txt().sc_tune_back);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, &name));
    let (ink, small) = if on {
        (theme.text, theme.text_dim)
    } else {
        let c = theme.text_dim.gamma_multiply(0.7);
        (c, c)
    };
    let ground = if on && resp.hovered() {
        crate::theme::mix(theme.bg_widget, theme.call, 0.15)
    } else {
        theme.bg_widget
    };
    let p = ui.painter().clone();
    let edge = Stroke::new(1.0, theme.edge);
    p.rect(rect, 8.0, ground, edge, StrokeKind::Inside);
    crate::theme::focus_ring(ui, &resp);
    let two = high >= TUNE_H[0];
    let at = rect.center() - egui::vec2(0.0, if two { 6.0 } else { 0.0 });
    p.text(at, Align2::CENTER_CENTER, &text, back_font(), ink);
    if two {
        let at = egui::pos2(rect.center().x, rect.bottom() - 8.0);
        key_under(&p, at, Align2::CENTER_CENTER, HOME_KEY, small);
    }
    let held = held_click(ui);
    let tip = format!("{HOME_KEY}  ·  {}", txt().sc_tune_back);
    resp.on_hover_text(tip).clicked() && !held
}

fn back_font() -> FontId {
    FontId::monospace(12.0)
}

/// A held Enter or Space clicks the button that has the focus again and again: one press is one tuning.
fn held_click(ui: &egui::Ui) -> bool {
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

/// What was left out, the newest first; a click brings a station back.
fn away_line(
    ui: &mut egui::Ui,
    rows: &[RadarRow],
    q: &QueueView,
    freq: &dyn Fn(&RadarRow) -> String,
    theme: &Theme,
) -> Option<u32> {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), AWAY_H), Sense::hover());
    if q.away.is_empty() {
        return None;
    }
    let font = FontId::proportional(f32::from(theme.caption_pt));
    let y = rect.center().y;
    let at = egui::pos2(rect.left() + 2.0, y);
    let p = ui.painter().clone();
    let lead = p.text(
        at,
        Align2::LEFT_CENTER,
        txt().next_away,
        font.clone(),
        theme.text_dim,
    );
    let mut x = lead.right() + 6.0;
    let mut back = None;
    let n = q.away.len();
    for (i, a) in q.away.iter().rev().enumerate() {
        let text = away_text(a, rows, freq);
        let more = if i + 1 < n { 24.0 } else { 0.0 };
        let room = rect.right() - x - more;
        let w = text_w(ui, &text, font.clone()) + 8.0;
        if i > 0 && w > room {
            let more = format!("+{}", n - i);
            let at = p.text(
                egui::pos2(x, y),
                Align2::LEFT_CENTER,
                more,
                font,
                theme.text_dim,
            );
            // the ones without room are named in the tooltip
            let rest = q.away.iter().rev().skip(i);
            let rest = rest.map(|a| away_text(a, rows, freq));
            let rest = rest.collect::<Vec<_>>().join("\n");
            let id = ui.scope_id().with("next-away-more");
            let resp = ui.interact(at, id, Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &rest));
            resp.on_hover_text(&rest);
            break;
        }
        let place = Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w.min(room), AWAY_H));
        let id = ui.scope_id().with(("next-away", a.channel));
        let resp = ui.interact(place, id, Sense::click());
        let name = format!("{}: {text}", txt().next_away_tip);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        if resp.hovered() {
            p.rect_filled(place, 5.0, theme.bg_widget);
        }
        crate::theme::focus_ring(ui, &resp);
        let form = egui::TextFormat::simple(font.clone(), theme.text);
        cut(ui, egui::pos2(x + 4.0, y), place.width() - 8.0, &text, form);
        if resp.on_hover_text(txt().next_away_tip).clicked() {
            back = Some(a.channel);
        }
        x = place.right() + 4.0;
    }
    back
}

/// Draws the inside of the card. `here`: where the radio is, `None` without a connected radio (then there is no button that tunes it either).
/// `freq` words the frequency of a station; `low`: two stations and the buttons in one line.
#[allow(clippy::too_many_arguments)]
pub fn show_next_card(
    ui: &mut egui::Ui,
    rows: &[RadarRow],
    sap: &SapView,
    here: Option<&HereLine>,
    freq: &dyn Fn(&RadarRow) -> String,
    listed: &ListedStations,
    low: bool,
    theme: &Theme,
) -> Option<NextOut> {
    let mut out = None;
    let q = &sap.queue;
    ui.spacing_mut().item_spacing.y = 4.0;
    // in a low window what was left out takes the place of the title: a line of its own would push the exchange card out of the window
    if low && !q.away.is_empty() {
        if let Some(c) = away_line(ui, rows, q, freq, theme) {
            out = Some(NextOut::Act(ActionKind::Restore, Some(c)));
        }
    } else {
        title_line(ui, here, false, theme);
    }
    if let Some(h) = here {
        here_lines(ui, h, theme);
    }
    let n = if low { 2 } else { 3 };
    let row_h = ROW_H[usize::from(low)];
    let list = places(q, n);
    let next = q.next_station();
    let find = |c: u32| rows.iter().find(|r| r.channel == c);
    let high = row_h * n as f32 + 4.0 * (n as f32 - 1.0);
    let top = ui.cursor().min.y;
    if list.is_empty() {
        // a station that was read and worked is not a missing one
        let done = |s: &cw_lang::sap::Score| s.outside == Some(cw_lang::sap::Outside::Worked);
        let why = if sap.scores.iter().any(done) {
            txt().next_worked
        } else {
            txt().next_none
        };
        ui.label(egui::RichText::new(why).color(theme.text_dim));
    }
    for r in list.iter().filter_map(|c| find(*c)) {
        let tag = q.tag(r.channel).unwrap_or_default();
        let score = sap.scores.iter().find(|s| s.channel == r.channel);
        let is_next = next == Some(r.channel);
        let card = listed.get(&r.channel);
        if station_row(ui, r, score, &tag, is_next, &freq(r), card, row_h, theme) {
            out = Some(NextOut::Act(ActionKind::Select, Some(r.channel)));
        }
    }
    // the empty places keep their room
    let used = ui.cursor().min.y - top - 4.0;
    if high - used > 0.5 {
        ui.allocate_space(egui::vec2(1.0, (high - used - 4.0).max(0.0)));
    }
    if here.is_some() {
        let name = next.and_then(find).map(|r| name_text(r, freq));
        let high = TUNE_H[usize::from(low)];
        let size = egui::vec2(ui.available_width(), high);
        let home = here.and_then(|h| h.home.as_deref());
        // the way back stands beside the button, so that the card keeps its height
        ui.allocate_ui_with_layout(
            size,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // the widest frequency there is: the buttons never change their size
                let wide = text_w(ui, &home_text(Some("28 025,0")), back_font()) + 12.0;
                if back_button(ui, home, wide, high, theme) {
                    out = Some(NextOut::Back);
                }
                if tune_button(ui, name.as_deref(), high, theme) {
                    out = Some(NextOut::Tune);
                }
            },
        );
    }
    if let Some((kind, ch)) = crate::radar_ui::show_queue(ui, sap, low, theme) {
        out = Some(NextOut::Act(kind, ch));
    }
    if !low {
        if let Some(c) = away_line(ui, rows, q, freq, theme) {
            out = Some(NextOut::Act(ActionKind::Restore, Some(c)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_lang::radar::{Freshness, PhaseKind, PhaseSource, RadarMode, RadarPhase};

    fn row() -> RadarRow {
        RadarRow {
            channel: 1,
            mode: RadarMode::Cw,
            freq_hz: 1450.2,
            call: None,
            first_call: false,
            last_read_s: Some(9.0),
            age_s: Some(1.0),
            freshness: Freshness::Live,
            closed_for_s: None,
            wpm: Some(28.0),
            last_wpm: None,
            baud: None,
            shift_hz: None,
            snr_db: Some(18.0),
            doubt: None,
            tail: String::new(),
            phase: Some(RadarPhase {
                kind: PhaseKind::Cq,
                source: PhaseSource::Words,
                ongoing: false,
                t_end: 10.0,
                quote: String::new(),
            }),
            cq_count: 1,
            events: Vec::new(),
        }
    }

    #[test]
    fn the_bar_says_free_as_a_fact_only_after_a_cq_has_ended() {
        let hz = |r: &RadarRow| format!("{:.0} Hz", r.freq_hz);
        let rows = [row()];
        let mut sap = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
        for (free, word, green) in [
            (Free::Waiting, txt().bar_free.to_string(), true),
            (Free::Ending, format!("{}?", txt().bar_free), false),
            (Free::CallingCq, txt().next_free_cq.to_string(), false),
            (Free::RepeatsCq, txt().next_free_repeats.to_string(), false),
            (Free::InContact, txt().bar_busy.to_string(), false),
        ] {
            sap.scores[0].free = free;
            sap.scores[0].window_left_s = None;
            let line = &bar_lines(&rows, &sap, &hz, false)[0];
            assert!(line.ends_with(&word), "{free:?}: {line}");
            assert_eq!(next_is_free(&sap), green, "{free:?}");
        }
    }

    #[test]
    fn a_station_says_which_callsign_the_card_has_for_it() {
        let l = ListedCall {
            shown: "DL1ABC".into(),
            read: "DL1ABD".into(),
        };
        assert_eq!(under_call("słyszę 18 dB", Some(&l)), "karta: DL1ABC");
        assert_eq!(under_call("słyszę 18 dB", None), "słyszę 18 dB");
    }

    #[test]
    fn a_held_key_on_the_button_is_one_click() {
        let ctx = egui::Context::default();
        let theme = Theme::dark();
        let clicks = std::cell::Cell::new(0);
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let hit = tune_button(ui, Some("DL1ABC"), 32.0, &theme);
                clicks.set(clicks.get() + i32::from(hit));
            });
            out.textures_delta.clear();
        };
        let key = |key: egui::Key, pressed: bool| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![key(egui::Key::Tab, true), key(egui::Key::Tab, false)]);
        for (i, k) in [egui::Key::Enter, egui::Key::Space].into_iter().enumerate() {
            // egui marks a press of a key that is down as a repeat
            for _ in 0..5 {
                frame(vec![key(k, true)]);
            }
            frame(vec![key(k, false)]);
            assert_eq!(clicks.get(), i as i32 + 1, "{k:?}");
        }
    }

    #[test]
    fn a_station_without_a_callsign_is_called_by_its_frequency() {
        let hz = |r: &RadarRow| format!("{:.0} Hz", r.freq_hz);
        assert_eq!(name_text(&row(), &hz), "1450 Hz");
        let a = AwayView {
            channel: 1,
            left_s: Some(74),
        };
        assert_eq!(away_text(&a, &[row()], &hz), "1450 Hz · 74 s");
    }

    #[test]
    fn a_card_with_nothing_but_its_line_has_no_station_and_a_place_or_the_way_back_opens_it() {
        let with = |queue: QueueView| {
            has_stations(&SapView {
                version: "sap-1",
                profile: Default::default(),
                scores: Vec::new(),
                queue,
            })
        };
        assert!(!with(QueueView::default()), "nothing heard yet");
        assert!(with(QueueView {
            slots: vec![1],
            ..Default::default()
        }));
        assert!(with(QueueView {
            pinned: Some(1),
            ..Default::default()
        }));
        assert!(with(QueueView {
            lost: Some(1),
            ..Default::default()
        }));
        assert!(with(QueueView {
            can_back: true,
            ..Default::default()
        }));
    }
}
