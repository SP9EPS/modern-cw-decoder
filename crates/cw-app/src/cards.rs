//! The cards of the side panel (T15.17-T15.19). The models are plain data, so they are tested
//! without a window; the `show_*` functions only draw them.

use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::dxwatch::{DxView, FREE_SHOWN_S};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::exchtracker::{display_field, field_parts, ExchangeView};
use cw_lang::qsonotes::{NoteField, NotesView};

/// Below this window width the side panel is not shown.
pub const SIDE_MIN_WINDOW: f32 = 900.0;
/// The window height (points) up to which the Radar card (with the queue) is the first card of the side panel (T57.4): a laptop window
/// shows the queue and the rows without scrolling. The page has the same limit (`max-height: 800px` in `style.css`).
pub const RADAR_FIRST_MAX_H: f32 = 800.0;

/// Whether the Radar card comes before the other cards of the side panel in a window `window_h` points high (T57.4).
pub fn radar_first(window_h: f32) -> bool {
    window_h <= RADAR_FIRST_MAX_H
}

/// The share of the window height the list of Radar rows may take in a low window (T57.4, pile-up); the page has the same one
/// (`max-height: 40vh` in `style.css`).
pub const RADAR_ROWS_MAX_FRACTION: f32 = 0.4;

/// The height limit (points) of the list of Radar rows in a window `window_h` points high: `Some` in a low window (the one that puts the
/// Radar card first), where the list scrolls on its own and the queue above it stays in view; `None` above it (the list grows as before).
pub fn radar_rows_max_h(window_h: f32) -> Option<f32> {
    radar_first(window_h).then_some(window_h * RADAR_ROWS_MAX_FRACTION)
}
/// How many finished exchanges the card lists.
pub const PREVIOUS_SHOWN: usize = 5;

/// One big field of the exchange card.
#[derive(Clone, Debug, PartialEq)]
pub struct CardField {
    /// Caption (`ZNAK`, `RST`, `STREFA`).
    pub caption: &'static str,
    /// The value to read big: as received, or the digits of a cut number; `-` when not heard yet.
    pub value: String,
    /// The cut form that was sent when `value` is its digits (`A5` for `15`): drawn small after the value (RU6-4).
    pub sent: Option<String>,
    /// Not used by the exchange card any more: the count is one line under all the fields ([`seen_text`]).
    pub times: Option<String>,
    /// Other readings of the value.
    pub alts: Vec<String>,
    /// The zone check found a mismatch.
    pub warn: bool,
    /// What the zone check found, for the tooltip and the line under the value (`15 ≠ DL1ABC (zones: 14)`).
    pub warn_note: Option<(String, String)>,
    /// Text copied by a click (empty when there is nothing to copy).
    pub copy: String,
    /// A small line under the value (`do S52AB`: the callsign the exchange was sent to, when its sender is unknown).
    pub note: Option<String>,
}

/// The name of a copy button of the exchange card for a screen reader: `column: value` (T61.4).
pub fn copy_button_name(caption: &str, value: &str) -> String {
    format!("{caption}: {value}")
}

/// The caption of the exchange field of a format.
pub fn field_caption(f: &ExchangeFormat) -> &'static str {
    // an exchange with two fields (T52.9): the caption of the first one; the second has its own ([`txt`]`().card_state`)
    match f.first_field() {
        ExchangeFormat::RstZone | ExchangeFormat::RstItuZone => txt().card_zone,
        ExchangeFormat::RstSerial => txt().card_serial,
        ExchangeFormat::RstPower => txt().card_power,
        _ => txt().card_field,
    }
}

/// The fields of the card for the current exchange: the callsign, the report and the field after it; a fourth, the second field
/// (`STATE/PROV` of CQ WW RTTY), only for an exchange that has two fields after the report (T52.9).
pub fn exchange_fields(view: Option<&ExchangeView>, format: &ExchangeFormat) -> Vec<CardField> {
    let dash = || "–".to_string();
    let v = view.cloned().unwrap_or_default();
    let parts = v.field.as_deref().map(|f| field_parts(f, format));
    let field_text = parts.as_ref().map(|p| p.0.clone());
    let field_sent = parts.and_then(|p| p.1);
    let alts: Vec<String> = v
        .field_alts
        .iter()
        .map(|a| display_field(a, format))
        .collect();
    // the big text of the first field is the sender; when the text does not name it, it is "?" and the callsign that
    // was heard stands small as the addressee (`do S52AB`), so a report sent to S52AB does not read as S52AB's exchange
    let unknown_sender = v.call.is_some() && !v.call_is_sender;
    let mut fields = vec![
        CardField {
            caption: txt().card_call,
            // a callsign still too unknown to show (`?5?A?`) is a dash, as an empty field (T23.6, T39.49)
            value: if unknown_sender {
                "?".to_string()
            } else {
                v.call
                    .clone()
                    .filter(|c| crate::callpanel::display_worthy(c))
                    .unwrap_or_else(dash)
            },
            sent: None,
            times: None,
            alts: Vec::new(),
            warn: false,
            warn_note: None,
            copy: if unknown_sender {
                String::new()
            } else {
                v.call
                    .clone()
                    .filter(|c| crate::callpanel::display_worthy(c))
                    .unwrap_or_default()
            },
            note: v
                .call
                .as_ref()
                .filter(|_| unknown_sender)
                .map(|c| fill(txt().card_to, &[c])),
        },
        CardField {
            caption: txt().card_rst,
            value: v.report.clone().unwrap_or_else(dash),
            sent: None,
            times: None,
            alts: Vec::new(),
            warn: false,
            warn_note: None,
            copy: v.report.clone().unwrap_or_default(),
            note: None,
        },
        CardField {
            caption: field_caption(format),
            value: field_text.clone().unwrap_or_else(dash),
            sent: field_sent,
            times: None,
            alts,
            warn: v.zone_ok == Some(false),
            warn_note: v
                .zone_note
                .as_ref()
                .filter(|_| v.zone_ok == Some(false))
                .map(zone_texts),
            copy: v.field.clone().unwrap_or_default(),
            note: None,
        },
    ];
    if format.second_field().is_some() {
        fields.push(CardField {
            caption: txt().card_state,
            value: v.field2.clone().unwrap_or_else(dash),
            sent: None,
            times: None,
            alts: v.field2_alts.clone(),
            warn: false,
            warn_note: None,
            copy: v.field2.clone().unwrap_or_default(),
            note: None,
        });
    }
    fields
}

/// The two texts of a zone mismatch: the tooltip (`zone 15 does not fit DL1ABC (zones of the country: 14)`)
/// and the short line under the value (`15 ≠ DL1ABC (zones: 14)`).
pub fn zone_texts(n: &cw_lang::exchtracker::ZoneNote) -> (String, String) {
    let zone = n.zone.to_string();
    let allowed: Vec<String> = n.allowed.iter().map(|z| z.to_string()).collect();
    let allowed = allowed.join(", ");
    (
        fill(txt().zone_mismatch, &[&zone, &n.call, &allowed]),
        fill(txt().zone_inline, &[&zone, &n.call, &allowed]),
    )
}

/// The quiet note under the exchange card when a zone does not fit but the evidence for the sender is too weak for a warning:
/// `DL1ABC: CQ zone 14?` (no mark, dim colour). `None` when there is nothing to say.
pub fn zone_hint_text(view: Option<&ExchangeView>) -> Option<String> {
    let n = view?.zone_hint()?;
    let allowed: Vec<String> = n.allowed.iter().map(|z| z.to_string()).collect();
    Some(fill(txt().zone_hint, &[&n.call, &allowed.join(", ")]))
}

/// One line of the list of previous exchanges: `12:34  DL1ABC: 5NN 14` (the sender, a colon, then what it sent;
/// decision 2026-11-30: a callsign in front of a report reads as "to", the colon says "from"). An exchange with no callsign
/// at all has no sender part.
pub fn previous_line(v: &ExchangeView, format: &ExchangeFormat, clock: &str) -> String {
    format!(
        "{clock}  {}",
        exchange_words(v, format).unwrap_or_else(|| "–".to_string())
    )
}

/// `DL1ABC: 5NN 14`: the sender with a colon in front of the report and the field; `5NN 14` without a sender, `None`
/// before anything of the exchange is known.
fn exchange_words(v: &ExchangeView, format: &ExchangeFormat) -> Option<String> {
    let mut what = v.report.clone().unwrap_or_default();
    if let Some(f) = &v.field {
        if !what.is_empty() {
            what.push(' ');
        }
        what.push_str(&display_field(f, format));
        // a zone that does not fit its sender is marked where the operator reads the exchange in one line too (L7-B1)
        if v.zone_ok == Some(false) {
            what.push_str(crate::revision::ZONE_MARK);
        }
    }
    // the second field of a two-field exchange follows the first (T52.9)
    if let Some(f2) = &v.field2 {
        if !what.is_empty() {
            what.push(' ');
        }
        what.push_str(f2);
    }
    match (v.sender_text(), what.is_empty()) {
        (Some(who), false) => Some(format!("{who}: {what}")),
        (Some(who), true) => Some(format!("{who}:")),
        (None, false) => Some(what),
        (None, true) => None,
    }
}

/// How often the field of the exchange was heard, as one wording for the whole exchange (`słyszane 2×`):
/// under the fields of the card and at the end of the one-line form. `None` for a single hearing.
pub fn seen_text(view: Option<&ExchangeView>) -> Option<String> {
    let v = view?;
    (v.field_seen > 1).then(|| fill(txt().card_seen, &[&v.field_seen.to_string()]))
}

/// What one area says in a one-line form: `DL1ABC: 5NN 14` (the callsign of the area, a colon, what it sent; `?` when the role
/// is not known, then `· do S52AB`: the callsign the report stood after), `DL1ABC` before it sent anything, `None` for an empty
/// area. With `seen` the count of the field follows (`· słyszane 2×`).
fn area_words(a: &cw_lang::qso::Area, format: &ExchangeFormat, seen: bool) -> Option<String> {
    let mut what = String::new();
    if let Some(v) = &a.exchange {
        what = v.report.clone().unwrap_or_default();
        if let Some(f) = &v.field {
            if !what.is_empty() {
                what.push(' ');
            }
            what.push_str(&display_field(f, format));
            // a zone that does not fit its sender is marked where the operator reads the exchange in one line too (L7-B1)
            if v.zone_ok == Some(false) {
                what.push_str(crate::revision::ZONE_MARK);
            }
        }
        // the second field of a two-field exchange follows the first (T52.9)
        if let Some(f2) = &v.field2 {
            if !what.is_empty() {
                what.push(' ');
            }
            what.push_str(f2);
        }
    }
    let mut s = match (&a.call, what.is_empty()) {
        (Some(who), false) => format!("{who}: {what}"),
        (Some(who), true) => who.clone(),
        (None, false) => what,
        (None, true) => return None,
    };
    if let Some(to) = &a.to {
        s.push_str(" · ");
        s.push_str(&fill(txt().card_to, &[to]));
    }
    if let Some(t) = seen.then(|| seen_text(a.exchange.as_ref())).flatten() {
        s.push_str(" · ");
        s.push_str(&t);
    }
    Some(s)
}

/// A one-line form of a channel's card with the frequency in front (`1100: K3LR: 5NN 05 | –`).
pub fn channel_line_prefix(hz: f64, line: &str) -> String {
    format!("{hz:.0}: {line}")
}

/// The sign of an area that says nothing in a one-line form.
pub const LINE_EMPTY: &str = "–";
/// Between the two areas in a one-line form.
pub const LINE_SEP: &str = " | ";

/// The second row of the bar, the one-line card of a narrow window and the folded card of the page: both areas of the card in one
/// line, the run station first (`DL1ABC: 5NN 15 | S52AB: 5NN 14 · słyszane 2×`), an area with nothing a dash (`– | S52AB: 5NN 14`),
/// `None` while both are empty (RU-10: the one-line forms showed one exchange only, the newest of the two stations).
pub fn bar_line(areas: &cw_lang::qso::Areas, format: &ExchangeFormat) -> Option<String> {
    let run = area_words(&areas.run, format, true);
    let caller = area_words(&areas.caller, format, true);
    if run.is_none() && caller.is_none() {
        return None;
    }
    Some(format!(
        "{}{LINE_SEP}{}",
        run.as_deref().unwrap_or(LINE_EMPTY),
        caller.as_deref().unwrap_or(LINE_EMPTY)
    ))
}

/// What the zone mark of a one-line exchange says (the tooltip of the line), `None` when no area has a warning.
pub fn bar_line_warning(areas: &cw_lang::qso::Areas) -> Option<String> {
    let v = [&areas.run, &areas.caller]
        .into_iter()
        .filter_map(|a| a.exchange.as_ref())
        .find(|v| v.zone_ok == Some(false))?;
    Some(
        v.zone_note
            .as_ref()
            .map_or_else(|| txt().card_zone_warn.to_string(), |n| zone_texts(n).0),
    )
}

/// The text of a one-line exchange as a layout: the zone mark (`⚠`) in the warning colour, the rest in `color` (L7-B1).
pub fn line_job(
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    warn: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut rest = text;
    let mark = |c: egui::Color32| egui::TextFormat {
        font_id: font.clone(),
        color: c,
        ..Default::default()
    };
    while let Some(at) = rest.find('\u{26A0}') {
        job.append(&rest[..at], 0.0, mark(color));
        let end = at + '\u{26A0}'.len_utf8();
        job.append(&rest[at..end], 0.0, mark(warn));
        rest = &rest[end..];
    }
    job.append(rest, 0.0, mark(color));
    job
}

/// What the Radar card is drawn from in one frame ([`App::radar_frame`]).
pub(crate) struct RadarFrame {
    /// The Radar runs (the Contest and the DX area).
    pub on: bool,
    /// The rows.
    pub rows: Vec<cw_lang::radar::RadarRow>,
    /// The scores and the queue.
    pub sap: cw_lang::sap::SapView,
    /// The forecasts of the end of a QSO.
    pub forecasts: Vec<cw_lang::radar::ForecastView>,
    /// The RTTY receiver is on (T50.10, P4).
    pub rtty: bool,
    /// A receiver runs (T57.1, D7): an empty card waits for a signal; when nothing is received it says it does not listen.
    pub listening: bool,
}

/// Draws the Radar card of a frame with the folds and preferences of the settings; `trimmed` is the card of the DX area (T50.11): the
/// queue only, no station rows, no scoring settings, no keys.
pub(crate) fn show_radar_frame(
    ui: &mut egui::Ui,
    f: &RadarFrame,
    extra: &crate::settings::Settings,
    trimmed: bool,
    theme: &Theme,
) -> crate::radar_ui::RadarOut {
    let rows_max_h = radar_rows_max_h(ui.ctx().content_rect().height());
    crate::radar_ui::show_radar(
        ui,
        &f.rows,
        &f.sap,
        &f.forecasts,
        extra.radar_forecast,
        extra.radar_collapsed,
        extra.radar_settings_open,
        f.rtty,
        trimmed,
        f.listening,
        rows_max_h,
        theme,
    )
}

/// The hint of the exchange card of RTTY without a chosen contest (T50.10, P7): `Some` in the Contest area with the RTTY receiver on while
/// the settings name no contest of the catalogue.
pub fn rtty_contest_hint(contest_area: bool, rtty: bool, contest_id: &str) -> Option<&'static str> {
    (contest_area && rtty && contest_id.trim().is_empty())
        .then_some(txt().card_exchange_contest_hint)
}

/// The hint beside the exchange card while the own callsign is empty (`None` as soon as one is set). The card is then the CQ
/// station's (the program cannot tell that the operator answers calls), and the hint says where the callsign is entered (
/// decision after loop 6; the page shows the same line).
pub fn exchange_hint(my_call: &str, listen_only: bool) -> Option<&'static str> {
    (my_call.trim().is_empty() && !listen_only).then_some(txt().card_exchange_call_hint)
}

/// What a drawn exchange card asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExchangeOut {
    /// The text a click on a field copied.
    pub copied: Option<String>,
    /// The hint was clicked (or Enter on it): the field for the own callsign takes the focus.
    pub focus_call: bool,
    /// The swap button was clicked: the run station and the caller of this exchange trade places (T38.19).
    pub swap: bool,
}

/// What the swap of the exchange card shows (T38.19, UX38-6, UX38-7, UX38-10): `on` when the button can be pressed now (a
/// current exchange, and a session that runs: a stopped session has no cards to swap, as the page); `swapped` when the operator
/// swapped the roles of this exchange (the button is pressed, the note says so, and X takes it back).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SwapView {
    /// The button and the key X do something now.
    pub on: bool,
    /// The roles of this exchange are swapped by the operator.
    pub swapped: bool,
}

/// The mark in front of the exchange line of the bar while the roles are swapped (D-6); the text of the bar does not have it
/// (CR38b-8: the comparison with the text of the bar drops it).
pub(crate) const BAR_SWAP_MARK: &str = "⇄ ";

/// The key X works now (D-6, UX38-7, UX38-10): not while the settings are open, on the Contest workspace, where the exchange line is
/// on the screen (`line_shown`), and with a swap that can be made (`on`).
pub(crate) fn swap_key_allowed(
    settings_open: bool,
    contest: bool,
    line_shown: bool,
    on: bool,
) -> bool {
    !settings_open && contest && line_shown && on
}

/// The idle line of a side panel's splitter is the `text_faint` colour, as the page's (U9, 2026-12-12): egui draws it with the
/// `noninteractive.bg_stroke` of the parent `ui`. Sets that stroke on `ui` and returns the previous one, which the contents of
/// the panel (and `ui` after the panel) put back.
fn splitter_line_stroke(ui: &mut egui::Ui, theme: &Theme) -> egui::Stroke {
    let previous = ui.style().visuals.widgets.noninteractive.bg_stroke;
    ui.style_mut().visuals.widgets.noninteractive.bg_stroke =
        egui::Stroke::new(previous.width, theme.text_faint);
    previous
}

/// Whether the note "swapped by hand (X undoes it)" shows: only while the swap can be taken back, that is with a session that runs
/// (CR38-4: a stopped session has no X; the pressed button still tells that the roles are swapped).
pub fn shows_swap_note(view: SwapView) -> bool {
    view.swapped && view.on
}

/// The swap view of a card from the model's swap state and whether a session runs (UX38-7, UX38-10).
pub fn swap_view(state: cw_lang::qso::SwapState, running: bool) -> SwapView {
    SwapView {
        on: running && state.swappable,
        swapped: state.swapped,
    }
}

/// Paints the sign of a zone that does not fit its sender: a filled triangle with an exclamation mark, in the colour of the
/// warning, the size of the sign of the page (L7-P3). It is drawn, not written as a character, so that no font decides how
/// thin it is.
pub fn paint_zone_sign(
    ui: &mut egui::Ui,
    color: egui::Color32,
    ground: egui::Color32,
) -> egui::Response {
    paint_zone_sign_sized(ui, color, ground, 1.0)
}

/// The sign of a zone that does not fit, `scale` times the size of the sign beside the value (the small one stands before the
/// description under the value, V4).
pub fn paint_zone_sign_sized(
    ui: &mut egui::Ui,
    color: egui::Color32,
    ground: egui::Color32,
    scale: f32,
) -> egui::Response {
    let size = egui::vec2(22.0, 20.0) * scale;
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    let tri = rect.shrink2(egui::vec2(1.0, 1.0) * scale);
    let top = egui::pos2(tri.center().x, tri.top());
    p.add(egui::Shape::convex_polygon(
        vec![top, tri.right_bottom(), tri.left_bottom()],
        color,
        egui::Stroke::new(1.5, color),
    ));
    let x = tri.center().x;
    p.line_segment(
        [
            egui::pos2(x, tri.top() + 8.0 * scale),
            egui::pos2(x, tri.bottom() - 6.5 * scale),
        ],
        egui::Stroke::new(2.2 * scale.max(0.6), ground),
    );
    p.circle_filled(
        egui::pos2(x, tri.bottom() - 3.4 * scale),
        1.3 * scale,
        ground,
    );
    response
}

/// The size of the big text of the card, points.
const BIG_PT: f32 = 26.0;
/// The size of the exchange field (zone, number, power, field) the operator types, points (T23.7: larger than the callsign).
const FIELD_PT: f32 = 36.0;
/// The size of the listening value of the DX station, points (T23.7: the first thing to read on the DX card).
const LISTEN_PT: f32 = 36.0;
/// The size of the "call now" pill, points.
const PILL_PT: f32 = 16.0;
/// From this age on the listening value of the DX station is dimmed: the station may have moved since (T23.7).
pub const LISTEN_STALE_S: f64 = 120.0;

/// The colour of the listening value: bright while it is fresh, dimmed from [`LISTEN_STALE_S`] on.
pub fn listen_color(age_s: f64, theme: &Theme) -> egui::Color32 {
    if age_s >= LISTEN_STALE_S {
        theme.text_dim
    } else {
        theme.text
    }
}
/// The window height (points) under which the side panel always shows its scroll bar: a short window cuts the last card (U17).
const SIDE_BAR_BELOW_H: f32 = 700.0;

/// The scroll style of a side panel in a window `window_h` high (U17, U16): in a short window the thin bar, drawn at rest (the
/// default floating bar of egui 0.37 is transparent until the pointer comes, so `AlwaysVisible` showed nothing), with room for it; in
/// a tall one the default. The fade of egui's own (top and bottom, 20 points) is off: `paint_scroll_fade` draws the only one.
fn side_scroll_style(window_h: f32, base: &egui::style::ScrollStyle) -> egui::style::ScrollStyle {
    let mut s = if window_h < SIDE_BAR_BELOW_H {
        crate::theme::bar_at_rest_style()
    } else {
        *base
    };
    s.fade.strength = 0.0;
    s
}

/// Sets the scroll style of the side panel's `ui` for the window it is in (see [`side_scroll_style`]).
fn apply_side_scroll_style(ui: &mut egui::Ui) {
    let h = ui.ctx().content_rect().height();
    let s = side_scroll_style(h, &ui.spacing().scroll);
    ui.spacing_mut().scroll = s;
}

/// How far the note under the callsign is drawn up into the line of the value, in points (see `paint_fields`).
const NOTE_TUCK: f32 = 6.5;
/// The width of the callsign column in characters of the big text.
const CALL_COLUMN_CHARS: usize = 7;

/// The three fields of one area of the card, side by side (wrapping, as the compact grid of the page); a click copies the value.
fn paint_fields(
    ui: &mut egui::Ui,
    fields: &[CardField],
    theme: &Theme,
    copied: &mut Option<String>,
) {
    // the column of the callsign has a width of its own (seven characters of the big text), so that the report and the zone stay
    // where they are whatever station is shown (RU-15)
    let call_w = ui
        .painter()
        .layout_no_wrap(
            "W".repeat(CALL_COLUMN_CHARS),
            egui::FontId::monospace(BIG_PT),
            theme.text,
        )
        .size()
        .x;
    ui.horizontal_wrapped(|ui| {
        // 10 points between the columns: the 36 pt field (T23.7) still fits the side panel at its default width
        ui.spacing_mut().item_spacing.x = 10.0;
        for (i, f) in fields.iter().enumerate() {
            ui.vertical(|ui| {
                if i == 0 {
                    ui.set_min_width(call_w);
                }
                // the caption stays on one line (it is drawn over the width it needs, not broken: "PO / LE", T39.34)
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(f.caption)
                            .size(f32::from(theme.caption_pt))
                            .color(theme.text_dim),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
                let color = if f.warn { theme.zone_warn } else { theme.text };
                // the third field is the one the operator types: the largest value of the card (T23.7)
                let big = if i == 2 { FIELD_PT } else { BIG_PT };
                // the smaller values stand on the baseline of the largest one, not at the top of the row (the page aligns the same)
                if i != 2 {
                    // the gap to the note below is given up (and a little more: the note is drawn closer under the baseline, there is room
                    // under the digits), so that the area does not grow by what the alignment took above
                    ui.spacing_mut().item_spacing.y = -NOTE_TUCK;
                    ui.add_space((FIELD_PT - BIG_PT) * crate::transcript::BASELINE_RATIO);
                }
                ui.horizontal(|ui| {
                    let r = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(&f.value)
                                    .monospace()
                                    .size(big)
                                    .color(color),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(txt().card_copy_tip);
                    // the screen reader names the button after its column as well as its value ("RST: 5NN"), not by the bare value (T61.4)
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            copy_button_name(f.caption, &f.value),
                        )
                    });
                    if r.clicked() && !f.copy.is_empty() {
                        *copied = Some(f.copy.clone());
                    }
                    // the cut number as it was sent (`A5`) stands small after its digits, so that the fixed layout holds (RU6-4)
                    if let Some(sent) = &f.sent {
                        ui.label(
                            egui::RichText::new(sent)
                                .monospace()
                                .size(f32::from(theme.caption_pt))
                                .color(theme.text_dim),
                        );
                    }
                    if f.warn {
                        // the wrong value is underlined as well: at night the whole palette is amber, and a colour alone is no mark
                        ui.painter().line_segment(
                            [r.rect.left_bottom(), r.rect.right_bottom()],
                            egui::Stroke::new(2.0, theme.zone_warn),
                        );
                        let tip = f
                            .warn_note
                            .as_ref()
                            .map_or(txt().card_zone_warn, |n| n.0.as_str());
                        paint_zone_sign(ui, theme.zone_warn, theme.bg_panel).on_hover_text(tip);
                    }
                });
                // the line under the callsign is always there, empty or not: the areas do not move when a note comes (RU-15)
                if i == 0 || f.note.is_some() {
                    ui.label(
                        egui::RichText::new(f.note.as_deref().unwrap_or(" "))
                            .size(f32::from(theme.caption_pt))
                            .monospace()
                            .color(theme.text_dim),
                    );
                }
                if f.times.is_some() || !f.alts.is_empty() {
                    ui.horizontal(|ui| {
                        if let Some(t) = &f.times {
                            ui.label(egui::RichText::new(t).color(theme.text_dim));
                        }
                        for a in &f.alts {
                            ui.label(
                                egui::RichText::new(alt_label(a))
                                    .size(f32::from(theme.caption_pt))
                                    .monospace()
                                    .color(theme.alt),
                            );
                        }
                    });
                }
            });
        }
    });
}

/// What the list of channel cards asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelPick {
    /// The card of this channel was picked: it stays until the operator picks another or asks to follow.
    Channel(u32),
    /// The card follows the channel that spoke last again.
    Follow,
}

/// One line of the list of channel cards: `600  DL1ABC 15 | OK1ABC 14 ⚠` (the frequency right-aligned, the run station and the
/// caller with what they sent, the sign of a zone that does not fit), and, for a channel that closed, how long ago (RU-5, RU-18).
#[cfg(test)]
pub fn channel_line(card: &cw_lang::qso::ChannelCard, format: &ExchangeFormat) -> String {
    let (mut s, age) = channel_line_parts(card, format);
    if let Some(age) = age {
        s.push_str(" · ");
        s.push_str(&age);
    }
    s
}

/// The line of a channel without its age and the age (`16 s ago`, with no break inside) apart: the list draws the age as a label of its own,
/// so that a language that breaks between its characters (Japanese) does not break the age (RU6-8).
pub fn channel_line_parts(
    card: &cw_lang::qso::ChannelCard,
    format: &ExchangeFormat,
) -> (String, Option<String>) {
    let row = card.row(format);
    // the sign stands after the field it belongs to (RU5-9)
    let mark = |w: bool| if w { crate::revision::ZONE_MARK } else { "" };
    let s = format!(
        "{:>4.0}  {}{} | {}{}",
        card.hz,
        row.run,
        mark(row.run_warn),
        row.caller,
        mark(row.caller_warn)
    );
    // no break inside the age: the whole age wraps, not the unit alone (RU5-12)
    let age = card.closed_for.map(|a| ago_text(a).replace(' ', "\u{a0}"));
    (s, age)
}

/// The list of channel cards over the exchange card (only with cards per channel): one selectable line per channel, in the order of
/// frequency, the selected one highlighted, a channel that closed dimmed with its age; one Tab stop (the selected line), arrows, Home and End move and select, Enter or Space
/// selects; the toggle beside the heading makes the card follow the last speaker again (RU-6). Returns what was asked for now.
pub fn show_channel_list(
    ui: &mut egui::Ui,
    cards: &[cw_lang::qso::ChannelCard],
    selected: Option<u32>,
    follow: bool,
    format: &ExchangeFormat,
    theme: &Theme,
) -> Option<ChannelPick> {
    if cards.is_empty() {
        return None;
    }
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(txt().card_channels)
                .size(f32::from(theme.caption_pt))
                .strong()
                .color(theme.text_dim),
        );
        let r = ui
            .selectable_label(
                follow,
                egui::RichText::new(txt().card_follow).size(f32::from(theme.caption_pt)),
            )
            .on_hover_text(txt().card_follow_tip);
        crate::theme::focus_ring(ui, &r);
        if r.clicked() {
            picked = Some(ChannelPick::Follow);
        }
    });
    let focus_id = ui.scope_id().with("channel-list-focus");
    let focus_to: Option<u32> = ui.ctx().data_mut(|d| d.remove_temp(focus_id));
    for c in cards {
        let color = if c.closed_for.is_some() {
            theme.text_faint
        } else {
            theme.text
        };
        let (line, age) = channel_line_parts(c, format);
        let job = line_job(&line, egui::FontId::monospace(13.0), color, theme.zone_warn);
        // one Tab stop: only the selected line is focusable, the others are clicked (RU5-5, as the page's list)
        let is_sel = selected == Some(c.channel);
        let sense = if is_sel {
            egui::Sense::click()
        } else {
            egui::Sense::CLICK
        };
        // the age of a closed channel is a label of its own that never breaks inside (RU6-8)
        let r = ui
            .horizontal_wrapped(|ui| {
                let r = ui.add(egui::Button::selectable(is_sel, job).sense(sense));
                if let Some(age) = &age {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("· {age}"))
                                .monospace()
                                .size(13.0)
                                .color(color),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend),
                    );
                }
                r
            })
            .inner;
        crate::theme::focus_ring(ui, &r);
        if r.clicked() {
            picked = Some(ChannelPick::Channel(c.channel));
            // a click gives the list the keyboard, as on the page: the arrows go on from the line that was clicked (RU6-6)
            ui.ctx().data_mut(|d| d.insert_temp(focus_id, c.channel));
        }
        if focus_to == Some(c.channel) && is_sel {
            r.request_focus();
        }
        if is_sel {
            crate::group::Groups::register(ui.ctx(), r.id);
        }
        if is_sel && r.has_focus() {
            // the arrows, Home and End belong to the list while a line has the focus, also at its ends: egui's own arrow navigation does
            // not take the focus away and Home/End do not scroll the text (RU6-6, RC6-11)
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    r.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
            let key = ui.input_mut(|i| {
                [
                    (egui::Key::ArrowDown, ListKey::Next),
                    (egui::Key::ArrowRight, ListKey::Next),
                    (egui::Key::ArrowUp, ListKey::Prev),
                    (egui::Key::ArrowLeft, ListKey::Prev),
                    (egui::Key::Home, ListKey::First),
                    (egui::Key::End, ListKey::Last),
                ]
                .into_iter()
                .find(|(k, _)| i.consume_key(egui::Modifiers::NONE, *k))
                .map(|(_, v)| v)
            });
            if let Some(k) = key {
                let at = cards
                    .iter()
                    .position(|x| x.channel == c.channel)
                    .unwrap_or(0);
                let to = cards[next_line(cards.len(), at, k)].channel;
                if to != c.channel {
                    picked = Some(ChannelPick::Channel(to));
                    ui.ctx().data_mut(|d| d.insert_temp(focus_id, to));
                }
            }
        }
    }
    ui.separator();
    picked
}

/// A key that moves in the list of channel cards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListKey {
    /// Down or right arrow.
    Next,
    /// Up or left arrow.
    Prev,
    /// Home.
    First,
    /// End.
    Last,
}

/// The line the key leads to from line `at` of `len` (no wrapping; `at` is clamped), as the page's list moves (RU5-5).
pub fn next_line(len: usize, at: usize, key: ListKey) -> usize {
    let last = len.saturating_sub(1);
    match key {
        ListKey::Next => (at + 1).min(last),
        ListKey::Prev => at.saturating_sub(1),
        ListKey::First => 0,
        ListKey::Last => last,
    }
}

/// The fields of one area: the callsign of the area (`?` when the role is not known, dash when nobody was heard), report and field.
pub fn area_fields(area: &cw_lang::qso::Area, format: &ExchangeFormat) -> Vec<CardField> {
    let mut f = exchange_fields(area.exchange.as_ref(), format);
    let dash = "–".to_string();
    f[0].value = area.call.clone().unwrap_or(dash);
    f[0].copy = area.call.clone().filter(|c| c != "?").unwrap_or_default();
    f[0].note = area.to.as_ref().map(|c| fill(txt().card_to, &[c]));
    f
}

/// Draws the exchange card; returns what it asks for. `hint` is the line under the heading ([`exchange_hint`]).
#[allow(clippy::too_many_arguments)]
pub fn show_exchange(
    ui: &mut egui::Ui,
    areas: &cw_lang::qso::Areas,
    hint: Option<&str>,
    history: &[ExchangeView],
    format: &ExchangeFormat,
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
    swap: SwapView,
) -> ExchangeOut {
    let mut copied = None;
    let mut focus_call = false;
    // the heading row holds the swap button (T38.19): the row is only as high as its content, so the card keeps its height and
    // the areas do not move (a plain horizontal row would be taller)
    let mut swap_clicked = false;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 0.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(txt().card_exchange)
                    .strong()
                    .size(crate::theme::CARD_HEADING_PT),
            );
            // pressed while the roles of this exchange are swapped (UX38-6); on only with a current exchange (UX38-10)
            swap_clicked = ui
                .add_enabled(
                    swap.on,
                    egui::Button::new(
                        egui::RichText::new(txt().card_swap).size(f32::from(theme.caption_pt)),
                    )
                    .small()
                    .selected(swap.swapped),
                )
                .on_hover_text(txt().card_swap_tip)
                .clicked();
            // the note beside the button, in the same row: the card keeps its height (UX38b-7); it is cut, not wrapped. The roles
            // were swapped by hand, and X takes it back (UX38-6, CR38-4)
            if shows_swap_note(swap) {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(txt().card_swapped)
                            .size(f32::from(theme.caption_pt))
                            .color(theme.text_dim),
                    )
                    .truncate(),
                );
            }
        },
    );
    if let Some(h) = hint {
        // dimmed: the warning colour is for the zone; a click, or Enter on the focused line, goes to the callsign field
        let r = ui
            .add(
                egui::Button::new(
                    egui::RichText::new(h)
                        .size(f32::from(theme.caption_pt))
                        .color(theme.text_dim),
                )
                .frame(false),
            )
            .on_hover_text(txt().my_call_tip);
        crate::theme::focus_ring(ui, &r);
        focus_call = r.clicked();
    }
    // the two fixed areas: the run station and the caller; a role that is not known is `?`
    for (caption, area) in [
        (txt().area_run, &areas.run),
        (txt().area_caller, &areas.caller),
    ] {
        ui.label(
            egui::RichText::new(caption)
                .size(f32::from(theme.caption_pt))
                .strong()
                .color(theme.text_dim),
        );
        let fields = area_fields(area, format);
        paint_fields(ui, &fields, theme, &mut copied);
        // what the zone check found, the quiet note and the count of the field stand in one line under the whole row, not in the
        // column of the zone: a long line there would push the column into a second row (L5-U7); the line is there, empty or
        // not, so that the next area does not move (RU-15); the page does the same
        // the reserved line is as high as its text and no higher (U15: the minimum height of a row of the wrapped layout, 18 points,
        // made it 23 points with the spacing; the lines hold the same height with or without text, so the areas still do not move)
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal_wrapped(|ui| {
                let mut any = false;
                if let Some((_, inline)) = fields.iter().find_map(|f| f.warn_note.as_ref()) {
                    // the sign and the description stand under the value (V4)
                    paint_zone_sign_sized(ui, theme.zone_warn, theme.bg_panel, 0.6);
                    ui.label(
                        egui::RichText::new(inline)
                            .size(f32::from(theme.caption_pt))
                            .monospace()
                            .color(theme.zone_warn),
                    );
                    any = true;
                }
                if let Some(hint) = zone_hint_text(area.exchange.as_ref()) {
                    any = true;
                    ui.label(
                        egui::RichText::new(hint)
                            .size(f32::from(theme.caption_pt))
                            .monospace()
                            .color(theme.text_dim),
                    );
                }
                if let Some(seen) = seen_text(area.exchange.as_ref()) {
                    any = true;
                    ui.label(
                        egui::RichText::new(seen)
                            .size(f32::from(theme.caption_pt))
                            .color(theme.text_dim),
                    );
                }
                if !any {
                    ui.label(egui::RichText::new(" ").size(f32::from(theme.caption_pt)));
                }
            });
        });
    }
    // the waiting line is under the two areas, where the page has it (T38.12): it says that nothing is taken yet
    if areas.caller.call.is_none() && areas.run.call.is_none() {
        // it wraps inside the panel: a long text in German or Japanese does not widen the card (UX38-8)
        ui.add(
            egui::Label::new(egui::RichText::new(txt().card_exchange_none).color(theme.text_faint))
                .wrap(),
        );
    }
    let prev: Vec<&ExchangeView> = history.iter().rev().take(PREVIOUS_SHOWN).collect();
    if !prev.is_empty() {
        ui.separator();
        ui.label(
            egui::RichText::new(txt().card_previous)
                .size(f32::from(theme.caption_pt))
                .strong(),
        );
        for v in prev {
            ui.label(line_job(
                &previous_line(v, format, &clock(v.t_start)),
                egui::FontId::monospace(f32::from(theme.caption_pt)),
                theme.text_dim,
                theme.zone_warn,
            ));
        }
    }
    ExchangeOut {
        copied,
        focus_call,
        swap: swap_clicked,
    }
}

pub use cw_engine::paragraph::clock_for;

/// The text under a field of the exchange for another value that was heard for it ("or: 14").
pub fn alt_label(value: &str) -> String {
    fill(txt().card_alt, &[value])
}

/// "12 s temu" / "2 min temu".
pub fn ago_text(age_s: f64) -> String {
    let a = age_s.max(0.0);
    if a < 60.0 {
        fill(txt().ago_s, &[&format!("{a:.0}")])
    } else {
        fill(txt().ago_min, &[&format!("{:.0}", a / 60.0)])
    }
}

/// The rate of the DX station as stations per hour (`78`), a dash while there is no data.
pub fn rate_text(view: &DxView) -> String {
    view.rate_per_hour()
        .map_or_else(|| "—".to_string(), |n| n.to_string())
}

/// The DX card as one line for a window too narrow for the side panel (`ZL7DX · QSX UP 2 (26 s temu) · 78/h`).
pub fn dx_line(view: &DxView, dx_call: &str, now_s: f64) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !dx_call.trim().is_empty() {
        parts.push(dx_call.trim().to_uppercase());
    }
    if let Some(l) = &view.listening {
        parts.push(format!("{} ({})", l.text, ago_text(now_s - l.t)));
    }
    parts.push(format!("{}/h", rate_text(view)));
    parts.join(" · ")
}

/// The report of the DX station (T39.54): the newest exchange of the area that shows its callsign (the run station first),
/// `None` while the DX callsign is empty or no report of it was heard. Same rule as the page (`cw-web`).
pub fn dx_report(areas: &cw_lang::qso::Areas, dx_call: &str) -> Option<String> {
    let dx = dx_call.trim().to_uppercase();
    if dx.is_empty() {
        return None;
    }
    [&areas.run, &areas.caller]
        .into_iter()
        .find(|a| a.call.as_deref() == Some(dx.as_str()))
        .and_then(|a| a.exchange.as_ref())
        .and_then(|e| e.report.clone())
}

/// The DX station has just called or ended a QSO: the "free" dot shows.
pub fn dx_free(view: &DxView, now_s: f64) -> bool {
    view.last_cq_or_qrz_t
        .is_some_and(|t| now_s >= t && now_s - t < FREE_SHOWN_S)
}

/// What the DX card draws and what the user did in it.
#[derive(Default)]
pub struct DxCardOut {
    /// A click on a callsign: text to copy.
    pub copied: Option<String>,
    /// The suggested callsign was accepted.
    pub accept_suggest: Option<String>,
}

/// Draws the DX card (the DX callsign field is drawn by the caller, it is a setting).
pub fn show_dx(
    ui: &mut egui::Ui,
    view: &DxView,
    now_s: f64,
    my_call: &str,
    country: &dyn Fn(&str) -> Option<String>,
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
) -> DxCardOut {
    let mut out = DxCardOut::default();
    if dx_free(view, now_s) {
        // the "call now" pill (T23.7): the ground is the ok colour, the text the colour of the panel
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(theme.ok)
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(txt().card_dx_free)
                            .size(PILL_PT)
                            .strong()
                            .color(theme.bg_panel),
                    );
                });
        });
    }
    match &view.listening {
        // `QRX 5` says the DX does NOT listen: no caption "Listening" in front of it (RU5-13)
        Some(l) if l.text.starts_with("QRX") => {
            ui.label(
                egui::RichText::new(&l.text)
                    .monospace()
                    .size(LISTEN_PT)
                    .color(theme.text_dim),
            );
            ui.label(
                egui::RichText::new(ago_text(now_s - l.t))
                    .size(f32::from(theme.caption_pt))
                    .color(theme.text_dim),
            );
        }
        Some(l) => {
            let age = now_s - l.t;
            ui.label(
                egui::RichText::new(txt().card_dx_listen_caption)
                    .size(f32::from(theme.caption_pt))
                    .color(theme.text_dim),
            );
            ui.horizontal(|ui| {
                // the whole sentence (`Listening: UP 2 (27 s ago)`) is the tooltip of the value
                ui.label(
                    egui::RichText::new(&l.text)
                        .monospace()
                        .size(LISTEN_PT)
                        .color(listen_color(age, theme)),
                )
                .on_hover_text(fill(txt().card_dx_listens, &[&l.text, &ago_text(age)]));
                ui.label(
                    egui::RichText::new(ago_text(age))
                        .size(f32::from(theme.caption_pt))
                        .color(theme.text_dim),
                );
            });
        }
        None => {
            ui.label(
                egui::RichText::new(txt().card_dx_listen_caption)
                    .size(f32::from(theme.caption_pt))
                    .color(theme.text_dim),
            );
            ui.label(
                egui::RichText::new(txt().card_dx_listens_none)
                    .size(14.0)
                    .color(theme.text_dim),
            );
        }
    }
    ui.label(fill(txt().card_dx_rate, &[&rate_text(view)]));
    if let Some(c) = &view.suggest {
        ui.horizontal_wrapped(|ui| {
            ui.label(fill(txt().card_dx_suggest, &[c]));
            if ui.button(txt().card_dx_suggest_btn).clicked() {
                out.accept_suggest = Some(c.clone());
            }
        });
    }
    ui.separator();
    ui.label(
        egui::RichText::new(txt().card_dx_worked)
            .size(f32::from(theme.caption_pt))
            .strong(),
    );
    let mine = my_call.trim().to_uppercase();
    if view.worked.is_empty() {
        ui.weak(txt().none);
    }
    // a worked station whose callsign is still too unknown to show is left out of the list (T23.6, T39.49)
    for w in view
        .worked
        .iter()
        .rev()
        .filter(|w| crate::callpanel::display_worthy(&w.call))
    {
        let is_mine = !mine.is_empty() && w.call == mine;
        let line = format!(
            "{}  {}  {}",
            clock(w.t_start),
            w.call,
            country(&w.call).unwrap_or_default()
        );
        let full = line.clone();
        let mut text = egui::RichText::new(line)
            .size(f32::from(theme.caption_pt))
            .monospace();
        text = if is_mine {
            text.color(theme.mycall_fg)
                .background_color(theme.mycall_bg)
        } else if w.partial {
            text.color(theme.text_dim)
        } else {
            text.color(theme.text)
        };
        // a long country name is cut with an ellipsis, not wrapped; the tooltip has all of it
        let r = ui.add(egui::Label::new(text).truncate().sense(egui::Sense::CLICK));
        let tip = format!("{full}\n{}", txt().card_copy_tip);
        if r.on_hover_text(tip).clicked() {
            out.copied = Some(w.call.clone());
        }
    }
    out
}

/// What the notes card drew and what the operator did in it.
#[derive(Default)]
pub struct NotesOut {
    /// Text to copy (a field or the whole line).
    pub copied: Option<String>,
    /// Corrected fields (an empty text removes the correction).
    pub edits: Vec<(NoteField, String)>,
    /// "New QSO" was pressed.
    pub new_qso: bool,
}

/// The index of a field in the captions of the card.
pub fn note_index(f: NoteField) -> usize {
    NoteField::ALL.iter().position(|x| *x == f).unwrap_or(0)
}

/// Draws the notes card.
pub fn show_notes(
    ui: &mut egui::Ui,
    view: &NotesView,
    history: &[NotesView],
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
    now_clock: &str,
) -> NotesOut {
    let mut out = NotesOut::default();
    ui.label(
        egui::RichText::new(txt().card_notes)
            .strong()
            .size(crate::theme::CARD_HEADING_PT),
    )
    .on_hover_text(txt().card_notes_tip);
    // the fields take what the panel has beside the widest label, at most 170 points: in a narrow panel (a 1000 point window) they
    // were cut by its edge (V4)
    let label_w = txt()
        .note_labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap(
                    (*l).to_string(),
                    egui::FontId::proportional(f32::from(theme.caption_pt)),
                    theme.text_dim,
                )
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);
    let field_w = (ui.available_width() - label_w - 6.0 - 14.0).clamp(80.0, 170.0);
    egui::Grid::new("notes-grid")
        .num_columns(2)
        .spacing([6.0, 4.0])
        .show(ui, |ui| {
            for f in NoteField::ALL {
                let field = view.get(f);
                let label = ui.add(
                    egui::Label::new(
                        egui::RichText::new(txt().note_labels[note_index(f)])
                            .size(f32::from(theme.caption_pt))
                            .color(theme.text_dim),
                    )
                    .sense(egui::Sense::CLICK),
                );
                let label = label.on_hover_text(txt().card_copy_tip);
                // the copy button of a note and its text field have different names for the screen reader (T61.4)
                label.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!(
                            "{} ({})",
                            txt().note_labels[note_index(f)],
                            txt().card_copy_tip
                        ),
                    )
                });
                if label.clicked() {
                    if let Some(x) = field {
                        out.copied = Some(x.value.clone());
                    }
                }
                let mut buf = field.map_or(String::new(), |x| x.value.clone());
                let before = buf.clone();
                let color = match field {
                    Some(x) if x.seen >= 2 || x.edited => theme.text,
                    _ => theme.text_dim,
                };
                let r = ui.add(
                    egui::TextEdit::singleline(&mut buf)
                        .desired_width(field_w)
                        .font(egui::TextStyle::Monospace)
                        .text_color(color),
                );
                if field.is_some_and(|x| x.edited) {
                    r.on_hover_text(txt().notes_edited_tip);
                }
                if buf != before {
                    out.edits.push((f, buf));
                }
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        if ui.button(txt().notes_copy).clicked() {
            out.copied = Some(view.line(now_clock));
        }
        if ui.button(txt().notes_new).clicked() {
            out.new_qso = true;
        }
    });
    if !history.is_empty() {
        let head = egui::CollapsingHeader::new(txt().notes_history).show(ui, |ui| {
            for v in history.iter().rev() {
                let line = v.line(&clock(v.t_start));
                let r = ui.add(
                    egui::Label::new(
                        egui::RichText::new(line)
                            .size(f32::from(theme.caption_pt))
                            .monospace()
                            .color(theme.text_dim),
                    )
                    .sense(egui::Sense::CLICK),
                );
                if r.on_hover_text(txt().card_copy_tip).clicked() {
                    out.copied = Some(v.line(&clock(v.t_start)));
                }
            }
        });
        crate::theme::focus_ring(ui, &head.header_response);
    }
    out
}

/// What the DX card is in a window too narrow for the side panel: the line and the suggestion, if any.
pub struct DxLine {
    /// `ZL7DX · QSX UP 2 (26 s temu) · 78/h`.
    pub text: String,
    /// A callsign the card offers as the DX station (a button "Ustaw" follows the line).
    pub suggest: Option<String>,
}

/// Whether the side panel is drawn: the window is wide enough and the active area has a card to show
/// (the notes card only when it is switched on).
pub fn side_card_shown(window_width: f32, side_card: &str, show_qso_notes: bool) -> bool {
    window_width >= SIDE_MIN_WINDOW
        && match side_card {
            "exchange" | "dx" => true,
            "qso" => show_qso_notes,
            _ => false,
        }
}

impl crate::app::CwApp {
    /// The format of the exchange of the active contest (`RstAny` outside the Contest profile).
    pub(crate) fn exchange_format(&self) -> ExchangeFormat {
        match &self.profile_note {
            Some((cw_engine::ContextProfile::Contest { exchange }, _)) => exchange.clone(),
            _ => ExchangeFormat::RstAny,
        }
    }

    /// Hands the tracker the format of the contest and the own callsign (the run or the S&P of the card depends on it) and
    /// returns the format.
    pub(crate) fn sync_exchange(&mut self) -> ExchangeFormat {
        let format = self.exchange_format();
        self.state.exch.set_format(format.clone());
        self.state.exch.set_own_call(&self.extra.my_call);
        format
    }

    /// The two fixed areas of the card (the run station and the caller), checked the same way; with the cards per channel the ones
    /// of the selected channel (the one-line forms say what the card says, RU-7).
    pub(crate) fn exchange_areas(&self) -> cw_lang::qso::Areas {
        self.exchange_areas_of(None)
    }

    /// The areas of the card of `channel` when it has one (the compact bar, RU6-12), else the selected card's.
    pub(crate) fn exchange_areas_of(&self, channel: Option<u32>) -> cw_lang::qso::Areas {
        let zones = self.zone_table();
        let cards = self.state.exch.channel_cards(zones);
        let own_card = channel
            .map(|c| self.state.exch.resolve(c))
            .filter(|c| cards.iter().any(|x| x.channel == *c));
        let selected = own_card.or_else(|| {
            self.state
                .exch
                .selected_channel(&cards, self.state.card_channel)
        });
        match selected.and_then(|c| cards.into_iter().find(|x| x.channel == c)) {
            Some(c) => c.areas,
            None => self.state.exch.areas(zones),
        }
    }

    /// Whether the key X swaps the roles now (T38.19, D-2, UX38-7, UX38-10): no settings window, the Contest area, the exchange on
    /// the screen (the side panel's exchange card, the one-line form of a narrow window, or the bar in the compact window), and the
    /// swap can change the card (a current exchange, a session that runs).
    pub(crate) fn swap_key_applies(&self) -> bool {
        // D-6 (UX38b-4): X works only where the exchange line is on the screen: the card (or its one-line form) of the full window,
        // the line of the bar when it fits there
        let line_shown = match self.window_mode {
            crate::compact::WindowMode::Full => self.extra.side_card == "exchange",
            crate::compact::WindowMode::Compact => self.bar_exchange_shown,
        };
        let on = swap_view(
            self.state.exch.swap_state(self.state.card_channel),
            self.worker.is_some(),
        )
        .on;
        swap_key_allowed(
            self.settings_open,
            self.extra.workspace_kind() == crate::workspace::Workspace::Contest,
            line_shown,
            on,
        )
    }

    /// Swaps the roles of the exchange on the card (T38.19: the key X and the button): the run station and the caller trade their
    /// callsigns, reports and fields. The card drawn is the picked channel's with the cards per channel, else the one that spoke last.
    pub(crate) fn swap_exchange_roles(&mut self) {
        let chosen = self.state.card_channel;
        self.state.exch.swap_roles(chosen);
    }

    /// The one-line form of the card (narrow window, the bar): with the cards per channel the frequency of the selected channel
    /// stands in front (`1100: K3LR: 5NN 05 | G3XYZ: 5NN 14`, RU5-7), as on the page.
    pub(crate) fn exchange_line(&self) -> Option<String> {
        self.exchange_line_of(None)
    }

    /// The same for the card of `channel` when the cards are per channel and that channel has one (the compact bar beside the text of
    /// that channel, RU6-12), else for the selected one.
    pub(crate) fn exchange_line_of(&self, channel: Option<u32>) -> Option<String> {
        // the one-line form shows the swap of its card too (D-2, UX38-6): the note after the line
        match self.exchange_line_plain(channel) {
            Some(l) if self.swap_shown_in_line(channel) => {
                Some(format!("{l} · {}", txt().card_swapped))
            }
            other => other,
        }
    }

    /// The one-line form in the bar (D-6, UX38b-4): the line as it is, with "⇄" in front while the roles are swapped; the note of
    /// the words does not fit a bar.
    pub(crate) fn exchange_line_bar(&self, channel: Option<u32>) -> Option<String> {
        let line = self.exchange_line_plain(channel)?;
        Some(if self.swap_shown_in_line(channel) {
            format!("{BAR_SWAP_MARK}{line}")
        } else {
            line
        })
    }

    /// Whether the line of `channel`'s card (the selected card for `None`) shows the swap: only while a session runs (CR38-4), and
    /// only for the card X acts on (`card_channel`, CR38-5).
    fn swap_shown_in_line(&self, channel: Option<u32>) -> bool {
        let acted = self.state.card_channel;
        self.worker.is_some()
            && channel.is_none_or(|c| Some(c) == acted)
            && self.state.exch.swap_state(channel.or(acted)).swapped
    }

    /// The one-line form of the card without the swap note (see [`Self::exchange_line_of`]).
    fn exchange_line_plain(&self, channel: Option<u32>) -> Option<String> {
        let format = self.state.exch.format().clone();
        let zones = self.zone_table();
        let cards = self.state.exch.channel_cards(zones);
        let own_card = channel
            .map(|c| self.state.exch.resolve(c))
            .filter(|c| cards.iter().any(|x| x.channel == *c));
        let selected = own_card.or_else(|| {
            self.state
                .exch
                .selected_channel(&cards, self.state.card_channel)
        });
        let own = self.extra.my_call.trim().to_uppercase();
        // the run area that is the operator himself, with nothing sent, says nothing: his callsign stands in the bar already (RU5-14)
        let quiet_own = |mut a: cw_lang::qso::Areas| {
            let me = !own.is_empty() && a.run.call.as_deref() == Some(own.as_str());
            if me && a.run.exchange.is_none() {
                a.run = cw_lang::qso::Area::default();
            }
            a
        };
        match selected.and_then(|c| cards.into_iter().find(|x| x.channel == c)) {
            Some(c) => {
                bar_line(&quiet_own(c.areas), &format).map(|l| channel_line_prefix(c.hz, &l))
            }
            None => bar_line(&quiet_own(self.state.exch.areas(zones)), &format),
        }
    }

    /// The newest finished exchanges of the list under the card, checked the same way.
    pub(crate) fn exchange_previous(&self) -> Vec<ExchangeView> {
        self.state.exch.previous(PREVIOUS_SHOWN, self.zone_table())
    }

    /// The country list while the engine's zone check runs too (a contest profile with a CQ zone, the context on with the
    /// language model and the neural decoder, no RTTY): the card then warns as the field is read, not seconds later.
    pub(crate) fn zone_table(&self) -> Option<&cw_lang::cty::CtyTable> {
        let works = self.extra.context
            && self.lm_available
            && !self.extra.rtty_enabled
            && matches!(
                self.effective_decoder(),
                cw_engine::DecoderKind::Neural { .. }
            );
        (self.extra.profile == crate::settings::ProfileChoice::Contest
            && works
            && self.exchange_format().has_cq_zone())
        .then_some(self.cty.as_ref())
        .flatten()
    }

    /// Clock text of a stream time: UTC when the anchor is known, else minutes:seconds.
    pub(crate) fn clock_text(&self, t_s: f64) -> String {
        clock_for(self.utc_anchor, t_s)
    }

    /// The notes card in the side panel.
    fn notes_side(&mut self, ui: &mut egui::Ui) {
        let my = self.extra.my_call.trim().to_uppercase();
        self.state.notes.set_my_call((!my.is_empty()).then_some(my));
        let view = self.state.notes.view();
        let anchor = self.utc_anchor;
        let now_clock = self.clock_text(self.state.stream_time_s);
        let mut out = NotesOut::default();
        let mut goto = None;
        let line_stroke = splitter_line_stroke(ui, &self.theme);
        let bg = self.theme.bg_panel;
        let side = egui::Panel::right("side")
            .frame(crate::theme::side_frame(ui.style()))
            .resizable(true)
            .default_size(self.extra.side_px)
            .size_range(crate::settings::SIDE_PX_MIN..=crate::settings::SIDE_PX_MAX)
            .show(ui, |ui| {
                ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
                apply_side_scroll_style(ui);
                let scroll = egui::ScrollArea::vertical().show(ui, |ui| {
                    out = show_notes(
                        ui,
                        &view,
                        self.state.notes.history(),
                        &self.theme,
                        &|t| clock_for(anchor, t),
                        &now_clock,
                    );
                    // the history of the alarms has its own place below the card, as on the page
                    goto =
                        crate::alert_ui::alert_history(ui, &self.state.alert, &self.theme, false);
                });
                crate::theme::paint_scroll_fade(ui, &scroll, bg);
            });
        ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
        self.remember_side_width(ui.ctx(), side.response.rect.width());
        if goto.is_some() {
            self.alert_goto = goto;
        }
        for (f, text) in &out.edits {
            self.state.notes.edit(*f, text);
        }
        if out.new_qso {
            self.state.notes.new_qso();
        }
        if let Some(text) = out.copied {
            ui.ctx().copy_text(text.clone());
            self.copied = Some((text, std::time::Instant::now()));
        }
    }

    /// The DX card in the side panel.
    fn dx_side(&mut self, ui: &mut egui::Ui) {
        let call = self.extra.dx_call.trim().to_uppercase();
        self.state
            .dx
            .set_dx_call((!call.is_empty()).then(|| call.clone()));
        let now = self.state.stream_time_s;
        let view = self.state.dx.view(now);
        let countries: std::collections::BTreeMap<String, String> = view
            .worked
            .iter()
            .filter(|w| !w.call.contains('?'))
            .filter_map(|w| {
                let m = self.cty.as_ref()?.lookup(&w.call)?;
                Some((w.call.clone(), m.entity.name.clone()))
            })
            .collect();
        let country = |c: &str| countries.get(c).cloned();
        let anchor = self.utc_anchor;
        let rst = dx_report(
            &self.state.exch.areas(self.zone_table()),
            &self.extra.dx_call,
        );
        let mut out = DxCardOut::default();
        let mut set_call = false;
        let mut goto = None;
        // the queue and the Radar card under the DX card (T50.10, P6): the same card as in the Contest area
        let radar = self.radar_frame();
        let mut radar_out = crate::radar_ui::RadarOut::default();
        let radar_on_top = radar_first(ui.ctx().content_rect().height());
        let line_stroke = splitter_line_stroke(ui, &self.theme);
        let bg = self.theme.bg_panel;
        let side = egui::Panel::right("side")
            .frame(crate::theme::side_frame(ui.style()))
            .resizable(true)
            .default_size(self.extra.side_px)
            .size_range(crate::settings::SIDE_PX_MIN..=crate::settings::SIDE_PX_MAX)
            .show(ui, |ui| {
                ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
                apply_side_scroll_style(ui);
                let scroll = egui::ScrollArea::vertical().show(ui, |ui| {
                    // a low window: the queue first, the DX card under it (T57.4)
                    if radar.on && radar_on_top {
                        radar_out = show_radar_frame(ui, &radar, &self.extra, true, &self.theme);
                        ui.add_space(6.0);
                    }
                    ui.label(
                        egui::RichText::new(txt().card_dx)
                            .strong()
                            .size(crate::theme::CARD_HEADING_PT),
                    )
                    .on_hover_text(txt().card_dx_tip);
                    // the caption row under the title: the DX station's report, once it was heard (T39.54)
                    if let Some(r) = &rst {
                        ui.label(
                            egui::RichText::new(format!("{} {r}", txt().card_rst))
                                .size(f32::from(self.theme.caption_pt))
                                .color(self.theme.text_dim),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label(txt().card_dx_call);
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.extra.dx_call)
                                .desired_width(110.0)
                                .font(egui::TextStyle::Monospace),
                        );
                        set_call = r.lost_focus();
                    });
                    out = show_dx(
                        ui,
                        &view,
                        now,
                        &self.extra.my_call,
                        &country,
                        &self.theme,
                        &|t| clock_for(anchor, t),
                    );
                    if radar.on && !radar_on_top {
                        ui.add_space(6.0);
                        radar_out = show_radar_frame(ui, &radar, &self.extra, true, &self.theme);
                    }
                    goto =
                        crate::alert_ui::alert_history(ui, &self.state.alert, &self.theme, false);
                });
                crate::theme::paint_scroll_fade(ui, &scroll, bg);
            });
        self.remember_side_width(ui.ctx(), side.response.rect.width());
        if goto.is_some() {
            self.alert_goto = goto;
        }
        self.apply_radar_out(radar_out, radar.sap.queue.epoch);
        if let Some(c) = out.accept_suggest {
            self.extra.dx_call = c;
            set_call = true;
        }
        if set_call {
            self.extra.dx_call = self.extra.dx_call.trim().to_uppercase();
            self.sync_context();
        }
        if let Some(text) = out.copied {
            ui.ctx().copy_text(text.clone());
            self.copied = Some((text, std::time::Instant::now()));
        }
    }

    /// What the Radar card is drawn from this frame, with the scores and the queue of Smart S&P (M50, T50.3, T50.4) and the forecast (T50.5).
    /// Nothing of it goes to the decoder, the log or the radio. Empty (`on` false) outside the Contest and DX areas.
    pub(crate) fn radar_frame(&mut self) -> RadarFrame {
        let on = self.state.radar_on;
        let rows = if on {
            self.state
                .radar
                .rows(self.state.stream_time_s, self.worker.is_some())
        } else {
            Vec::new()
        };
        self.state.sap.set_profile(self.extra.sap_profile());
        let sap = self
            .state
            .sap
            .update(self.state.stream_time_s, self.state.radar.epoch(), &rows);
        self.state.radar.set_forecast(self.extra.radar_forecast);
        let forecasts = self.state.radar.forecast_view(self.state.stream_time_s);
        RadarFrame {
            on,
            rows,
            sap,
            forecasts,
            rtty: self.effective_rtty().is_some(),
            listening: self.worker.is_some(),
        }
    }

    /// Takes over what the Radar card changed: the folds, the preferences, the forecast switch and an action of the queue, whose key is the
    /// epoch of the view this frame drew (T50.4).
    pub(crate) fn apply_radar_out(&mut self, out: crate::radar_ui::RadarOut, epoch: u32) {
        if let Some(c) = out.collapsed {
            self.extra.radar_collapsed = c;
        }
        if let Some(o) = out.settings_open {
            self.extra.radar_settings_open = o;
        }
        if let Some(on) = out.forecast {
            self.extra.radar_forecast = on;
        }
        if let Some(p) = out.profile {
            self.extra.sap_own_wpm = p.own_wpm;
            self.extra.sap_strategy = p.strategy.as_str().into();
        }
        if let Some((kind, channel)) = out.act {
            self.sap_act(kind, channel, epoch);
        }
    }

    /// The hint under the exchange card while the RTTY receiver is on in the Contest area and no contest is chosen (T50.10, P7): the card
    /// then has the general field and no state or province, and the hint says where the contest is chosen.
    pub(crate) fn rtty_contest_hint(&self) -> Option<&'static str> {
        rtty_contest_hint(
            self.extra.workspace_kind() == crate::workspace::Workspace::Contest,
            self.effective_rtty().is_some(),
            &self.extra.contest_id,
        )
    }

    /// The exchange as one line (`DL1ABC 5NN 14 · słyszane 2×`) in a window too narrow for the side panel,
    /// in the Contest area; `None` otherwise or before the first exchange.
    pub(crate) fn narrow_exchange_line(&mut self, window_width: f32) -> Option<String> {
        if window_width >= SIDE_MIN_WINDOW || self.extra.side_card != "exchange" {
            return None;
        }
        self.sync_exchange();
        self.exchange_line()
    }

    /// The DX card as one line in a window too narrow for the side panel, in the DX area; `None`
    /// otherwise.
    pub(crate) fn narrow_dx_line(&mut self, window_width: f32) -> Option<DxLine> {
        if window_width >= SIDE_MIN_WINDOW || self.extra.side_card != "dx" {
            return None;
        }
        let call = self.extra.dx_call.trim().to_uppercase();
        self.state
            .dx
            .set_dx_call((!call.is_empty()).then(|| call.clone()));
        let now = self.state.stream_time_s;
        let view = self.state.dx.view(now);
        Some(DxLine {
            text: dx_line(&view, &call, now),
            suggest: view.suggest.clone(),
        })
    }

    /// Keeps the width the side panel is dragged to (T39.4), per work area; it is saved when the drag ends, not on
    /// every frame of it.
    fn remember_side_width(&mut self, ctx: &egui::Context, w: f32) {
        let clamped = crate::settings::clamp_side_px(w);
        if (clamped - self.extra.side_px).abs() > 0.5 {
            self.extra.side_px = clamped;
            self.settings_editing |= ctx.input(|i| i.pointer.any_down());
        }
    }

    /// The width the right side panel takes now, 0 when it is not shown (a narrow window, or an area whose card is not drawn): the panel of
    /// the Magic selection stands to the left of it, so that it does not cover the queue (T50.10, P3).
    pub(crate) fn side_width_now(&self, window_width: f32) -> f32 {
        let shown = window_width >= SIDE_MIN_WINDOW
            && match self.extra.side_card.as_str() {
                "exchange" | "dx" => true,
                "qso" => self.extra.show_qso_notes,
                _ => false,
            };
        if shown && self.band.is_none() {
            crate::settings::clamp_side_px(self.extra.side_px)
        } else {
            0.0
        }
    }

    /// The right side panel with the card of the active work area (hidden in a narrow window).
    pub(crate) fn side_panel(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().content_rect().width() < SIDE_MIN_WINDOW {
            return;
        }
        match self.extra.side_card.as_str() {
            "exchange" => {}
            "dx" => return self.dx_side(ui),
            "qso" if self.extra.show_qso_notes => return self.notes_side(ui),
            _ => return,
        }
        let format = self.sync_exchange();
        let previous = self.exchange_previous();
        // the cards per channel (multi mode, the switch on): a list of the channels and the card of the selected one; the list under
        // the card and the one-line forms are the selected channel's too (RU-7)
        let cards = self.state.exch.channel_cards(self.zone_table());
        // a picked channel that has no card any more (closed for 60 s, a new session): back to following the last speaker, with the
        // toggle in the right position (RC5-5, RU5-8)
        if let Some(p) = self.state.card_channel {
            let r = self.state.exch.resolve(p);
            if !cards.iter().any(|x| x.channel == r) {
                self.state.card_channel = None;
            }
        }
        let selected = self
            .state
            .exch
            .selected_channel(&cards, self.state.card_channel);
        let follow = self.state.card_channel.is_none();
        let (areas, previous) = match selected.and_then(|c| cards.iter().find(|x| x.channel == c)) {
            Some(c) => (
                c.areas.clone(),
                self.state
                    .exch
                    .channel_previous(c.channel, PREVIOUS_SHOWN, self.zone_table()),
            ),
            None => (self.state.exch.areas(self.zone_table()), previous),
        };
        // the swap of the card that is drawn: the same card `swap_exchange_roles` swaps (UX38-6, UX38-7, UX38-10)
        let swap = swap_view(
            self.state.exch.swap_state(self.state.card_channel),
            self.worker.is_some(),
        );
        let mut picked = None;
        let mut out = ExchangeOut::default();
        let mut goto = None;
        // the Radar card of the Contest and DX areas (M50, T50.10 P6): the stations of the slice, drawn under the card of the area
        let radar = self.radar_frame();
        let mut radar_out = crate::radar_ui::RadarOut::default();
        let radar_on_top = radar_first(ui.ctx().content_rect().height());
        let contest_hint = self.rtty_contest_hint();
        let line_stroke = splitter_line_stroke(ui, &self.theme);
        let bg = self.theme.bg_panel;
        let side = egui::Panel::right("side")
            .frame(crate::theme::side_frame(ui.style()))
            .resizable(true)
            .default_size(self.extra.side_px)
            .size_range(crate::settings::SIDE_PX_MIN..=crate::settings::SIDE_PX_MAX)
            .show(ui, |ui| {
                ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
                apply_side_scroll_style(ui);
                let scroll = egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        // a low window: the Radar card and its queue first, the exchange card under them (T57.4)
                        if radar.on && radar_on_top {
                            radar_out =
                                show_radar_frame(ui, &radar, &self.extra, false, &self.theme);
                            ui.add_space(6.0);
                        }
                        picked =
                            show_channel_list(ui, &cards, selected, follow, &format, &self.theme);
                        out = show_exchange(
                            ui,
                            &areas,
                            exchange_hint(&self.extra.my_call, self.extra.listen_only),
                            &previous,
                            &format,
                            &self.theme,
                            &|t| self.clock_text(t),
                            swap,
                        );
                        // RTTY without a chosen contest: the card says where the contest is chosen (T50.10, P7)
                        if let Some(h) = contest_hint {
                            ui.label(
                                egui::RichText::new(h)
                                    .size(f32::from(self.theme.caption_pt))
                                    .color(self.theme.text_dim),
                            );
                        }
                        if radar.on && !radar_on_top {
                            ui.add_space(6.0);
                            radar_out =
                                show_radar_frame(ui, &radar, &self.extra, false, &self.theme);
                        }
                        goto = crate::alert_ui::alert_history(
                            ui,
                            &self.state.alert,
                            &self.theme,
                            false,
                        );
                    });
                crate::theme::paint_scroll_fade(ui, &scroll, bg);
            });
        self.remember_side_width(ui.ctx(), side.response.rect.width());
        if goto.is_some() {
            self.alert_goto = goto;
        }
        self.apply_radar_out(radar_out, radar.sap.queue.epoch);
        if let Some(p) = picked {
            self.state.card_channel = match p {
                ChannelPick::Channel(c) => Some(c),
                ChannelPick::Follow => None,
            };
        }
        if out.swap {
            self.swap_exchange_roles();
        }
        if out.focus_call {
            // the field of the own callsign in the bar takes the focus (the same state a click on the callsign sets)
            self.my_call_edit = Some(self.extra.my_call.trim().to_uppercase());
            self.my_call_fresh = true;
        }
        if let Some(text) = out.copied {
            ui.ctx().copy_text(text.clone());
            self.copied = Some((text, std::time::Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn t574_the_radar_card_is_first_in_a_window_up_to_800_points_high() {
        // the three laptop sizes of the task and the limit itself; the page has the same one (`max-height: 800px`)
        for h in [768.0, 720.0, 600.0, 800.0] {
            assert!(radar_first(h), "{h}");
        }
        for h in [800.5, 900.0, 1080.0] {
            assert!(!radar_first(h), "{h}");
        }
    }

    #[test]
    fn t574_the_rows_list_has_a_height_limit_only_in_a_low_window() {
        // 40% of the window height up to 800 points, none above (the page: `40vh` under the same media query)
        assert_eq!(radar_rows_max_h(768.0), Some(768.0 * 0.4));
        assert_eq!(radar_rows_max_h(600.0), Some(240.0));
        assert_eq!(radar_rows_max_h(800.0), Some(320.0));
        assert_eq!(radar_rows_max_h(801.0), None);
        assert_eq!(radar_rows_max_h(1080.0), None);
    }

    #[test]
    fn a_copy_button_is_named_by_its_column_and_value() {
        assert_eq!(copy_button_name("RST", "5NN"), "RST: 5NN");
    }

    use super::*;

    #[test]
    fn the_splitter_line_takes_the_faint_colour_and_the_old_stroke_comes_back() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::light();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let before = ui.style().visuals.widgets.noninteractive.bg_stroke;
            let kept = splitter_line_stroke(ui, &theme);
            assert_eq!(kept, before);
            let now = ui.style().visuals.widgets.noninteractive.bg_stroke;
            assert_eq!(now.color, theme.text_faint);
            assert!((now.width - before.width).abs() < 1e-6);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn the_notes_card_has_a_caption_for_every_field() {
        assert_eq!(txt().note_labels.len(), NoteField::ALL.len());
        assert_eq!(note_index(NoteField::TheirCall), 0);
        assert_eq!(note_index(NoteField::Age), 8);
        assert_eq!(txt().note_labels[note_index(NoteField::Qth)], "QTH");
    }

    #[test]
    fn dx_texts() {
        let rate = |per_min: f32| {
            rate_text(&DxView {
                rate_per_min: per_min,
                ..DxView::default()
            })
        };
        assert_eq!(rate(1.3), "78");
        assert_eq!(rate(0.0), "—", "a dash until there is data");
        assert_eq!(ago_text(12.0), "12 s temu");
        assert_eq!(ago_text(125.0), "2 min temu");
        let v = DxView {
            last_cq_or_qrz_t: Some(10.0),
            ..DxView::default()
        };
        // FREE_SHOWN_S is 4 s (T39.48): still shown 2.5 s after the CQ, gone after 4.5 s, not shown before it
        assert!(dx_free(&v, 11.0) && dx_free(&v, 12.5) && !dx_free(&v, 14.5) && !dx_free(&v, 5.0));
        assert!(!dx_free(&DxView::default(), 11.0));
    }

    #[test]
    fn the_dx_report_is_the_report_of_the_dx_callsign_only() {
        // T39.54: the run station first, the caller next; nothing for an empty callsign, another station or no report
        let with_report = |call: &str, report: &str| ExchangeView {
            call: Some(call.into()),
            report: Some(report.into()),
            ..ExchangeView::default()
        };
        let areas = cw_lang::qso::Areas {
            run: cw_lang::qso::Area {
                call: Some("CQ1ABC".into()),
                to: None,
                exchange: None,
            },
            caller: cw_lang::qso::Area {
                call: Some("DL1ABC".into()),
                to: None,
                exchange: Some(with_report("DL1ABC", "599")),
            },
        };
        assert_eq!(dx_report(&areas, " dl1abc "), Some("599".to_string()));
        assert_eq!(dx_report(&areas, ""), None, "no DX callsign");
        assert_eq!(dx_report(&areas, "SP9XYZ"), None, "another station");
        assert_eq!(
            dx_report(&areas, "CQ1ABC"),
            None,
            "the run station sent no report"
        );
    }

    #[test]
    fn t5010_p7_rtty_without_a_contest_gets_the_hint_and_nothing_else_does() {
        let h = Some(txt().card_exchange_contest_hint);
        assert_eq!(rtty_contest_hint(true, true, ""), h);
        assert_eq!(rtty_contest_hint(true, true, "  "), h);
        assert_eq!(
            rtty_contest_hint(true, true, "cqww-rtty"),
            None,
            "a contest is chosen"
        );
        assert_eq!(rtty_contest_hint(true, false, ""), None, "CW");
        assert_eq!(
            rtty_contest_hint(false, true, ""),
            None,
            "not the Contest area"
        );
        for lang in crate::strings::Lang::ALL {
            crate::strings::with_lang(lang, || {
                assert!(
                    !txt().card_exchange_contest_hint.trim().is_empty(),
                    "{lang:?}"
                );
            });
        }
    }

    /// UX38-8 (CR38-?, UX38b): the side panel keeps the width it was given whatever the waiting line says: the line wraps in the
    /// panel, it does not widen it (measured in German, the longest of the texts).
    /// UX38b-7: the note of the swap sits in the heading row, so the card is as high with it as without it.
    #[test]
    fn the_swap_note_does_not_move_the_areas_of_the_card() {
        use crate::strings::{with_lang, Lang};
        fn card_height(swap: SwapView) -> f32 {
            with_lang(Lang::En, || {
                let theme = Theme::dark();
                let format = ExchangeFormat::RstZone;
                let areas = cw_lang::qso::Areas::default();
                let ctx = egui::Context::default();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 600.0),
                    )),
                    ..Default::default()
                };
                let mut height = 0.0;
                for _ in 0..3 {
                    let mut out = ctx.run_ui(input.clone(), |ui| {
                        let r = ui.scope(|ui| {
                            show_exchange(
                                ui,
                                &areas,
                                None,
                                &[],
                                &format,
                                &theme,
                                &|_| String::new(),
                                swap,
                            );
                        });
                        height = r.response.rect.height();
                    });
                    out.textures_delta.clear();
                }
                height
            })
        }
        let plain = card_height(SwapView {
            on: true,
            swapped: false,
        });
        let swapped = card_height(SwapView {
            on: true,
            swapped: true,
        });
        assert!(
            (plain - swapped).abs() < 0.5,
            "the note moves the card: {plain} and {swapped} points"
        );
    }

    #[test]
    fn the_swap_key_works_only_where_the_exchange_line_is_on_the_screen() {
        // D-6 (UX38b-4): X needs the line on the screen (the card, its one-line form, or the bar when the line fits there), a
        // contest, the settings closed, and a swap that can be made
        assert!(swap_key_allowed(false, true, true, true));
        assert!(
            !swap_key_allowed(false, true, false, true),
            "the bar without the line: X does nothing"
        );
        assert!(
            !swap_key_allowed(true, true, true, true),
            "the settings are open"
        );
        assert!(
            !swap_key_allowed(false, false, true, true),
            "not the contest"
        );
        assert!(
            !swap_key_allowed(false, true, true, false),
            "no exchange or a stopped session"
        );
    }

    #[test]
    fn the_waiting_line_does_not_change_the_width_of_the_side_panel() {
        use crate::strings::{with_lang, Lang};
        fn panel_width(lang: Lang, areas: &cw_lang::qso::Areas) -> f32 {
            with_lang(lang, || {
                let theme = Theme::dark();
                let format = ExchangeFormat::RstZone;
                let ctx = egui::Context::default();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1024.0, 600.0),
                    )),
                    ..Default::default()
                };
                let mut width = 0.0;
                // a few frames: the panel takes the width it is given after its first frame (the default size)
                for _ in 0..4 {
                    let mut out = ctx.run_ui(input.clone(), |ui| {
                        let side = egui::Panel::right("side")
                            .frame(crate::theme::side_frame(ui.style()))
                            .resizable(true)
                            .default_size(300.0)
                            .size_range(200.0..=520.0)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        show_exchange(
                                            ui,
                                            areas,
                                            None,
                                            &[],
                                            &format,
                                            &theme,
                                            &|_| String::new(),
                                            SwapView::default(),
                                        );
                                    });
                            });
                        width = side.response.rect.width();
                    });
                    out.textures_delta.clear();
                }
                width
            })
        }
        let empty = cw_lang::qso::Areas::default();
        for lang in [Lang::En, Lang::De, Lang::Ja] {
            let w = panel_width(lang, &empty);
            assert!(
                (w - 300.0).abs() < 0.5,
                "{lang:?}: the panel is {w} px, given 300"
            );
        }
    }

    #[test]
    fn the_listening_value_is_dimmed_only_after_two_minutes() {
        // T23.7: `listen_style(age_s)`: the value is bright for two minutes, then in the dim colour
        let theme = Theme::dark();
        assert_eq!(listen_color(0.0, &theme), theme.text);
        assert_eq!(listen_color(LISTEN_STALE_S - 0.5, &theme), theme.text);
        assert_eq!(listen_color(LISTEN_STALE_S, &theme), theme.text_dim);
    }

    fn view() -> ExchangeView {
        ExchangeView {
            call: Some("DL1ABC".into()),
            report: Some("5NN".into()),
            field: Some("1T".into()),
            field_seen: 2,
            field_alts: vec!["15".into()],
            t_last: 80.0,
            t_start: 74.0,
            zone_ok: Some(false),
            zone_note: None,
            call_is_sender: false,
            pinned: false,
            role: cw_lang::roles::Role::Unknown,
            evidence: cw_lang::roles::Evidence::None,
            lead: None,
            ..Default::default()
        }
    }

    #[test]
    fn the_exchange_fields_stand_side_by_side_and_the_captions_are_readable() {
        assert!(Theme::dark().caption_pt >= 11 && Theme::light().caption_pt >= 11);
        assert!(Theme::contrast().caption_pt > Theme::dark().caption_pt);
        let ctx = egui::Context::default();
        let theme = Theme::dark();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(crate::settings::SIDE_PX_DEFAULT, 600.0),
            )),
            ..Default::default()
        };
        let mut height = 0.0;
        let mut out = ctx.run_ui(input, |ui| {
            let v = ExchangeView {
                zone_ok: None,
                ..view()
            };
            let top = ui.cursor().top();
            let areas = cw_lang::qso::Areas {
                caller: cw_lang::qso::Area {
                    call: v.call.clone(),
                    to: None,
                    exchange: Some(v.clone()),
                },
                run: cw_lang::qso::Area::default(),
            };
            show_exchange(
                ui,
                &areas,
                None,
                &[],
                &ExchangeFormat::RstZone,
                &theme,
                &|t| format!("{t}"),
                SwapView::default(),
            );
            height = ui.cursor().top() - top;
        });
        out.textures_delta.clear();
        // call and report share a row (about 70 points per row of value and caption), the zone wraps
        // under them: two rows of fields, not three stacked ones
        // (an area has a line under the callsign and one under the row that are there empty, RU-15: the areas do not move)
        assert!(height < 250.0, "{height}");
        // U15: the reserved line under each area is as high as its text (it was 23 points, 245 for this card, with the spacing): the
        // card is shorter by what was empty
        // T51.4: 12 points of caption and 8 points of spacing between the rows (the grid of the plan, it was 6) add 7 points
        assert!(height < 245.0, "{height}");
    }

    #[test]
    fn the_side_panel_of_a_short_window_has_a_bar_drawn_at_rest_and_no_second_fade() {
        // U17: egui's default floating bar is transparent at rest; the style the panel really gets is the thin one in a short window
        let base = egui::style::ScrollStyle::floating();
        let short = side_scroll_style(640.0, &base);
        assert!(
            short.dormant_handle_opacity > 0.9,
            "the handle is drawn at rest"
        );
        assert!(short.dormant_background_opacity > 0.9, "so is the track");
        assert!(
            short.allocated_width() >= crate::theme::BAR_ROOM_PT - 1e-3,
            "room for the bar"
        );
        assert!(side_scroll_style(699.0, &base).dormant_handle_opacity > 0.9);
        let tall = side_scroll_style(700.0, &base);
        assert!(
            tall.dormant_handle_opacity < 0.1,
            "a tall window keeps the default"
        );
        // U16: only paint_scroll_fade fades
        assert!(short.fade.strength <= 0.0 && tall.fade.strength <= 0.0);
        // and the panel really applies it: the spacing of its ui in a 640-point window
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut seen = None;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 640.0),
                )),
                ..Default::default()
            },
            |ui| {
                apply_side_scroll_style(ui);
                seen = Some(ui.spacing().scroll);
            },
        );
        out.textures_delta.clear();
        let seen = seen.unwrap();
        assert!(seen.dormant_handle_opacity > 0.9 && seen.fade.strength <= 0.0);
    }

    #[test]
    fn the_areas_do_not_move_when_a_note_or_a_count_comes() {
        // RU-15: the line under the callsign and the line under the row are there, empty or not
        let height_of = |areas: cw_lang::qso::Areas| {
            let ctx = egui::Context::default();
            let theme = Theme::dark();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(crate::settings::SIDE_PX_DEFAULT, 800.0),
                )),
                ..Default::default()
            };
            let mut height = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                let top = ui.cursor().top();
                show_exchange(
                    ui,
                    &areas,
                    None,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                );
                height = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            height
        };
        let plain = ExchangeView {
            zone_ok: None,
            field_seen: 1,
            call_is_sender: true,
            ..view()
        };
        let area = |v: &ExchangeView, to: Option<&str>| cw_lang::qso::Area {
            call: Some("DL1ABC".into()),
            to: to.map(str::to_string),
            exchange: Some(v.clone()),
        };
        let quiet = cw_lang::qso::Areas {
            run: area(&plain, None),
            caller: area(&plain, None),
        };
        let noted = ExchangeView {
            field_seen: 3,
            zone_note: Some(cw_lang::exchtracker::ZoneNote {
                zone: 15,
                call: "DL1ABC".into(),
                allowed: vec![14],
            }),
            ..plain.clone()
        };
        let busy = cw_lang::qso::Areas {
            run: area(&noted, Some("S52AB")),
            caller: area(&noted, Some("OK1ABC")),
        };
        let (a, b) = (height_of(quiet), height_of(busy));
        assert!((a - b).abs() < 0.5, "{a} against {b}");
    }

    #[test]
    fn a_cut_number_zone_keeps_the_layout_digits_big_and_the_sent_form_small() {
        // RU6-4: `A5 (15)` was one long label that the panel clipped with its sign; now `15` is the value and `A5` stands small
        let f = |field: &str| {
            let v = ExchangeView {
                field: Some(field.into()),
                field_seen: 1,
                field_alts: Vec::new(),
                zone_ok: Some(false),
                call_is_sender: true,
                ..view()
            };
            exchange_fields(Some(&v), &ExchangeFormat::RstZone)
        };
        let cut = f("A5");
        assert_eq!(
            (cut[2].value.as_str(), cut[2].sent.as_deref()),
            ("15", Some("A5"))
        );
        assert_eq!(cut[2].copy, "A5", "a click copies what was sent");
        assert_eq!(f("15")[2].sent, None);
        let measure = |field: &str| {
            let ctx = egui::Context::default();
            let theme = Theme::dark();
            let areas = {
                let v = ExchangeView {
                    field: Some(field.into()),
                    field_seen: 1,
                    field_alts: Vec::new(),
                    zone_ok: Some(false),
                    call_is_sender: true,
                    ..view()
                };
                let a = cw_lang::qso::Area {
                    call: Some("DL1ABC".into()),
                    to: None,
                    exchange: Some(v),
                };
                cw_lang::qso::Areas {
                    run: a.clone(),
                    caller: a,
                }
            };
            let mut out_rect = egui::Rect::NOTHING;
            let mut height = 0.0;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(crate::settings::SIDE_PX_DEFAULT, 800.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let top = ui.cursor().top();
                    show_exchange(
                        ui,
                        &areas,
                        None,
                        &[],
                        &ExchangeFormat::RstZone,
                        &theme,
                        &|t| format!("{t}"),
                        SwapView::default(),
                    );
                    height = ui.cursor().top() - top;
                    out_rect = ui.min_rect();
                },
            );
            out.textures_delta.clear();
            (height, out_rect.right())
        };
        let (plain_h, _) = measure("15");
        let (cut_h, right) = measure("A5");
        let (tee_h, _) = measure("T5");
        assert!(
            (plain_h - cut_h).abs() < 0.5 && (plain_h - tee_h).abs() < 0.5,
            "the cut number has the layout of the plain one: {plain_h} {cut_h} {tee_h}"
        );
        assert!(
            right <= crate::settings::SIDE_PX_DEFAULT + 0.5,
            "nothing is clipped: {right}"
        );
    }

    #[test]
    fn the_hint_beside_the_card_is_there_while_the_callsign_is_empty_and_in_every_language() {
        assert_eq!(
            crate::strings::EN.card_exchange_call_hint,
            "Enter your callsign"
        );
        assert_eq!(
            crate::strings::PL.card_exchange_call_hint,
            "Wpisz swój znak wywoławczy"
        );
        for lang in crate::strings::Lang::ALL {
            crate::strings::with_lang(lang, || {
                assert_eq!(
                    exchange_hint("", false),
                    Some(txt().card_exchange_call_hint),
                    "{lang:?}"
                );
                assert_eq!(
                    exchange_hint("  ", false),
                    exchange_hint("", false),
                    "{lang:?}"
                );
                assert!(!txt().card_exchange_call_hint.trim().is_empty());
                assert_eq!(exchange_hint("SP9XYZ", false), None, "{lang:?}");
                // a listener without a callsign is not asked for one (PL-7)
                assert_eq!(exchange_hint("", true), None, "{lang:?}");
            });
        }
    }

    #[test]
    fn the_zone_sign_is_a_filled_triangle_of_the_size_of_the_pages() {
        let ctx = egui::Context::default();
        let mut size = egui::Vec2::ZERO;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let r = paint_zone_sign(ui, egui::Color32::RED, egui::Color32::BLACK);
            size = r.rect.size();
        });
        assert!(size.x >= 18.0 && size.y >= 16.0, "{size:?}");
        let filled = out.shapes.iter().any(
            |s| matches!(&s.shape, egui::epaint::Shape::Path(p) if p.fill == egui::Color32::RED),
        );
        assert!(filled, "a filled triangle in the colour of the warning");
        out.textures_delta.clear();
    }

    #[test]
    fn the_small_zone_sign_before_the_description_is_a_scaled_copy() {
        let ctx = egui::Context::default();
        let (mut big, mut small) = (egui::Vec2::ZERO, egui::Vec2::ZERO);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            big = paint_zone_sign_sized(ui, egui::Color32::RED, egui::Color32::BLACK, 1.0)
                .rect
                .size();
            small = paint_zone_sign_sized(ui, egui::Color32::RED, egui::Color32::BLACK, 0.6)
                .rect
                .size();
        });
        out.textures_delta.clear();
        // (the layout rounds to the pixel grid)
        assert!(
            (small.x - 0.6 * big.x).abs() < 0.5 && (small.y - 0.6 * big.y).abs() < 0.5,
            "{big:?} {small:?}"
        );
        assert!(
            small.y <= 14.0,
            "it fits the line of the description: {small:?}"
        );
    }

    /// Draws the card with a hint in a context of its own, with `events` in the frame; whether the hint asked for the callsign.
    fn hint_frame(ctx: &egui::Context, events: Vec<egui::Event>) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(crate::settings::SIDE_PX_DEFAULT, 600.0),
            )),
            events,
            ..Default::default()
        };
        let theme = Theme::dark();
        let mut asked = false;
        let mut out = ctx.run_ui(input, |ui| {
            asked = show_exchange(
                ui,
                &cw_lang::qso::Areas::default(),
                exchange_hint("", false),
                &[],
                &ExchangeFormat::RstZone,
                &theme,
                &|t| format!("{t}"),
                SwapView::default(),
            )
            .focus_call;
        });
        out.textures_delta.clear();
        asked
    }

    #[test]
    fn a_click_on_the_hint_asks_for_the_callsign_field_and_its_colour_is_dimmed() {
        // decision 2 of review loop 7: the hint is not in the colour of the warning, and it is a control
        let theme = Theme::dark();
        assert_ne!(theme.text_dim, theme.zone_warn);
        let mut found = false;
        for y in (8..80).step_by(3) {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let at = egui::pos2(24.0, y as f32);
            hint_frame(&ctx, vec![egui::Event::PointerMoved(at)]);
            hint_frame(
                &ctx,
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            if hint_frame(
                &ctx,
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            ) {
                found = true;
                break;
            }
        }
        assert!(found, "a click on the hint line gives focus_call");
    }

    #[test]
    fn the_hint_is_reached_by_the_keyboard_and_enter_acts_on_it() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        hint_frame(&ctx, vec![]);
        // Tab goes to the first control of the card: the hint line; Enter on it is a click
        hint_frame(
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        hint_frame(&ctx, vec![]);
        let asked = hint_frame(
            &ctx,
            vec![
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            asked,
            "Enter on the focused hint asks for the callsign field"
        );
    }

    #[test]
    fn the_card_grows_by_a_line_for_the_hint_and_not_otherwise() {
        let height_of = |hint: Option<&str>| {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let theme = Theme::dark();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(crate::settings::SIDE_PX_DEFAULT, 600.0),
                )),
                ..Default::default()
            };
            let mut height = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                let top = ui.cursor().top();
                show_exchange(
                    ui,
                    &cw_lang::qso::Areas::default(),
                    hint,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                );
                height = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            height
        };
        let plain = height_of(None);
        let hinted = height_of(exchange_hint("", false));
        assert!(
            hinted > plain + 8.0 && hinted < plain + 40.0,
            "{plain} {hinted}"
        );
    }

    #[test]
    fn another_value_of_a_field_is_labelled() {
        let label = alt_label("14");
        assert!(label.contains("14") && label != "14", "{label}");
        assert_eq!(crate::strings::PL.card_alt, "albo: {}");
        assert_eq!(crate::strings::EN.card_alt, "or: {}");
    }

    #[test]
    fn the_card_shows_call_report_and_the_field_with_its_count_alts_and_warning() {
        let named = ExchangeView {
            call_is_sender: true,
            ..view()
        };
        let f = exchange_fields(Some(&named), &ExchangeFormat::RstZone);
        assert_eq!(f[0].value, "DL1ABC");
        assert_eq!(f[1].value, "5NN");
        assert_eq!(f[2].caption, "STREFA");
        // RU6-4: the digits are the value, the cut form that was sent stands small (it was one label `1T (10)`)
        assert_eq!(f[2].value, "10");
        assert_eq!(f[2].sent.as_deref(), Some("1T"));
        // the count is one wording under the whole exchange, not under the field
        assert_eq!(f[2].times, None);
        assert_eq!(seen_text(Some(&view())).as_deref(), Some("słyszane 2×"));
        assert_eq!(seen_text(None), None);
        assert_eq!(f[2].alts, vec!["15".to_string()]);
        assert!(f[2].warn);
        assert_eq!(f[2].copy, "1T");
    }

    fn two_field_format() -> ExchangeFormat {
        ExchangeFormat::AllOf(vec![
            ExchangeFormat::RstZone,
            ExchangeFormat::RstList(vec!["CA".into(), "ON".into()]),
        ])
    }

    #[test]
    fn a_two_field_exchange_has_a_fourth_field_for_the_state_or_province() {
        // T52.9: the zone keeps its caption and its digits; the state or province is the fourth field, with its own caption
        let v = ExchangeView {
            call_is_sender: true,
            field: Some("1T".into()),
            field_seen: 2,
            field2: Some("CA".into()),
            field2_seen: 2,
            field2_alts: vec!["ON".into()],
            ..view()
        };
        let f = exchange_fields(Some(&v), &two_field_format());
        assert_eq!(f.len(), 4);
        assert_eq!((f[2].caption, f[2].value.as_str()), ("STREFA", "10"));
        assert_eq!(f[2].sent.as_deref(), Some("1T"));
        assert_eq!((f[3].caption, f[3].value.as_str()), ("STAN/PROW.", "CA"));
        assert_eq!(
            (f[3].copy.as_str(), f[3].alts.clone()),
            ("CA", vec!["ON".to_string()])
        );
        assert!(!f[3].warn);
        // it is in the lines of the history and of the bar too, after the zone
        assert_eq!(
            previous_line(&v, &two_field_format(), "12:00"),
            "12:00  DL1ABC: 5NN 1T (10) ⚠ CA"
        );
        // before it was heard it is a dash, and an empty card has the four fields
        let none = exchange_fields(None, &two_field_format());
        assert_eq!(none.len(), 4);
        assert!(none.iter().all(|x| x.value == "–" && x.copy.is_empty()));
        // every other exchange keeps three fields and the captions it had
        for fmt in [
            ExchangeFormat::RstZone,
            ExchangeFormat::RstSerial,
            ExchangeFormat::RstAny,
            ExchangeFormat::OneOf(vec![ExchangeFormat::RstZone, ExchangeFormat::RstSerial]),
        ] {
            assert_eq!(exchange_fields(Some(&v), &fmt).len(), 3);
        }
        assert_eq!(
            exchange_fields(None, &ExchangeFormat::RstSerial)[2].caption,
            "NR"
        );
    }

    #[test]
    fn an_empty_card_has_dashes_and_nothing_to_copy() {
        let f = exchange_fields(None, &ExchangeFormat::RstSerial);
        assert!(f.iter().all(|x| x.value == "–" && x.copy.is_empty()));
        assert_eq!(f[2].caption, "NR");
    }

    #[test]
    fn the_lines_of_the_history_and_of_the_bar() {
        let v = ExchangeView {
            call_is_sender: true,
            ..view()
        };
        assert_eq!(
            previous_line(&v, &ExchangeFormat::RstZone, "12:34"),
            "12:34  DL1ABC: 5NN 1T (10) ⚠"
        );
        let caller = |v: &ExchangeView| cw_lang::qso::Areas {
            run: cw_lang::qso::Area::default(),
            caller: cw_lang::qso::Area {
                call: v.sender_text().or_else(|| Some("?".to_string())),
                to: v.call.clone().filter(|_| !v.call_is_sender),
                exchange: Some(v.clone()),
            },
        };
        assert_eq!(
            bar_line(&caller(&v), &ExchangeFormat::RstZone).as_deref(),
            Some("– | DL1ABC: 5NN 1T (10) ⚠ · słyszane 2×"),
            "a zone that does not fit is marked in the one-line form (L7-B1)"
        );
        let ok = ExchangeView {
            zone_ok: Some(true),
            ..v.clone()
        };
        assert_eq!(
            bar_line(&caller(&ok), &ExchangeFormat::RstZone).as_deref(),
            Some("– | DL1ABC: 5NN 1T (10) · słyszane 2×")
        );
        assert!(bar_line_warning(&caller(&v)).is_some());
        assert_eq!(bar_line_warning(&caller(&ok)), None);
        assert_eq!(bar_line_warning(&cw_lang::qso::Areas::default()), None);
        // the mark has the colour of the warning, the rest the colour of the text
        let job = line_job(
            "DL1ABC: 5NN 15 ⚠ · x",
            egui::FontId::monospace(11.0),
            egui::Color32::WHITE,
            egui::Color32::RED,
        );
        let colours: Vec<(String, egui::Color32)> = job
            .sections
            .iter()
            .map(|sec| {
                (
                    job.text[sec.byte_range.start.0..sec.byte_range.end.0].to_string(),
                    sec.format.color,
                )
            })
            .collect();
        assert_eq!(colours.len(), 3, "{colours:?}");
        assert_eq!(colours[1], ("⚠".to_string(), egui::Color32::RED));
        assert_eq!(colours[0].1, egui::Color32::WHITE);
        assert_eq!(
            bar_line(&cw_lang::qso::Areas::default(), &ExchangeFormat::RstZone),
            None
        );
        // a sender the text does not name: "?" first, the callsign heard as the addressee, as in the card (L5-B1)
        let u = view();
        assert!(!u.call_is_sender);
        assert_eq!(
            bar_line(&caller(&u), &ExchangeFormat::RstZone).as_deref(),
            Some("– | ?: 5NN 1T (10) ⚠ · do DL1ABC · słyszane 2×")
        );
        // both areas in one line, the run station first (RU-10); an empty area is a dash, a station that sent nothing yet has its call
        let both = cw_lang::qso::Areas {
            run: cw_lang::qso::Area {
                call: Some("DL1ABC".into()),
                to: None,
                exchange: Some(ExchangeView {
                    call_is_sender: true,
                    field_seen: 1,
                    ..view()
                }),
            },
            caller: cw_lang::qso::Area {
                call: Some("S52AB".into()),
                ..Default::default()
            },
        };
        assert_eq!(
            bar_line(&both, &ExchangeFormat::RstZone).as_deref(),
            Some("DL1ABC: 5NN 1T (10) ⚠ | S52AB")
        );
        // RC5-7: the run station's count stands in the line as the caller's does
        let mut counted = both.clone();
        if let Some(v) = counted.run.exchange.as_mut() {
            v.field_seen = 3;
        }
        let line = bar_line(&counted, &ExchangeFormat::RstZone).unwrap();
        assert_eq!(
            line, "DL1ABC: 5NN 1T (10) ⚠ · słyszane 3× | S52AB",
            "the count of the run station stands in its own part of the line"
        );
        let run_only = cw_lang::qso::Areas {
            caller: Default::default(),
            ..both
        };
        assert_eq!(
            bar_line(&run_only, &ExchangeFormat::RstZone).as_deref(),
            Some("DL1ABC: 5NN 1T (10) ⚠ | –")
        );
        assert_eq!(
            previous_line(&u, &ExchangeFormat::RstZone, "12:34"),
            "12:34  ?: 5NN 1T (10) ⚠"
        );
    }

    #[test]
    fn the_zone_warning_names_the_callsign_it_was_checked_against() {
        let v = ExchangeView {
            call: Some("SP9ABC".into()),
            call_is_sender: true,
            zone_note: Some(cw_lang::exchtracker::ZoneNote {
                zone: 15,
                call: "DL1ABC".into(),
                allowed: vec![14],
            }),
            ..view()
        };
        let fields = exchange_fields(Some(&v), &ExchangeFormat::RstZone);
        let (tip, inline) = fields[2].warn_note.clone().unwrap();
        assert_eq!(tip, "strefa 15 nie pasuje do DL1ABC (strefy kraju: 14)");
        assert_eq!(inline, "15 ≠ DL1ABC (strefy: 14)");
        // no finding, no note
        assert!(exchange_fields(Some(&view()), &ExchangeFormat::RstZone)[2]
            .warn_note
            .is_none());
    }

    #[test]
    fn the_swap_button_is_on_only_with_a_current_exchange_and_a_running_session() {
        // T38.19, UX38-7, UX38-10: nothing to trade without a current exchange; a stopped session has no cards to swap; the note
        // and the pressed button show the swap of this exchange, also when the button is off
        use cw_lang::qso::SwapState;
        let exchange = SwapState {
            swapped: false,
            swappable: true,
        };
        assert!(swap_view(exchange, true).on);
        assert!(!swap_view(exchange, false).on, "a stopped session: off");
        assert!(
            !swap_view(SwapState::default(), true).on,
            "no exchange: off"
        );
        let swapped = SwapState {
            swapped: true,
            swappable: true,
        };
        assert_eq!(
            swap_view(swapped, false),
            SwapView {
                on: false,
                swapped: true
            }
        );
        // CR38-4: the pressed button stays, the note shows only while the swap can be taken back (a running session)
        assert!(shows_swap_note(swap_view(swapped, true)));
        assert!(
            !shows_swap_note(swap_view(swapped, false)),
            "a stopped session: no note"
        );
        assert!(
            !shows_swap_note(swap_view(exchange, true)),
            "not swapped: no note"
        );
    }

    #[test]
    fn the_run_row_of_an_unread_cq_station_answering_the_operator_says_to_whom_without_an_arrow() {
        // T38.11, decision (no arrow): the run area as the model gives it (`?`, the operator as the addressee): the note under
        // the `?` is `do SP9XYZ`, the same words as the note of a caller
        let area = cw_lang::qso::Area {
            call: Some("?".into()),
            to: Some("SP9XYZ".into()),
            exchange: Some(ExchangeView {
                report: Some("5NN".into()),
                field: Some("14".into()),
                ..view()
            }),
        };
        let f = area_fields(&area, &ExchangeFormat::RstZone);
        assert_eq!(f[0].value, "?");
        assert_eq!(f[0].note.as_deref(), Some("do SP9XYZ"));
        assert_eq!(f[1].value, "5NN");
        assert_eq!(f[2].value, "14");
    }

    #[test]
    fn an_unknown_sender_is_a_question_mark_and_the_addressee_is_small() {
        // the callsign was heard but the text does not name the sender: the report was sent TO S52AB
        let v = ExchangeView {
            call: Some("S52AB".into()),
            call_is_sender: false,
            ..view()
        };
        let f = exchange_fields(Some(&v), &ExchangeFormat::RstZone);
        assert_eq!(f[0].value, "?");
        assert_eq!(f[0].note.as_deref(), Some("do S52AB"));
        assert!(f[0].copy.is_empty());
        // a named sender is the big text, and there is no note
        let v = ExchangeView {
            call_is_sender: true,
            ..v
        };
        let f = exchange_fields(Some(&v), &ExchangeFormat::RstZone);
        assert_eq!(f[0].value, "S52AB");
        assert!(f[0].note.is_none());
        // nothing heard: a dash
        assert_eq!(
            exchange_fields(None, &ExchangeFormat::RstZone)[0].value,
            "–"
        );
    }

    #[test]
    fn the_dx_card_is_one_line_in_a_narrow_window() {
        let view = DxView {
            listening: Some(cw_lang::dxwatch::DxListen {
                text: "UP 2".into(),
                t: 74.0,
            }),
            rate_per_min: 1.3,
            suggest: None,
            ..DxView::default()
        };
        assert_eq!(
            dx_line(&view, " zl7dx ", 100.0),
            "ZL7DX · UP 2 (26 s temu) · 78/h"
        );
        // no data: the dash, and no callsign before the first one
        assert_eq!(dx_line(&DxView::default(), "", 0.0), "—/h");
    }

    #[test]
    fn only_the_dx_area_has_the_line_and_only_below_900_points() {
        let dir = std::env::temp_dir().join(format!("cw-app-dxline-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = crate::app::CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.extra.side_card = "dx".into();
        app.extra.dx_call = "zl7dx".into();
        assert!(
            app.narrow_dx_line(1000.0).is_none(),
            "the side panel has it"
        );
        let line = app.narrow_dx_line(800.0).expect("the line");
        assert!(line.text.starts_with("ZL7DX"), "{}", line.text);
        app.extra.side_card = "exchange".into();
        assert!(app.narrow_dx_line(800.0).is_none());
    }

    #[test]
    fn a_zone_that_does_not_fit_on_weak_evidence_is_a_quiet_note_and_no_warning() {
        let mut v = view();
        v.call_is_sender = true;
        v.zone_ok = None;
        v.zone_note = Some(cw_lang::exchtracker::ZoneNote {
            zone: 15,
            call: "DL1ABC".into(),
            allowed: vec![14],
        });
        let hint = zone_hint_text(Some(&v)).expect("a quiet note");
        assert!(hint.contains("DL1ABC") && hint.contains("14"), "{hint}");
        let quiet = cw_lang::qso::Areas {
            run: cw_lang::qso::Area {
                call: Some("DL1ABC".into()),
                to: None,
                exchange: Some(v.clone()),
            },
            caller: Default::default(),
        };
        assert_eq!(bar_line_warning(&quiet), None, "no warning mark");
        assert!(exchange_fields(Some(&v), &ExchangeFormat::RstZone)
            .iter()
            .all(|f| !f.warn && f.warn_note.is_none()));
        // a warning has no quiet note, and no note means nothing to say
        v.zone_ok = Some(false);
        assert_eq!(zone_hint_text(Some(&v)), None);
        assert_eq!(zone_hint_text(None), None);
    }

    #[test]
    fn the_channel_list_names_the_run_station_and_the_caller_and_selects_the_last_speaker() {
        use cw_lang::exchange::ExchangeFormat as F;
        let mut m = cw_lang::qso::QsoBank::new(F::RstZone, "");
        m.set_per_channel(true);
        m.set_channel_freq(0, 600.0);
        m.set_channel_freq(1, 900.0);
        let say = |m: &mut cw_lang::qso::QsoBank, ch: u32, t0: f64, text: &str| {
            let mut toks = cw_core::token::encode(text).unwrap();
            toks.push(cw_core::token::SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                m.push(
                    ch,
                    &cw_core::decoder::DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9),
                );
            }
        };
        say(&mut m, 0, 1.0, "CQ TEST DL1ABC TEST");
        say(&mut m, 0, 6.0, "OK1ABC 5NN 14");
        say(&mut m, 1, 20.0, "CQ TEST K3LR TEST");
        say(&mut m, 1, 25.0, "SP9ABC 5NN 05");
        m.tick(60.0);
        let ch = m.channel_cards(None);
        assert_eq!(ch.len(), 2);
        assert_eq!(
            channel_line(&ch[0], &F::RstZone),
            // the run station answered OK1ABC: the caller to come (R5, RU-2); the frequency is right-aligned (RU-18)
            " 600  DL1ABC 14 | OK1ABC"
        );
        assert_eq!(
            m.selected_channel(&ch, None),
            Some(1),
            "the channel that spoke last"
        );
        assert_eq!(m.selected_channel(&ch, Some(0)), Some(0), "the chosen one");
        assert_eq!(
            m.selected_channel(&ch, Some(7)),
            Some(1),
            "a chosen channel that is gone"
        );
        assert_eq!(m.selected_channel(&[], None), None);
        // the run station's exchange is in the line, a closed channel has its age (RU-18, RU-5)
        say(&mut m, 1, 40.0, "TU 5NN 15");
        m.end_channel(0);
        m.tick(70.0);
        let ch = m.channel_cards(None);
        assert_eq!(
            channel_line(&ch[1], &F::RstZone),
            " 900  K3LR 05 | SP9ABC 15"
        );
        assert!(channel_line(&ch[0], &F::RstZone).starts_with(" 600  DL1ABC"));
        assert!(channel_line(&ch[0], &F::RstZone).ends_with("temu"));
        assert!(
            channel_line(&ch[0], &F::RstZone).contains("s\u{a0}temu"),
            "no break inside the age"
        );
        // RU6-8: the line and its age are two parts, the age is drawn as a label of its own
        let (line, age) = channel_line_parts(&ch[0], &F::RstZone);
        assert!(
            line.starts_with(" 600  DL1ABC") && !line.contains("temu"),
            "{line}"
        );
        assert!(age.is_some_and(|a| a.ends_with("temu") && !a.contains(' ')));
        assert_eq!(channel_line_parts(&ch[1], &F::RstZone).1, None);
    }

    #[test]
    fn the_keys_belong_to_the_channel_list_while_a_line_has_the_focus_also_at_its_ends() {
        // RU6-6, RC6-11: a click gives the list the keyboard; ArrowDown on the last line, ArrowUp on the first and End do not let the
        // focus go (egui's own arrow navigation) and are not shortcuts (End scrolls the text)
        use cw_lang::exchange::ExchangeFormat as F;
        let mut m = cw_lang::qso::QsoBank::new(F::RstZone, "");
        m.set_per_channel(true);
        for (ch, hz, call) in [
            (0u32, 600.0, "DL1ABC"),
            (1, 900.0, "K3LR"),
            (2, 1200.0, "G3XYZ"),
        ] {
            m.set_channel_freq(ch, hz);
            let mut toks = cw_core::token::encode(&format!("CQ TEST {call} TEST")).unwrap();
            toks.push(cw_core::token::SPACE);
            for (i, t) in toks.into_iter().enumerate() {
                m.push(
                    ch,
                    &cw_core::decoder::DecodedChar::new(
                        t,
                        1.0 + ch as f64 * 6.0 + 0.1 * i as f64,
                        0.9,
                    ),
                );
            }
        }
        m.tick(30.0);
        let cards = m.channel_cards(None);
        assert_eq!(cards.len(), 3);
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let key = |k: egui::Key| egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        struct Seen {
            picked: Option<ChannelPick>,
            above: egui::Id,
            below: egui::Id,
            lines: Vec<egui::Id>,
            end_seen_by_shortcuts: bool,
        }
        let mut selected = Some(2u32);
        let frame = |events: Vec<egui::Event>, selected: Option<u32>, click: Option<egui::Pos2>| {
            let mut seen = Seen {
                picked: None,
                above: egui::Id::NULL,
                below: egui::Id::NULL,
                lines: Vec::new(),
                end_seen_by_shortcuts: false,
            };
            let mut events = events;
            if let Some(p) = click {
                for pressed in [true, false] {
                    events.push(egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(crate::settings::SIDE_PX_DEFAULT, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    // what the shortcuts of the app see first: the group ids of the frame before
                    let drawn = crate::group::Groups::begin_frame(ui.ctx());
                    seen.end_seen_by_shortcuts =
                        !crate::group::Groups::arrow_has_focus(ui.ctx(), &drawn)
                            && ui.input(|i| i.key_pressed(egui::Key::End));
                    seen.above = ui.button("above").id;
                    seen.picked =
                        show_channel_list(ui, &cards, selected, false, &F::RstZone, &theme);
                    seen.below = ui.button("below").id;
                    seen.lines = drawn;
                },
            );
            out.textures_delta.clear();
            seen
        };
        let first = frame(vec![], selected, None);
        // the selected (last) line is the one Tab stop and the one registered as a list line; give it the focus as a click would
        let second = frame(vec![], selected, None);
        assert_eq!(
            second.lines.len(),
            1,
            "one list line is registered, the selected one"
        );
        let on_line = second.lines[0];
        ctx.memory_mut(|m| m.request_focus(on_line));
        frame(vec![], selected, None);
        frame(vec![], selected, None);
        assert_eq!(ctx.memory(|m| m.focused()), Some(on_line));
        // ArrowDown on the last line: nothing to pick, the focus stays, the button below does not get it
        let s = frame(vec![key(egui::Key::ArrowDown)], selected, None);
        assert_eq!(s.picked, None);
        frame(vec![], selected, None);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(on_line),
            "ArrowDown at the end keeps the focus"
        );
        // End on the last line: the same, and the shortcuts are told a list line has the focus
        let s = frame(vec![key(egui::Key::End)], selected, None);
        assert_eq!(s.picked, None);
        assert!(
            !s.end_seen_by_shortcuts,
            "End belongs to the list: no shortcut"
        );
        assert_eq!(ctx.memory(|m| m.focused()), Some(on_line));
        // ArrowUp picks the line before, and the focus goes with the choice
        let s = frame(vec![key(egui::Key::ArrowUp)], selected, None);
        assert_eq!(s.picked, Some(ChannelPick::Channel(1)));
        selected = Some(1);
        frame(vec![], selected, None);
        frame(vec![], selected, None);
        let now = ctx.memory(|m| m.focused()).expect("a line has the focus");
        assert_ne!(now, first.above);
        assert_ne!(now, first.below);
        // Home on the middle line picks the first; at the first line ArrowUp keeps the focus on the list
        let s = frame(vec![key(egui::Key::Home)], selected, None);
        assert_eq!(s.picked, Some(ChannelPick::Channel(0)));
        selected = Some(0);
        frame(vec![], selected, None);
        frame(vec![], selected, None);
        let top = ctx
            .memory(|m| m.focused())
            .expect("the first line has the focus");
        let s = frame(vec![key(egui::Key::ArrowUp)], selected, None);
        assert_eq!(s.picked, None);
        frame(vec![], selected, None);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(top),
            "ArrowUp at the top keeps the focus"
        );
        assert_ne!(ctx.memory(|m| m.focused()), Some(first.above));
    }

    #[test]
    fn the_one_line_form_of_a_channel_has_its_frequency_in_front() {
        assert_eq!(
            channel_line_prefix(1100.4, "K3LR: 5NN 05 | –"),
            "1100: K3LR: 5NN 05 | –"
        );
    }

    #[test]
    fn the_arrows_home_and_end_move_in_the_list_without_wrapping() {
        assert_eq!(next_line(3, 0, ListKey::Next), 1);
        assert_eq!(next_line(3, 2, ListKey::Next), 2);
        assert_eq!(next_line(3, 0, ListKey::Prev), 0);
        assert_eq!(next_line(3, 2, ListKey::Prev), 1);
        assert_eq!(next_line(3, 1, ListKey::First), 0);
        assert_eq!(next_line(3, 1, ListKey::Last), 2);
        assert_eq!(next_line(0, 0, ListKey::Last), 0);
    }
}
