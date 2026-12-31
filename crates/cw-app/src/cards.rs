//! The cards of the side panel (T15.17-T15.19). The models are plain data, so they are tested
//! without a window; the `show_*` functions only draw them.

use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::dxlisten::{DxListenView, Trend};
use cw_lang::dxwatch::{DxView, FREE_SHOWN_S};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::exchtracker::{display_field, field_parts, ExchangeView};
use cw_lang::firstwords::{AreaFirst, First};
use cw_lang::qsonotes::{NoteField, NotesView};

/// Below this window width the side panel is not shown.
pub const SIDE_MIN_WINDOW: f32 = 900.0;
/// The window height (points) up to which the side panel is "low" (T57.4): the list of Radar rows scrolls in its own area and the details card
/// of the Radar has two lines. The page has the same limit (`max-height: 800px` in `style.css`). The Radar card stood first there until
/// 2026-12-21; since then the exchange card is always first.
pub const LOW_SIDE_MAX_H: f32 = 800.0;

/// The id of the side panel with the card `side_card` (`qso`, `exchange`, `dx`). Each card has a panel of its own: egui keeps the width of a
/// panel under its id, so with one id for all the exchange card came up in the width of the notes and not in its own (T67.38a).
pub fn side_panel_id(side_card: &str) -> egui::Id {
    egui::Id::unique(("side", side_card))
}

/// The scroll area of the side panel. It takes the whole width: a panel is as wide as its content, so a card narrower than the panel (the
/// notes) made it narrower, and that width was then kept in the settings as if somebody had dragged it (T67.38a).
///
/// A rounding never makes the panel wider: at a scale of 1.25 or 1.75 the content is rounded up to a whole pixel, and beside the scroll bar
/// the panel then grew by that pixel with every frame up to its limit, and the width was kept in the settings (T67.51).
pub(crate) fn side_scroll<R>(
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::containers::scroll_area::ScrollAreaOutput<R> {
    let room = ui.available_rect_before_wrap();
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(room));
    let out = egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .show(&mut inside, add);
    let mut drawn = inside.min_rect();
    // only a card that does not fit pushes the panel out
    if drawn.width() - room.width() < 1.0 {
        drawn = drawn.intersect(room);
    }
    ui.allocate_rect(drawn, egui::Sense::hover());
    out
}

/// Whether a window `window_h` points high has the low side panel (T57.4).
pub fn low_side(window_h: f32) -> bool {
    window_h <= LOW_SIDE_MAX_H
}

/// The share of the window height the list of Radar rows may take in a low window (T57.4, pile-up); the page has the same one
/// (`max-height: 40vh` in `style.css`).
pub const RADAR_ROWS_MAX_FRACTION: f32 = 0.4;

/// The height limit (points) of the list of Radar rows in a window `window_h` points high: `Some` in a low window ([`low_side`]), where the list scrolls on its own and the queue above it stays in view; `None` above it (the list grows as before).
pub fn radar_rows_max_h(window_h: f32) -> Option<f32> {
    low_side(window_h).then_some(window_h * RADAR_ROWS_MAX_FRACTION)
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
    /// What the card showed in the place of a value that the second opinion put there (T67.16): the value is underlined and this stands beside it.
    pub first: Option<First>,
    /// Only the first reading has the value: the second opinion has not judged it yet (T67.16).
    pub unjudged: bool,
    /// The callsign is one of the list: what the card itself has read (T67.20). Neither of the two marks above is for it.
    pub read: Option<String>,
    /// The number of the caller was read in one transmission only: check it by ear (T67.45).
    pub by_ear: bool,
}

impl CardField {
    /// What the tooltip says of a value that only the second opinion read, as that of a word of the text: whose reading it is, then what was read there
    /// first.
    fn first_tip(&self) -> Option<String> {
        use crate::revision::{raw_line, SecondMark};
        self.first.as_ref().map(|f| match f.second {
            true => SecondMark::Word(f.text.clone()).hover(),
            false => raw_line(&f.text),
        })
    }

    /// What the tooltip says of a callsign of the list.
    fn list_tip(&self) -> Option<String> {
        let read = self.read.as_ref()?;
        Some(crate::listed::tip(read))
    }

    /// The tooltip of the value.
    fn tip(&self) -> String {
        let note = self.warn_note.as_ref();
        let copy = note.map_or(txt().card_copy_tip, |n| n.0.as_str());
        let tip = if self.by_ear {
            format!("{}\n{copy}", txt().card_by_ear)
        } else {
            copy.to_string()
        };
        match self.list_tip().or_else(|| self.first_tip()) {
            Some(first) => format!("{first}\n{tip}"),
            None if self.unjudged => format!("{}\n{tip}", txt().card_first_tip),
            None => tip,
        }
    }

    /// The name of the copy button of the value for a screen reader; it has the first reading too, which is drawn beside the button, and says when the value
    /// itself is one.
    fn button_name(&self) -> String {
        let mut name = copy_button_name(self.caption, &self.value);
        if self.by_ear {
            name = format!("{name}, {}", txt().card_by_ear);
        }
        match self.list_tip().or_else(|| self.first_tip()) {
            Some(first) => format!("{name}, {}", first.replace('\n', ", ")),
            None if self.unjudged => format!("{name}, {}", txt().first_reading),
            None => name,
        }
    }

    /// The text of the value for the clipboard and where it comes from; `None` when there is nothing to copy.
    fn to_copy(&self) -> Option<(String, Origin)> {
        (!self.copy.is_empty()).then(|| {
            let origin = Origin::of(self.read.clone(), self.unjudged);
            (self.copy.clone(), origin)
        })
    }
}

/// Where a copied value comes from, which the status bar says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The card has read it.
    Read,
    /// Only the first reading has it: the second opinion has not judged it yet (T67.16).
    First,
    /// A callsign of the list: what the card itself has read (T67.20).
    List(String),
}

impl Origin {
    /// The origin of a value of the card: `read` as in [`CardField::read`], `unjudged` as in [`CardField::unjudged`].
    fn of(read: Option<String>, unjudged: bool) -> Origin {
        match read {
            Some(read) => Origin::List(read),
            None if unjudged => Origin::First,
            None => Origin::Read,
        }
    }
}

/// What the status bar says was copied: `text`, and where it comes from unless the card has read it.
pub fn copied_note(text: &str, origin: &Origin) -> String {
    match origin {
        Origin::First => format!("{text} ({})", txt().first_reading),
        Origin::List(read) => format!("{text} ({})", fill(txt().copied_from_list, &[read])),
        Origin::Read => text.to_string(),
    }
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
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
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
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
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
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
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
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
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

/// A one-line form of a channel's card with the frequency in front (`1100: K3LR: 5NN 05 | –`), written as in the rows of the text
/// (`7011.496: …` for a radio frequency).
pub fn channel_line_prefix(hz: f64, line: &str) -> String {
    format!("{}: {line}", crate::textpanel::freq_cell(hz))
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

/// The word of a number that was read once, under it: its other sign besides the colour (T67.45).
pub const ONCE: &str = "1\u{d7}";

/// The sign of the same number where one line has no room under it.
pub const DOUBT: &str = "?";

/// What a one-line form of the card says after the separator of the areas up to and with the caller's number, when it was read once (T67.45), and the length
/// of the number, bytes; `None` when it is not to be checked by ear.
pub fn once_in_line(
    caller: &cw_lang::qso::Area,
    format: &ExchangeFormat,
) -> Option<(String, usize)> {
    let v = caller.exchange.as_ref()?;
    if !cw_lang::exch_card::check_by_ear(v, format) {
        return None;
    }
    let number = display_field(v.field.as_ref()?, format);
    let report = v.report.as_deref().unwrap_or_default();
    Some((format!("{report} {number}"), number.len()))
}

/// The layout of a one-line form with the caller's number in `color`, `once` as [`once_in_line`] gives it.
pub fn with_once(
    job: egui::text::LayoutJob,
    once: Option<&(String, usize)>,
    color: egui::Color32,
) -> egui::text::LayoutJob {
    let Some((words, n)) = once else { return job };
    let sep = job.text.find(LINE_SEP).unwrap_or(0);
    // the row of a channel has the number without its report
    let short = format!(" {}", &words[words.len() - n..]);
    let part = &job.text[sep..];
    let found = |w: &str| part.find(w).map(|at| sep + at + w.len());
    let Some(to) = found(words).or_else(|| found(&short)) else {
        return job;
    };
    let from = to - n;
    let mut out = egui::text::LayoutJob {
        text: String::new(),
        sections: Vec::new(),
        ..job.clone()
    };
    for s in &job.sections {
        let (a, b) = (s.byte_range.start.0, s.byte_range.end.0);
        let cut = |x: usize| x.clamp(a, b);
        for (i, j, once) in [
            (a, cut(from), false),
            (cut(from), cut(to), true),
            (cut(to), b, false),
        ] {
            if i < j {
                let mut format = s.format.clone();
                if once {
                    format.color = color;
                }
                out.append(&job.text[i..j], 0.0, format.clone());
                // a sign besides the colour, raised as on paper: no digit looks like it (T67.45)
                if once && j == to {
                    // (nothing in the bar is smaller than 11 points)
                    format.font_id.size = (format.font_id.size * 0.7).max(11.0);
                    format.valign = egui::Align::TOP;
                    out.append(DOUBT, 0.0, format);
                }
            }
        }
    }
    out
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
    /// The rows of the queue: those of the Radar and the stations of the SDR in the background (FUNC2.12).
    pub queue_rows: Vec<cw_lang::radar::RadarRow>,
    /// The scores and the queue.
    pub sap: cw_lang::sap::SapView,
    /// The forecasts of the end of a QSO.
    pub forecasts: Vec<cw_lang::radar::ForecastView>,
    /// The RTTY receiver is on (T50.10, P4).
    pub rtty: bool,
    /// A receiver runs (T57.1, D7): an empty card waits for a signal; when nothing is received it says it does not listen.
    pub listening: bool,
    /// A receiver is being opened: an empty card says that.
    pub starts: Option<&'static str>,
    /// The window of the waterfall in Hz, which the map of the new look frames (M66, T66.3).
    pub window_hz: Option<(f64, f64)>,
    /// An action of the queue chose a station: its line comes into view in the list (`MapOpts::reveal`).
    pub reveal: bool,
    /// The card of the next stations has its places and buttons; until the first station of the session, without a radio, it is one line (T67.33a).
    pub next_open: bool,
}

/// The margin of the strip of the queue buttons (points; the page: `#card-queue`): with buttons of 44 points and the frame it is 54 high.
const QUEUE_STRIP_MARGIN: i8 = 6;

/// Draws the card of the next stations, the first thing of the panel, over the exchange card: the
/// cards change their height during the reception and moved the buttons away from under the pointer, so this one keeps its height
/// ([`crate::next_ui`]) from the first station of the session on, and with a radio (`open`); before it the card is one line. It stays when the Radar card is folded.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_queue_strip(
    ui: &mut egui::Ui,
    rows: &[cw_lang::radar::RadarRow],
    sap: &cw_lang::sap::SapView,
    here: Option<&crate::next_ui::HereLine>,
    freq: &dyn Fn(&cw_lang::radar::RadarRow) -> String,
    listed: &crate::next_ui::ListedStations,
    open: bool,
    theme: &Theme,
) -> Option<crate::next_ui::NextOut> {
    let low = ui.ctx().content_rect().height() < crate::next_ui::LOW_CARD_H;
    crate::card_kit::card_frame(theme)
        .inner_margin(egui::Margin::same(QUEUE_STRIP_MARGIN))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !open {
                crate::next_ui::show_empty_card(ui, theme);
                return None;
            }
            crate::next_ui::show_next_card(ui, rows, sap, here, freq, listed, low, theme)
        })
        .inner
}

/// Draws the Radar card of a frame with the folds and preferences of the settings (the Contest area).
pub(crate) fn show_radar_frame(
    ui: &mut egui::Ui,
    f: &RadarFrame,
    extra: &crate::settings::Settings,
    theme: &Theme,
) -> crate::radar_ui::RadarOut {
    let rows_max_h = radar_rows_max_h(ui.ctx().content_rect().height());
    crate::card_kit::card_frame(theme)
        .show(ui, |ui| {
            // the header is the title of the card and the body has no indent (`show_unindented` in `show_radar`) and no line beside it
            ui.visuals_mut().indent_has_left_vline = false;
            ui.set_width(ui.available_width());
            crate::radar_ui::show_radar(
                ui,
                &f.rows,
                &f.sap,
                &f.forecasts,
                extra.radar_forecast,
                extra.radar_collapsed,
                extra.radar_settings_open,
                f.rtty,
                (f.listening, f.starts),
                rows_max_h,
                &crate::radar_map_ui::MapOpts {
                    window_hz: f.window_hz,
                    // the pills follow the labels of the waterfall: with the labels off there are none (M66, T66.5)
                    pills: cw_lang::wf_label::LabelLevel::resolve(
                        &extra.wf_label_level,
                        extra.wf_labels,
                    ) != cw_lang::wf_label::LabelLevel::Off,
                    reveal: f.reveal,
                },
                theme,
            )
        })
        .inner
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
    /// The text a click on a field copied, and whether only the first reading has it (T67.16).
    pub copied: Option<(String, Origin)>,
    /// The hint was clicked (or Enter on it): the field for the own callsign takes the focus.
    pub focus_call: bool,
    /// The swap button was clicked: the run station and the caller of this exchange trade places (T38.19).
    pub swap: bool,
    /// The chip of a station was clicked: the channel the Radar should choose (M66, T66.6).
    pub select: Option<u32>,
    /// The button of the steps and the previous exchanges was pressed (review T66.12).
    pub more: bool,
    /// The fold button of the heading was pressed (review T66.12).
    pub fold: bool,
}

/// What the heading of the exchange card says of a contact that is in the log of N1MM (FUNC2.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoggedNote {
    /// The words, the longest first: the first ones that fit are shown.
    pub texts: Vec<String>,
    /// The tooltip.
    pub tip: String,
    /// The second opinion speaks against the callsign in the log (T67.22): the note stands in the place of the title and comes before any other; what the second
    /// opinion reads stands out in it ([`logged_words`]).
    pub doubt: bool,
}

/// What the new exchange card (M66, T66.6) draws besides the areas.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardExtra {
    /// The channel of the station of the run area and of the caller area, when it is in the queue of the Radar (a chip with its callsign then chooses it).
    pub chips: [Option<u32>; 2],
    /// The text of the supposition of the end (the closing of the station that runs, with the forecast when it is on), `None` when there is none.
    pub end_note: Option<String>,
    /// A low window ([`low_side`]): each area in one line (`CQ DL1ABC 5NN 15`), without the steps and the previous exchanges, so that
    /// the map and the list of the Radar under the card stay in view (T66.9, decision 2026-12-21; the page's `@media (max-height: 800px)`).
    pub compact: bool,
    /// The steps of the QSO and the previous exchanges behind one button (decision after the review T66.12: folded by default while the Radar
    /// has stations, so that its map and list stay in view): `None` without the button, `Some(open)` with it.
    pub fold: Option<bool>,
    /// The card is folded to its heading, as the Radar card.
    pub collapsed: bool,
    /// The station of the run area and of the caller area was worked on this band (N1MM, FUNC2.4).
    /// The tooltip of its mark, `None` for one that was not.
    pub worked: [Option<String>; 2],
    /// The station whose logged contact closed the card, while the card is empty since; or what the second opinion has against a contact (T67.22).
    pub logged: Option<LoggedNote>,
    /// What the card showed in the places of the values of the run area and of the caller area that the second opinion put there (T67.16).
    pub first: [AreaFirst; 2],
    /// Which values only the first reading has so far: the heading of the card says so (T67.16).
    pub unjudged: cw_lang::qso::Unjudged,
    /// What the card itself has read in the place of the callsign of the run area and of the caller area that is one of the list (T67.20).
    pub read: [Option<String>; 2],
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

/// The size of the listening value of the DX station, points (T23.7: the first thing to read on the DX card).
const LISTEN_PT: f32 = 36.0;
/// The size of the measured place, points (FUNC3.4).
const MEASURED_PT: f32 = 28.0;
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
pub(crate) fn apply_side_scroll_style(ui: &mut egui::Ui) {
    let h = ui.ctx().content_rect().height();
    let s = side_scroll_style(h, &ui.spacing().scroll);
    ui.spacing_mut().scroll = s;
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
/// caller with what they sent, the sign of a zone that does not fit), and, for a channel that closed, how long ago (RU-5, RU-18). A radio
/// frequency is in kHz, as in the rows of the text (`7011.496  UW8QPB | –`).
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
        "{:>4}  {}{} | {}{}",
        crate::textpanel::freq_cell(card.hz),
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
/// selects; the toggle beside the heading makes the card follow the last speaker again (RU-6). `listed` has the callsigns of the list of each card
/// (T67.20). Returns what was asked for now.
pub fn show_channel_list(
    ui: &mut egui::Ui,
    cards: &[cw_lang::qso::ChannelCard],
    listed: &[crate::listed::Listed],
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
    for (i, c) in cards.iter().enumerate() {
        let color = if c.closed_for.is_some() {
            theme.text_faint
        } else {
            theme.text
        };
        let (line, age) = channel_line_parts(c, format);
        let mut job = line_job(&line, egui::FontId::monospace(13.0), color, theme.zone_warn);
        let once = once_in_line(&c.areas.caller, format);
        job = with_once(job, once.as_ref(), theme.by_ear());
        let own = listed.get(i).cloned().unwrap_or_default();
        let by_ear = once.as_ref().map(|_| txt().card_by_ear);
        let list_tip = crate::listed::line_tip(by_ear, &own);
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
                // laid out here, as the button does it: the dots need the places of the callsigns
                let pad = ui.spacing().button_padding;
                job.wrap.max_width = ui.available_width() - 2.0 * pad.x;
                let galley = ui.painter().layout_job(job);
                let text = std::sync::Arc::clone(&galley);
                let r = ui.add(egui::Button::selectable(is_sel, text).sense(sense));
                let at = egui::pos2(
                    r.rect.left() + pad.x,
                    r.rect.center().y - galley.size().y / 2.0,
                );
                crate::listed::dots_in_line(ui, at, &galley, &own, theme);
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
        if let Some(tip) = &list_tip {
            r.clone().on_hover_text(tip);
            let name = format!("{line}, {}", tip.replace('\n', ", "));
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, is_sel, &name));
        }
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

/// The fields of one area: the callsign of the area (`?` when the role is not known, dash when nobody was heard), report and field. `first` has the
/// marks of the values that the second opinion put there (T67.16); a value that is not shown has none.
pub fn area_fields(
    area: &cw_lang::qso::Area,
    first: &AreaFirst,
    format: &ExchangeFormat,
) -> Vec<CardField> {
    let mut f = exchange_fields(area.exchange.as_ref(), format);
    let dash = "–".to_string();
    f[0].value = area.call.clone().unwrap_or(dash);
    f[0].copy = area.call.clone().filter(|c| c != "?").unwrap_or_default();
    f[0].note = area.to.as_ref().map(|c| fill(txt().card_to, &[c]));
    let marks = [&first.call, &first.report, &first.field, &first.field2];
    for (f, mark) in f.iter_mut().zip(marks) {
        f.first = mark.clone().filter(|_| !f.copy.is_empty());
    }
    f
}

/// Draws the exchange card without the extras of M66 (the tests of the card's layout).
#[cfg(test)]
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
    show_exchange_with(
        ui,
        areas,
        hint,
        history,
        format,
        theme,
        clock,
        swap,
        &CardExtra::default(),
    )
}

/// Draws the exchange card; returns what it asks for. `hint` is the line under the heading ([`exchange_hint`]). The steps of the QSO, the
/// frames of the two roles, the state of every field and the bar of a previous exchange are M66 (T66.6).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn show_exchange_with(
    ui: &mut egui::Ui,
    areas: &cw_lang::qso::Areas,
    hint: Option<&str>,
    history: &[ExchangeView],
    format: &ExchangeFormat,
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
    swap: SwapView,
    extra: &CardExtra,
) -> ExchangeOut {
    show_exchange_in(
        ui,
        areas,
        hint,
        history,
        format,
        theme,
        clock,
        swap,
        extra,
        &mut |_| {},
    )
}

/// [`show_exchange_with`] with the list of the cards of the channels inside the card, under its heading and hint, where the page has it (
/// decision after the review T66.12; it stood over the card before).
#[allow(clippy::too_many_arguments)]
pub fn show_exchange_in(
    ui: &mut egui::Ui,
    areas: &cw_lang::qso::Areas,
    hint: Option<&str>,
    history: &[ExchangeView],
    format: &ExchangeFormat,
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
    swap: SwapView,
    extra: &CardExtra,
    channels: &mut dyn FnMut(&mut egui::Ui),
) -> ExchangeOut {
    let mut more = false;
    let mut fold_clicked = false;
    let mut copied = None;
    let mut select = None;
    let mut focus_call = false;
    // the heading row holds the swap button (T38.19): the row is only as high as its content, so the card keeps its height and
    // the areas do not move (a plain horizontal row would be taller)
    let mut swap_clicked = false;
    // the new look: the row is as high as its 44-point button, so that the heading stands on its middle (the row of height 0 put it on top)
    // in a window as low as the smallest one the row is as high as the buttons of the queue above it, so that both areas are in view (T67.38a)
    let head_h = if ui.ctx().content_rect().height() < crate::next_ui::LOW_CARD_H {
        crate::radar_ui::LOW_KEY_H
    } else {
        crate::theme::TOUCH_MIN
    };
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), head_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // what the second opinion has against a contact takes the place of the title: beside it the words do not fit in a panel of the usual width (T67.22)
            let doubt = extra.logged.as_ref().is_some_and(|n| n.doubt);
            if !doubt {
                ui.label(
                    egui::RichText::new(txt().card_exchange)
                        .strong()
                        .size(crate::theme::CARD_HEADING_PT),
                );
            }
            // pressed while the roles of this exchange are swapped (UX38-6); on only with a current exchange (UX38-10)
            // a button of 44 points with its key beside the word, as the mock-up
            let button = {
                egui::Button::new(egui::RichText::new(txt().card_swap).size(12.0).strong())
                    .shortcut_text(egui::RichText::new("X").size(11.0).color(theme.text_dim))
                    .min_size(egui::vec2(0.0, head_h))
                    .corner_radius(egui::CornerRadius::same(8))
                    .selected(swap.swapped)
            };
            // the button at the right edge and the note left of it, as the page's heading
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // the fold button at the right edge, as the Radar card
                let what = if extra.collapsed {
                    txt().exchange_expand
                } else {
                    txt().exchange_collapse
                };
                let b = ui.add(
                    egui::Button::new(if extra.collapsed {
                        "\u{25b8}"
                    } else {
                        "\u{25be}"
                    })
                    .min_size(egui::vec2(28.0, 0.0)),
                );
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, what));
                crate::theme::focus_ring(ui, &b);
                fold_clicked = b.on_hover_text(what).clicked();
                swap_clicked = ui
                    .add_enabled(swap.on, button)
                    .on_hover_text(txt().card_swap_tip)
                    .clicked();
                // the note beside the button, in the same row: the card keeps its height (UX38b-7); it is cut, not wrapped. The roles
                // were swapped by hand, and X takes it back (UX38-6, CR38-4)
                let note = |ui: &mut egui::Ui| {
                    // with less room only its "…" would be seen; the shortest words of a doubt are one sign
                    if !doubt && ui.available_width() < HEAD_NOTE_MIN_W {
                        return;
                    }
                    if shows_swap_note(swap) && !doubt {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(txt().card_swapped)
                                    .size(f32::from(theme.caption_pt))
                                    .color(theme.text_dim),
                            )
                            .truncate(),
                        );
                    } else if let Some(n) = &extra.logged {
                        // why the card is empty: in the room of the note of the swap, so nothing moves
                        let room = ui.available_width();
                        let fits = |t: &&String| head_width(ui, theme, t) <= room;
                        let words = n.texts.iter().find(fits).or(n.texts.last());
                        let note = logged_words(words.map_or("", String::as_str), doubt, theme);
                        ui.add(egui::Label::new(note).truncate())
                            .on_hover_text(&n.tip);
                    }
                };
                // a value that the second opinion has not judged yet (T67.16)
                let judged = extra.unjudged.iter().flatten().all(|x| !x);
                if doubt {
                    // in the place of the title and not beside the button: it is no offer to swap
                    let layout = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(ui.available_size(), layout, note);
                } else if extra.collapsed || judged {
                    note(ui);
                } else {
                    let size = egui::vec2(first_reading_mark(ui, theme), ui.available_height());
                    let layout = egui::Layout::right_to_left(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, layout, note);
                }
            });
        },
    );
    if extra.collapsed {
        return ExchangeOut {
            swap: swap_clicked,
            fold: fold_clicked,
            ..ExchangeOut::default()
        };
    }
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
    channels(ui);
    // the steps of the QSO, read from the areas (facts), and under them the line of the supposed end (a supposition, in its own frame)
    if !extra.compact {
        show_steps(ui, areas, extra, theme);
    }
    let mut both: Vec<Vec<CardField>> = [&areas.run, &areas.caller]
        .into_iter()
        .zip(&extra.first)
        .map(|(a, first)| area_fields(a, first, format))
        .collect();
    // how tight the two lines are: what the frame of an area leaves of the card
    let fit = line_fit(
        ui,
        &both.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        ui.available_width() - 2.0 * (f32::from(AREA_LINE_MARGIN) + 1.0),
        extra.worked.iter().any(Option::is_some),
    );
    // the two fixed areas: the run station and the caller; a role that is not known is `?`
    if let Some(f) = both[1].get_mut(2) {
        let once = |v| cw_lang::exch_card::check_by_ear(v, format);
        f.by_ear = areas.caller.exchange.as_ref().is_some_and(once);
    }
    for (n, (caption, area)) in [
        (txt().area_run, &areas.run),
        (txt().area_caller, &areas.caller),
    ]
    .into_iter()
    .enumerate()
    {
        let frame = {
            // the frame follows the state of the callsign of the area: sure, unsure, nobody heard (with its shape in the tiles and the word in their notes)
            let edge = match cw_lang::exch_card::field_state(area.call.as_deref().unwrap_or("–"), 0)
            {
                _ if area.call.as_deref().is_some_and(|c| c.ends_with('?')) => theme.warn,
                // a callsign of the list is not what the card has read: nobody calls it sure (T67.46d)
                _ if extra.read[n].is_some() => theme.warn,
                cw_lang::exch_card::FieldState::Sure => theme.ok,
                cw_lang::exch_card::FieldState::Unsure => theme.warn,
                cw_lang::exch_card::FieldState::Missing => theme.edge,
            };
            egui::Frame::new()
                .fill(crate::theme::mix(theme.bg_panel, theme.bg_widget, 0.45))
                .stroke(egui::Stroke::new(1.0, edge))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(if extra.compact {
                    egui::Margin::symmetric(AREA_LINE_MARGIN, 4)
                } else {
                    egui::Margin::symmetric(12, 10)
                })
        };
        if n == 1 {
            ui.add_space(if extra.compact { 2.0 } else { 6.0 });
        }
        let mut fields = std::mem::take(&mut both[n]);
        for (f, unjudged) in fields.iter_mut().zip(extra.unjudged[n]) {
            f.unjudged = unjudged;
        }
        fields[0].read = extra.read[n].clone();
        // a mark that is still there is that of the callsign that the card has read
        fields[0].first.take_if(|_| extra.read[n].is_some());
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            if extra.compact {
                let role = if n == 0 {
                    txt().role_cq
                } else {
                    txt().role_caller
                };
                paint_area_line(
                    ui,
                    fit,
                    role,
                    caption,
                    &fields,
                    theme,
                    &mut copied,
                    extra.worked[n].as_deref(),
                );
                return;
            }
            // the caption row has the chip of the station (it chooses the station in the Radar) and is as high with it as without it
            fixed_row(ui, 18.0, |ui| {
                ui.label(
                    egui::RichText::new(caption)
                        .size(f32::from(theme.caption_pt))
                        .strong()
                        .color(theme.text_dim),
                );
                if let Some(tip) = &extra.worked[n] {
                    let mark = egui::RichText::new(crate::n1mm::WORKED_MARK);
                    ui.label(mark.strong().color(theme.warn)).on_hover_text(tip);
                }
                if let (Some(ch), Some(call)) = (extra.chips[n], area.call.as_deref()) {
                    let r = ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(call).monospace().color(theme.call),
                            )
                            .small(),
                        )
                        .on_hover_text(txt().radar_title);
                    crate::theme::focus_ring(ui, &r);
                    if r.clicked() {
                        select = Some(ch);
                    }
                }
            });
            paint_area_tiles(ui, &fields, theme, &mut copied);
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
    // a low window has no list of the previous exchanges (T66.9): the Radar under the card comes first
    let prev: Vec<&ExchangeView> = if extra.compact {
        Vec::new()
    } else {
        history.iter().rev().take(PREVIOUS_SHOWN).collect()
    };
    // the button of the steps and the previous exchanges while the Radar has stations (review T66.12; the page's `#exchange-more`)
    if let (Some(open), false) = (extra.fold, extra.compact) {
        ui.add_space(4.0);
        let r = ui.add(
            egui::Button::new(
                egui::RichText::new(more_text(open, prev.len()))
                    .size(f32::from(theme.caption_pt))
                    .color(theme.text_dim),
            )
            .frame(false),
        );
        crate::theme::focus_ring(ui, &r);
        more = r.clicked();
    }
    let prev = if extra.fold == Some(false) {
        Vec::new()
    } else {
        prev
    };
    if !prev.is_empty() {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(txt().card_previous.to_uppercase())
                .size(f32::from(theme.caption_pt))
                .strong()
                .color(theme.text_dim),
        );
        for v in prev {
            // the bar of the state: a complete exchange (a report and a field) or an incomplete one; a shape, a colour and a word
            let complete = cw_lang::exch_card::exchange_complete(v);
            let (glyph, colour, word) = if complete {
                (
                    '\u{25cf}',
                    theme.group_color(cw_lang::sap::Group::Window),
                    txt().prev_complete,
                )
            } else {
                (
                    '\u{25d0}',
                    theme.group_color(cw_lang::sap::Group::Prepare),
                    txt().prev_partial,
                )
            };
            let line = ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.add_space(8.0);
                ui.label(egui::RichText::new(glyph).color(colour))
                    .on_hover_text(word);
                ui.label(line_job(
                    &previous_line(v, format, &clock(v.t_first)),
                    egui::FontId::monospace(f32::from(theme.caption_pt)),
                    theme.text,
                    theme.zone_warn,
                ));
            });
            // the bar of the state at the left of the line, as the mock-up's "Poprzednie"
            let r = line.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_size(r.min, egui::vec2(3.0, r.height())),
                egui::CornerRadius::ZERO,
                if complete { theme.edge } else { colour },
            );
        }
    }
    ExchangeOut {
        copied,
        focus_call,
        swap: swap_clicked,
        select,
        more,
        fold: fold_clicked,
    }
}

/// The margin of a compact area at its left and right, points.
const AREA_LINE_MARGIN: i8 = 6;

/// Least room for the note in the heading of the exchange card, points.
const HEAD_NOTE_MIN_W: f32 = 48.0;

/// The words of a [`LoggedNote`]. With a doubt the callsign in the log is quiet, and what the second opinion reads stands out.
fn logged_words(words: &str, doubt: bool, theme: &Theme) -> egui::text::LayoutJob {
    let font = egui::FontId::proportional(f32::from(theme.caption_pt));
    let read = words.find(['\u{b7}', '\u{2260}']).filter(|_| doubt);
    let (log, read) = words.split_at(read.unwrap_or(words.len()));
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in [(log, theme.text_dim), (read, theme.warn)] {
        if !text.is_empty() {
            let format = egui::TextFormat::simple(font.clone(), color);
            job.append(text, 0.0, format);
        }
    }
    job
}

/// The width of `text` as a note in the heading of the exchange card.
fn head_width(ui: &egui::Ui, theme: &Theme, text: &str) -> f32 {
    let font = egui::FontId::proportional(f32::from(theme.caption_pt));
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), font, theme.text_dim);
    galley.size().x
}

/// Puts "1st reading" at the left end of the room that is left in the heading of the exchange card or the DX card, beside the title, while the second opinion has not
/// judged a value of the card (T67.16): always at one place, and only where it is whole. Returns the width of the room that is left right of it.
fn first_reading_mark(ui: &mut egui::Ui, theme: &Theme) -> f32 {
    let font = egui::FontId::proportional(f32::from(theme.caption_pt));
    let mark = ui
        .painter()
        .layout_no_wrap(txt().card_first.into(), font, theme.text_dim);
    let left = ui.available_rect_before_wrap();
    if mark.size().x > left.width() {
        return left.width();
    }
    let at = egui::pos2(left.left(), left.center().y - mark.size().y / 2.0);
    let rect = egui::Rect::from_min_size(at, mark.size());
    let r = ui.interact(rect, ui.scope_id().with("card-first"), egui::Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, txt().card_first_tip));
    r.on_hover_text(txt().card_first_tip);
    ui.painter().galley(at, mark, theme.text_dim);
    (left.right() - rect.right() - ui.spacing().item_spacing.x).max(0.0)
}

/// [`first_reading_mark`] in the heading `head` of the DX card (T67.30), left of the room `taken` by the button at its right end. The rows under the heading
/// stay where they are.
fn dx_first_mark(ui: &mut egui::Ui, theme: &Theme, head: egui::Rect, taken: f32) {
    let left = head.right() + ui.spacing().item_spacing.x;
    let room = egui::Rect::from_x_y_ranges(left..=ui.max_rect().right() - taken, head.y_range());
    first_reading_mark(
        &mut ui.new_child(egui::UiBuilder::new().max_rect(room)),
        theme,
    );
}

/// The words of the button of the steps and the previous exchanges (review T66.12; `moreText` of `web/cards.js` is the twin): the mark of the fold,
/// the two names, and the number of previous exchanges when there are any.
pub fn more_text(open: bool, previous: usize) -> String {
    let n = if previous > 0 {
        format!(" ({previous})")
    } else {
        String::new()
    };
    format!(
        "{} {} · {}{n}",
        if open { '\u{25be}' } else { '\u{25b8}' },
        txt().qso_steps_label,
        txt().card_previous
    )
}

/// The steps of the QSO (CQ, call, exchange) as facts of the two areas, each with a shape (● read, ○ not yet), and the reserved line of the supposed end.
fn show_steps(ui: &mut egui::Ui, areas: &cw_lang::qso::Areas, extra: &CardExtra, theme: &Theme) {
    let st = cw_lang::exch_card::qso_steps(areas);
    // folded while the Radar has stations (review T66.12); the line of the supposed end stays, it tells when to call
    if extra.fold != Some(false) {
        step_pills(ui, &st, theme);
    }
    fixed_row(ui, 22.0, |ui| {
        if let Some(text) = &extra.end_note {
            ui.label(
                egui::RichText::new(text)
                    .italics()
                    .size(f32::from(theme.caption_pt))
                    .color(theme.warn),
            );
        }
    });
}

/// The steps of the QSO as pills (the new look): a step reached is filled, the step the QSO is at is filled in the callsign colour, a step not
/// reached has a dashed edge; each keeps its shape (● ○) and its word.
fn step_pills(ui: &mut egui::Ui, st: &cw_lang::exch_card::Steps, theme: &Theme) {
    let steps = [
        (st.cq, txt().radar_phase_cq),
        (st.call, txt().qso_step_call),
        (st.exchange, txt().radar_phase_exchange),
    ];
    let cur = steps.iter().rposition(|s| s.0);
    let gap = 4.0;
    let w = ((ui.available_width() - gap * 2.0) / 3.0).max(30.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (i, (done, name)) in steps.into_iter().enumerate() {
            let (rect, r) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::hover());
            let now = cur == Some(i);
            let (fill, text_c) = if now {
                (theme.call, theme.bg_window)
            } else if done {
                (theme.call_bg, theme.text)
            } else {
                (egui::Color32::TRANSPARENT, theme.text_dim)
            };
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(15), fill);
            if !done {
                crate::card_kit::dashed_rect(
                    ui.painter(),
                    rect.shrink(0.5),
                    egui::Stroke::new(1.0, theme.edge),
                );
            }
            let glyph = if done { '\u{25cf}' } else { '\u{25cb}' };
            let font = egui::FontId::proportional(11.0);
            ui.painter_at(rect).text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{glyph} {name}"),
                font,
                text_c,
            );
            r.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Label,
                    true,
                    format!("{}: {glyph} {name}", txt().qso_steps_label),
                )
            });
        }
    });
}

/// The largest width of the role column of a compact area (points; the page: 60 px): a longer role ends with "…" (T66.10).
pub const ROLE_COL_W: f32 = 60.0;
/// The size of the role of a compact area (points; the page: 10 px).
pub const ROLE_PT: f32 = 10.0;

/// The width of the role column of the compact areas in the language of the moment: the longer of the two roles (`CQ`, the caller) and 2 points,
/// at most [`ROLE_COL_W`]; the same in both areas, so the columns line up (T66.10; the page measures the same in `renderExchange`).
pub fn role_col_w(ui: &egui::Ui) -> f32 {
    let w = [txt().role_cq, txt().role_caller]
        .iter()
        .map(|r| {
            ui.painter()
                .layout_no_wrap(
                    (*r).to_string(),
                    egui::FontId::proportional(ROLE_PT),
                    egui::Color32::WHITE,
                )
                .size()
                .x
        })
        .fold(0.0, f32::max);
    (w.ceil() + 2.0).min(ROLE_COL_W)
}

/// The width of the mark of a station worked before (N1MM), points: the narrowest column of the role.
fn mark_w(ui: &egui::Ui) -> f32 {
    let font = egui::FontId::proportional(ROLE_PT);
    let mark = crate::n1mm::WORKED_MARK.to_string();
    let drawn = ui
        .painter()
        .layout_no_wrap(mark, font, egui::Color32::WHITE);
    drawn.size().x.ceil() + 4.0 // the mark is bold
}

/// The size of what was read first in the place of a value of the card (points; the page the same).
const FIRST_PT: f32 = 11.0;

/// A value that only the second opinion read (T67.16) is underlined as a word of the text that a revision changed is ([`crate::textpanel::span_format`]).
fn marked(ui: &egui::Ui, value: egui::RichText, theme: &Theme) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontSelection::Default;
    value.append_to(&mut job, ui.style(), font, ui.text_valign());
    for s in &mut job.sections {
        s.format.underline = egui::Stroke::new(1.5, theme.warn);
    }
    job.into()
}

/// So many characters of what was read first in the place of a value have to fit: one letter of many would read as the whole.
const FIRST_LEAST: usize = 4;

/// What was read first in the place of a value, small, pale and struck through, cut with an ellipsis to `room` points: the line of the value has them left,
/// so nothing moves (RU-15). `None` when nothing was read there, and where fewer than its first `least` characters fit (the tooltip of the value has it).
fn first_galley(
    ui: &egui::Ui,
    first: &First,
    room: f32,
    least: usize,
    theme: &Theme,
) -> Option<std::sync::Arc<egui::Galley>> {
    let font = egui::FontId::monospace(FIRST_PT);
    let least: String = first.text.chars().take(least).collect();
    let least = ui
        .painter()
        .layout_no_wrap(least, font.clone(), theme.text_dim);
    if first.text.is_empty() || least.size().x > room {
        return None;
    }
    let format = egui::TextFormat {
        font_id: font,
        color: theme.text_dim,
        strikethrough: egui::Stroke::new(1.0, theme.text_dim),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::single_section(first.text.clone(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    Some(ui.painter().layout_job(job))
}

/// Puts what was read first in the place of the value `f` in the room that is left in the row of `ui`, when that is enough for its first `least` characters.
fn show_first(ui: &mut egui::Ui, f: &CardField, least: usize, theme: &Theme) {
    let galley = f
        .first
        .as_ref()
        .and_then(|first| first_galley(ui, first, ui.available_width(), least, theme));
    if let (Some(g), Some(tip)) = (galley, f.first_tip()) {
        let (rect, r) = ui.allocate_exact_size(g.size(), egui::Sense::hover());
        ui.painter().galley(rect.min, g, theme.text_dim);
        r.on_hover_text(tip);
    }
}

/// How tight the lines of the compact areas are (T67.38a): the same for both, so that their columns line up.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LineFit {
    /// The room between the values, points.
    gap: f32,
    /// The size of the report, points.
    rst_pt: f32,
    /// The size of the callsign, points.
    call_pt: f32,
    /// The role (`CQ`, the caller) stands before the callsign; the order of the areas and the tooltip of the callsign say it too.
    role: bool,
    /// The width of the column of the role, or, when that gave way, of the mark of a station worked before (0: no station is marked), points.
    role_w: f32,
    /// The width of the column of the callsign, points; a longer callsign has smaller letters, then it is cut and its tooltip has it whole.
    call_w: f32,
}

/// The size of the values of a compact area, points (the page: 18 px).
const LINE_PT: f32 = 18.0;

/// The steps in which a line gives way in a narrow panel: the gaps, the report (almost always 599), the callsign (it stands in the text and in the
/// list too), the role. What is sent with the report is never made smaller or cut: nobody can guess it, and it goes into the log.
const LINE_STEPS: [(f32, f32, f32, bool); 5] = [
    (6.0, LINE_PT, LINE_PT, true),
    (3.0, LINE_PT, LINE_PT, true),
    (3.0, 13.0, LINE_PT, true),
    (3.0, 13.0, 14.0, true),
    (3.0, 13.0, 14.0, false),
];

/// The first of the [`LINE_STEPS`] in which the lines of both `areas` fit into `room` points; when none does, the callsign gets what is left.
/// `worked`: a station of the areas is marked as worked before; the mark stands in the place of the role and stays when the role goes.
fn line_fit(ui: &egui::Ui, areas: &[&[CardField]], room: f32, worked: bool) -> LineFit {
    let mono = |text: &str, pt: f32| {
        ui.painter()
            .layout_no_wrap(
                text.to_string(),
                egui::FontId::monospace(pt),
                egui::Color32::WHITE,
            )
            .size()
            .x
    };
    let mut last = None;
    for (gap, rst_pt, call_pt, role) in LINE_STEPS {
        let call_w = mono(&"W".repeat(7), call_pt) + 1.0;
        let role_w = match (role, worked) {
            (true, _) => role_col_w(ui),
            (false, true) => mark_w(ui),
            (false, false) => 0.0,
        };
        // what stands beside the callsign in the wider of the two lines
        let beside = areas
            .iter()
            .map(|fields| {
                let values = fields.iter().enumerate().skip(1).map(|(i, f)| {
                    let pt = if i == 1 { rst_pt } else { LINE_PT };
                    let sent = f.sent.as_ref().map_or(0.0, |t| mono(t, 11.0) + gap);
                    // the sign of a wrong zone is as wide as the font has it
                    let sign = if f.warn { 14.0 + gap } else { 0.0 };
                    gap + mono(&f.value, pt) + sent + sign
                });
                values.sum::<f32>()
            })
            .fold(0.0, f32::max)
            + if role_w > 0.0 { role_w + gap } else { 0.0 };
        let fit = LineFit {
            gap,
            rst_pt,
            call_pt,
            role,
            role_w,
            call_w,
        };
        if beside + call_w <= room {
            return fit;
        }
        last = Some(LineFit {
            call_w: (room - beside).max(0.0),
            ..fit
        });
    }
    last.unwrap_or(LineFit {
        gap: 3.0,
        rst_pt: LINE_PT,
        call_pt: LINE_PT,
        role: true,
        role_w: role_col_w(ui),
        call_w: room,
    })
}

/// The least size of the letters of a long callsign in a compact area, points (T67.50): what is wider still is cut.
const CALL_LEAST_PT: f32 = 9.5;

/// The size, at most `pt` points, in which the callsign `text` stands whole in a column `room` points wide (T67.50: `LZ1ABC/P` cut to `LZ1ABC…` hid the
/// `/P`): seven characters have the full size, ten still fit the column of a panel that is not dragged narrow. Never under [`CALL_LEAST_PT`].
fn whole_call_pt(ui: &egui::Ui, text: &str, pt: f32, room: f32) -> f32 {
    let mut pt = pt;
    while pt > CALL_LEAST_PT {
        let font = egui::FontId::monospace(pt);
        let line = ui
            .painter()
            .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE);
        if line.size().x <= room {
            return pt;
        }
        pt -= 0.5;
    }
    CALL_LEAST_PT
}

/// The least room between the dots under a callsign of the list and the letters of what the card has read under them, points (T67.50).
const DOTS_ROOM: f32 = 3.0;

/// The sizes of the letters of a callsign of the list and of what the card has read under it, points: in the tiles and in the one line.
const TILE_READ: (f32, f32) = (17.0, 11.0);
const LINE_READ: (f32, f32) = (13.0, 8.0);

/// The callsign of the list in a place `size` large, and under it, small as the other spellings on the list of callsigns, what the card itself has `read`
/// (T67.46d). The two share the height that the callsign alone has there, so nothing moves; `call_pt` and `read_pt` are the sizes of their letters.
fn listed_call(
    ui: &mut egui::Ui,
    f: &CardField,
    read: &str,
    size: egui::Vec2,
    (call_pt, read_pt): (f32, f32),
    theme: &Theme,
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let line = |text: &str, pt: f32, color: egui::Color32| {
        let mut rich = egui::RichText::new(text).monospace().size(pt).color(color);
        if pt == call_pt {
            rich = rich.strong();
        }
        let wrap = Some(egui::TextWrapMode::Truncate);
        egui::WidgetText::from(rich).into_galley(ui, wrap, size.x, egui::TextStyle::Monospace)
    };
    let call = line(&f.value, call_pt, theme.call);
    let small = line(read, read_pt, theme.text_dim);
    // the rows have empty points over and under their letters: the places are those of the letters. What is left of the height stands mostly over them
    let ink = |pt: f32| {
        let font = egui::FontId::monospace(pt);
        let one = ui
            .painter()
            .layout_no_wrap("HC018".into(), font, theme.call);
        (one.mesh_bounds.top(), one.mesh_bounds.bottom())
    };
    let ((call_top, call_end), (read_top, read_end)) = (ink(call_pt), ink(read_pt));
    // from the lower edge of the letters of the callsign to that of the dots
    let up = 0.15 * call_pt;
    let dots = call.size().y - up + crate::listed::DOT_R - call_end;
    let high = call_end - call_top + dots + DOTS_ROOM + read_end - read_top;
    // (in the one line it takes up to a point of the room between the lines)
    let first = rect.bottom() - 0.2 * (rect.height() - high).max(0.0) - high;
    let first = first.max(rect.top() + call_top - 1.0);
    // (letters stand on whole pixels of the screen)
    let px = ui.pixels_per_point();
    let top = ((first - call_top) * px).ceil() / px;
    let at = egui::Rect::from_min_size(egui::pos2(rect.left(), top), call.size());
    let read_top = small.mesh_bounds.top().min(read_top);
    let under = at.bottom() - up + crate::listed::DOT_R + DOTS_ROOM - read_top;
    let small_at = egui::pos2(rect.left(), (under * px).ceil() / px);
    ui.painter().galley(at.min, call, theme.call);
    ui.painter().galley(small_at, small, theme.text_dim);
    crate::listed::dots(ui, at, up, theme);
    r
}

/// One area of the exchange card in one line (the new look in a low window, T66.9): the role, the callsign and the values, each a copy button; an
/// unsure value is in the warning colour and underlined (a shape besides the colour), the caption of the area is the tooltip of the role. The
/// callsign has a column seven characters wide, so the report and the field stand at one place in both areas (RU-15, RU6-7; the page the same); a longer
/// one has smaller letters there ([`whole_call_pt`]).
/// What was shown first in the places of the values that the second opinion put there stands at the end of the line (T67.16): the field first, which nobody
/// can guess or look up, then the report, and the callsign only where it is whole. `fit`: how tight the line is ([`line_fit`]).
#[allow(clippy::too_many_arguments)]
fn paint_area_line(
    ui: &mut egui::Ui,
    fit: LineFit,
    role: &str,
    caption: &str,
    fields: &[CardField],
    theme: &Theme,
    copied: &mut Option<(String, Origin)>,
    worked: Option<&str>,
) -> Vec<egui::Rect> {
    let mut rects = Vec::with_capacity(fields.len());
    // the values fill the line: the mark takes the place of the role, which the order of the areas and the tooltip say too
    let (role, ink, tip) = match worked {
        Some(tip) => (
            crate::n1mm::WORKED_MARK,
            theme.warn,
            format!("{caption}\n{tip}"),
        ),
        None => (role, theme.text_dim, caption.to_string()),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = fit.gap;
        if fit.role_w > 0.0 {
            let role_w = fit.role_w;
            let role = if fit.role || worked.is_some() {
                role
            } else {
                ""
            };
            // the role left in its column, as on the page
            ui.allocate_ui_with_layout(
                egui::vec2(role_w, 22.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(role_w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(role).size(ROLE_PT).strong().color(ink),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&tip);
                },
            );
        }
        for (i, f) in fields.iter().enumerate() {
            let state = cw_lang::exch_card::field_state(&f.value, f.alts.len());
            let unsure = state == cw_lang::exch_card::FieldState::Unsure;
            let mut text = egui::RichText::new(&f.value)
                .monospace()
                .size(match i {
                    0 => whole_call_pt(ui, &f.value, fit.call_pt, fit.call_w),
                    1 => fit.rst_pt,
                    _ => LINE_PT,
                })
                .strong();
            text = if i == 0 {
                text.color(theme.call)
            } else if f.warn {
                text.color(theme.zone_warn).underline()
            } else if unsure {
                text.color(theme.warn).underline()
            } else if f.by_ear {
                text.color(theme.by_ear())
            } else {
                text.color(theme.text)
            };
            // a value with a line of its own keeps that
            let text = if f.first.is_some() && (i == 0 || !(f.warn || unsure)) {
                marked(ui, text, theme)
            } else {
                text.into()
            };
            // only the callsign is cut: `line_fit` leaves the other values their room
            let label = egui::Label::new(text).sense(egui::Sense::click());
            let label = if i == 0 {
                label.truncate()
            } else {
                label.extend()
            };
            let r = if let Some(read) = &f.read {
                let pt = whole_call_pt(ui, &f.value, LINE_READ.0, fit.call_w);
                let sizes = (pt, LINE_READ.1);
                listed_call(ui, f, read, egui::vec2(fit.call_w, 22.0), sizes, theme)
            } else if i == 0 {
                let w = fit.call_w;
                let r = ui
                    .allocate_ui_with_layout(
                        egui::vec2(w, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| ui.add(label),
                    )
                    .inner;
                ui.add_space((w - r.rect.width()).max(0.0));
                r
            } else {
                ui.add(label)
            }
            .on_hover_text(if i == 0 && !fit.role {
                format!("{tip}\n{}", f.tip())
            } else {
                f.tip()
            });
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, f.button_name()));
            rects.push(r.rect);
            if f.by_ear {
                // raised after the number and outside of the layout: nothing in the line moves for it
                ui.painter().text(
                    r.rect.right_top() + egui::vec2(1.0, 0.0),
                    egui::Align2::LEFT_TOP,
                    DOUBT,
                    egui::FontId::monospace(11.0),
                    theme.by_ear(),
                );
            }
            crate::theme::focus_ring(ui, &r);
            if r.clicked() {
                *copied = f.to_copy().or(copied.take());
            }
            // the cut form sent (`A5` for 15) small after the digits and the sign of a wrong zone, as on the page (RU6-4)
            if let Some(sent) = &f.sent {
                ui.add_space(-4.0);
                ui.label(
                    egui::RichText::new(sent)
                        .monospace()
                        .size(11.0)
                        .color(theme.text_dim),
                );
            }
            if f.warn {
                ui.add_space(-4.0);
                let tip = f.warn_note.as_ref().map_or("", |n| n.0.as_str());
                ui.label(egui::RichText::new("\u{26a0}").color(theme.zone_warn))
                    .on_hover_text(tip);
            }
        }
        let (head, rest) = fields.split_at(fields.len().min(2));
        for f in rest.iter().chain(head.get(1)) {
            show_first(ui, f, FIRST_LEAST, theme);
        }
        if let Some(call) = head.first() {
            show_first(ui, call, usize::MAX, theme);
        }
    });
    rects
}

/// One area in the new look (the mock-up): the callsign large on its own line with its note at the right, then the report and the field (and the
/// second field) as tiles: the caption, the value large, the state word under it (`✓ sure`, `? unsure · or: 11`). A click on a value copies it.
/// Right of a value that the second opinion put there stands what was shown there first (T67.16).
fn paint_area_tiles(
    ui: &mut egui::Ui,
    fields: &[CardField],
    theme: &Theme,
    copied: &mut Option<(String, Origin)>,
) {
    let Some((call, rest)) = fields.split_first() else {
        return;
    };
    ui.spacing_mut().item_spacing.y = 6.0;
    // the callsign line: as high with a note as without one (RU-15)
    fixed_row(ui, 30.0, |ui| {
        let value = egui::RichText::new(&call.value)
            .monospace()
            .size(24.0)
            .strong()
            .color(theme.call);
        let value = match call.first {
            Some(_) => marked(ui, value, theme),
            None => value.into(),
        };
        let r = match &call.read {
            Some(read) => {
                let letters = call.value.chars().count().max(read.chars().count());
                let w = (11.0 * letters as f32).min(ui.available_width());
                listed_call(ui, call, read, egui::vec2(w, 30.0), TILE_READ, theme)
            }
            None => ui.add(
                egui::Label::new(value)
                    .truncate()
                    .sense(egui::Sense::click()),
            ),
        };
        let r = r.on_hover_text(call.tip());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, call.button_name()));
        if r.clicked() {
            *copied = call.to_copy().or(copied.take());
        }
        show_first(ui, call, FIRST_LEAST, theme);
        if let Some(n) = &call.note {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(n)
                            .size(f32::from(theme.caption_pt))
                            .color(theme.text_dim),
                    )
                    .truncate(),
                );
            });
        }
    });
    let gap = 6.0;
    let n = rest.len().max(1) as f32;
    let w = ((ui.available_width() - gap * (n - 1.0)) / n).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for f in rest {
            let state = cw_lang::exch_card::field_state(&f.value, f.alts.len());
            let word = match state {
                cw_lang::exch_card::FieldState::Sure => txt().field_sure,
                cw_lang::exch_card::FieldState::Unsure => txt().field_unsure,
                cw_lang::exch_card::FieldState::Missing => txt().field_missing,
            };
            let unsure = state == cw_lang::exch_card::FieldState::Unsure;
            // the word only where the field is not sure: "✓ sure" under every tile is noise (UX review of M66, 2026-12-21)
            let mut parts: Vec<String> = Vec::new();
            if state != cw_lang::exch_card::FieldState::Sure {
                parts.push(format!("{} {word}", state.glyph()));
            }
            if f.by_ear && f.alts.is_empty() {
                // the shape besides the colour: how often it was read
                parts.push(ONCE.into());
            }
            parts.extend(f.alts.iter().map(|a| alt_label(a)));
            if let Some(sent) = &f.sent {
                parts.push(sent.clone());
            }
            let note = parts.join(" · ");
            let (rect, r) = ui.allocate_exact_size(egui::vec2(w, 64.0), egui::Sense::click());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, egui::CornerRadius::same(8), theme.bg_panel);
            if unsure {
                crate::card_kit::dashed_rect(
                    &p,
                    rect.shrink(0.5),
                    egui::Stroke::new(1.0, theme.warn),
                );
            } else {
                p.rect_stroke(
                    rect,
                    egui::CornerRadius::same(8),
                    egui::Stroke::new(1.0, if r.hovered() { theme.call } else { theme.edge }),
                    egui::StrokeKind::Inside,
                );
            }
            let l = rect.left() + 8.0;
            p.text(
                egui::pos2(l, rect.top() + 6.0),
                egui::Align2::LEFT_TOP,
                f.caption.to_uppercase(),
                egui::FontId::proportional(10.0),
                theme.text_dim,
            );
            let vc = match f.warn {
                true => theme.zone_warn,
                false if f.by_ear => theme.by_ear(),
                false => theme.text,
            };
            let vr = p.text(
                egui::pos2(l, rect.top() + 20.0),
                egui::Align2::LEFT_TOP,
                &f.value,
                egui::FontId::monospace(22.0),
                vc,
            );
            if f.warn {
                // the wrong value is underlined as well: at night the whole palette is amber, and a colour alone is no mark
                p.line_segment(
                    [vr.left_bottom(), vr.right_bottom()],
                    egui::Stroke::new(2.0, theme.zone_warn),
                );
            } else if f.first.is_some() {
                p.line_segment(
                    [vr.left_bottom(), vr.right_bottom()],
                    egui::Stroke::new(1.5, theme.warn),
                );
            }
            let beside = vr.right() + gap;
            let room = rect.right() - 6.0 - beside;
            if let Some(g) = f
                .first
                .as_ref()
                .and_then(|first| first_galley(ui, first, room, FIRST_LEAST, theme))
            {
                let at = egui::pos2(beside, vr.bottom() - 3.0 - g.size().y);
                p.galley(at, g, theme.text_dim);
            }
            p.text(
                egui::pos2(l, rect.bottom() - 6.0),
                egui::Align2::LEFT_BOTTOM,
                note,
                egui::FontId::proportional(11.0),
                if unsure {
                    theme.warn
                } else if f.by_ear {
                    theme.by_ear()
                } else {
                    theme.text_dim
                },
            );
            crate::theme::focus_ring(ui, &r);
            let r = r.on_hover_text(f.tip());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, f.button_name()));
            if r.clicked() {
                *copied = f.to_copy().or(copied.take());
            }
        }
    });
}

/// A row of a fixed height (what is put in it never changes the height: the card does not move when a chip or a note comes or goes).
fn fixed_row(ui: &mut egui::Ui, height: f32, content: impl FnOnce(&mut egui::Ui)) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().interact_size.y = height;
    content(&mut child);
}

pub use cw_engine::paragraph::clock_for;

/// The text under a field of the exchange for another value that was heard for it ("or: 14").
pub fn alt_label(value: &str) -> String {
    fill(txt().card_alt, &[value])
}

/// "12 s temu" / "2 min temu".
pub fn ago_text(age_s: f64) -> String {
    let a = age_s.max(0.0);
    // a station heard this second is "now", not "0 s ago" (review T66.12; the page's `ageText`)
    if a < 0.5 {
        txt().radar_ongoing.to_string()
    } else if a < 60.0 {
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

/// An offset from the DX station's frequency: `+1.4 kHz` with the decimal mark of the language, `simplex` on its own frequency (the page: `offsetText`).
pub fn offset_text(offset_hz: f64, comma: bool) -> String {
    if cw_lang::dxlisten::is_simplex(offset_hz) {
        return "simplex".to_string();
    }
    let sign = if offset_hz < 0.0 { '\u{2212}' } else { '+' };
    let khz = format!("{:.1}", offset_hz.abs() / 1000.0);
    let khz = if comma { khz.replace('.', ",") } else { khz };
    // a no-break space: the unit stays with its number
    format!("{sign}{khz}\u{a0}kHz")
}

/// The line under the measured place: `found: 3 of 4 · moving up`; empty before the first answer and when the last place is too old.
pub fn measured_line(at: &DxListenView) -> String {
    if at.recent == 0 || (at.offset_hz.is_none() && at.known > 0) {
        return String::new();
    }
    let mut s = fill(
        txt().card_dx_count,
        &[&at.known.to_string(), &at.recent.to_string()],
    );
    if let Some(t) = at.trend {
        s.push_str(" · ");
        s.push_str(match t {
            Trend::Up => txt().card_dx_up,
            Trend::Down => txt().card_dx_down,
            Trend::Steady => txt().card_dx_steady,
        });
    }
    s
}

/// What the DX card shows of the callers (FUNC3.4).
#[derive(Clone, Debug, Default)]
pub struct DxMeasured {
    /// The switch: the callers are to be read.
    pub on: bool,
    /// They can be read now (one signal, CW, the neural decoder).
    pub possible: bool,
    /// Where the station listens.
    pub at: DxListenView,
    /// Several signals are read and no callsign is typed: the place of "call now" asks for it (T67.46d).
    pub no_call: bool,
}

/// The DX card as one line for a window too narrow for the side panel (`ZL7DX · QSX UP 2 (26 s temu) · 78/h`).
pub fn dx_line(view: &DxView, at: Option<&DxListenView>, dx_call: &str, now_s: f64) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !dx_call.trim().is_empty() {
        parts.push(dx_call.trim().to_uppercase());
    }
    if let Some(l) = &view.listening {
        parts.push(format!("{} ({})", l.text, ago_text(now_s - l.t)));
    }
    if let Some(at) = at {
        let place = match (at.offset_hz, at.offset_t) {
            (Some(hz), Some(t)) => format!(
                "{} ({})",
                offset_text(hz, crate::strings::lang().decimal_comma()),
                ago_text(now_s - t)
            ),
            _ => txt().card_dx_unknown.to_string(),
        };
        parts.push(format!("{}: {place}", txt().card_dx_measured));
    }
    parts.push(format!("{}/h", rate_text(view)));
    parts.join(" · ")
}

/// The report of the DX station (T39.54): the newest exchange of the area that shows its callsign (the run station first),
/// `None` while the DX callsign is empty or no report of it was heard. Where the card shows a callsign of the list, `read` is what it
/// has read itself: the DX station may be that one too (T67.20). Same rule as the page (`cw-web`).
pub fn dx_report(
    areas: &cw_lang::qso::Areas,
    read: &[Option<String>; 2],
    dx_call: &str,
) -> Option<String> {
    let dx = dx_call.trim().to_uppercase();
    if dx.is_empty() {
        return None;
    }
    [&areas.run, &areas.caller]
        .into_iter()
        .zip(read)
        .find(|(a, read)| cw_lang::exch_card::is_station(a, read.as_deref(), &dx))
        .and_then(|(a, _)| a.exchange.as_ref())
        .and_then(|e| e.report.clone())
}

/// The DX station has finished sending after a call or at the end of a contact: "call now" shows (T67.46d).
pub fn dx_free(view: &DxView, now_s: f64) -> bool {
    view.free_since
        .is_some_and(|t| now_s >= t && now_s - t < FREE_SHOWN_S)
}

/// The words "call now" of the card and of its line.
pub fn call_now_text(theme: &Theme) -> egui::RichText {
    egui::RichText::new(format!("\u{25cf} {}", txt().card_dx_free.to_uppercase()))
        .size(12.0)
        .strong()
        .color(theme.ok)
}

/// "Call now" on the card and on its line, or in the same place the request for the callsign of the DX station (`no_call`). The place of "call now" is kept while it is dark.
pub(crate) fn show_call_now(ui: &mut egui::Ui, free: bool, no_call: bool, theme: &Theme) {
    if no_call && !free {
        let words = egui::RichText::new(txt().card_dx_enter).size(12.0);
        ui.add(egui::Label::new(words.color(theme.warn)).extend());
    } else {
        ui.add_visible(free, egui::Label::new(call_now_text(theme)).extend());
    }
}

/// The hint of a callsign for the DX field, `ZL7DX: Ustaw`: one button in the row of [`show_call_now`], so nothing under it moves (T67.45); its tip asks the
/// whole question. `true` when it was clicked.
pub(crate) fn suggest_button(ui: &mut egui::Ui, call: &str, theme: &Theme) -> bool {
    let words = format!("{call}: {}", txt().card_dx_suggest_btn);
    let r = ui
        .add(
            egui::Button::new(egui::RichText::new(words).size(12.0))
                .stroke(egui::Stroke::new(1.0, theme.warn))
                .truncate(),
        )
        .on_hover_text(fill(txt().card_dx_suggest, &[call]));
    crate::theme::focus_ring(ui, &r);
    r.clicked()
}

/// What the DX card draws and what the user did in it.
#[derive(Default)]
pub struct DxCardOut {
    /// A click on a callsign: text to copy.
    pub copied: Option<String>,
    /// The suggested callsign was accepted.
    pub accept_suggest: Option<String>,
    /// The switch of the callers was clicked: its new state.
    pub read_callers: Option<bool>,
}

/// Draws the DX card (the DX callsign field is drawn by the caller, it is a setting).
#[allow(clippy::too_many_arguments)]
pub fn show_dx(
    ui: &mut egui::Ui,
    view: &DxView,
    measured: &DxMeasured,
    now_s: f64,
    my_call: &str,
    country: &dyn Fn(&str) -> Option<String>,
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
    rst: Option<&str>,
) -> DxCardOut {
    let mut out = DxCardOut::default();
    show_dx_now(ui, view, measured, now_s, theme, &mut out);
    // the two tiles: the rate and, once it was heard, the report of the DX station (M66, T66.7; no chart, D5)
    let gap = 6.0;
    // the rate alone takes the whole width (its words fit one line); half of it beside the report
    let w = if rst.is_some() {
        ((ui.available_width() - gap) / 2.0).max(60.0)
    } else {
        ui.available_width()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let tile = |ui: &mut egui::Ui, text: String| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 64.0), egui::Sense::hover());
            ui.painter().rect_stroke(
                rect,
                egui::CornerRadius::same(8),
                egui::Stroke::new(1.0, theme.edge),
                egui::StrokeKind::Inside,
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(egui::vec2(10.0, 8.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            // a long text in a narrow panel stays in its frame (two lines fit; more is cut, the tooltip has it all)
            child.set_clip_rect(rect.shrink(1.0).intersect(ui.clip_rect()));
            child
                .add(
                    egui::Label::new(
                        egui::RichText::new(text.clone())
                            .monospace()
                            .size(13.0)
                            .strong(),
                    )
                    .wrap(),
                )
                .on_hover_text(text);
        };
        tile(ui, fill(txt().card_dx_rate, &[&rate_text(view)]));
        if let Some(r) = rst {
            tile(ui, format!("{} {r}", txt().card_rst));
        }
    });
    ui.add_space(6.0);
    dx_worked(
        ui,
        view,
        &measured.at,
        my_call,
        country,
        theme,
        clock,
        &mut out,
    );
    out
}

/// The block of what the DX station listens to in the new look (the mock-up): green and "call now" while it is free, the caption with ⓘ (what the
/// card can and cannot know, in its tooltip), the value large with its age.
fn show_dx_now(
    ui: &mut egui::Ui,
    view: &DxView,
    measured: &DxMeasured,
    now_s: f64,
    theme: &Theme,
    out: &mut DxCardOut,
) {
    let free = dx_free(view, now_s);
    // the thick edge takes its point from the margin, and "call now" has its line always: the card does not grow for those seconds (T67.46a)
    let (edge, margin) = match free {
        true => (egui::Stroke::new(2.0, theme.ok), 11),
        false => (egui::Stroke::new(1.0, theme.edge), 12),
    };
    egui::Frame::new()
        .fill(crate::theme::mix(theme.bg_panel, theme.bg_widget, 0.45))
        .stroke(edge)
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(margin))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            // the row is as high as the button of the hint, with it and without it
            ui.horizontal(|ui| {
                let Some(call) = &view.suggest else {
                    show_call_now(ui, free, measured.no_call, theme);
                    return;
                };
                let words = format!("{call}: {}", txt().card_dx_suggest_btn);
                let font = egui::FontId::proportional(12.0);
                let button = ui.fonts_mut(|f| f.layout_no_wrap(words, font, theme.text).size().x)
                    + 2.0 * ui.spacing().button_padding.x
                    + ui.spacing().item_spacing.x;
                if measured.no_call && !free {
                    // a long request gives way to the hint: the field above has its name
                    let room = (ui.available_width() - button).max(0.0);
                    let words = egui::RichText::new(txt().card_dx_enter).size(12.0);
                    ui.scope(|ui| {
                        ui.set_max_width(room);
                        ui.add(egui::Label::new(words.color(theme.warn)).truncate())
                    });
                } else if free {
                    show_call_now(ui, free, false, theme);
                }
                if suggest_button(ui, call, theme) {
                    out.accept_suggest = Some(call.clone());
                }
            });
            let qrx = view
                .listening
                .as_ref()
                .is_some_and(|l| l.text.starts_with("QRX"));
            if !qrx {
                // the caption with ⓘ: what the card can and cannot know is in its tooltip (decision 2026-12-21 after the UX review of
                // M66; T66.7 had it as a visible paragraph of four lines)
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 0.0;
                    ui.label(
                        egui::RichText::new(txt().card_dx_listen_caption.to_uppercase())
                            .size(11.0)
                            .color(theme.text_dim),
                    );
                    info_mark(ui, txt().card_dx_tip, theme);
                });
            }
            match &view.listening {
                Some(l) => {
                    let age = now_s - l.t;
                    ui.horizontal(|ui| {
                        let colour = if qrx {
                            theme.text_dim
                        } else {
                            listen_color(age, theme)
                        };
                        ui.label(
                            egui::RichText::new(&l.text)
                                .monospace()
                                .size(LISTEN_PT)
                                .strong()
                                .color(colour),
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
                    // (beside "call now" it would send the operator to the frequency of the DX station; the word that says where comes a moment later)
                    let none = egui::RichText::new(txt().card_dx_listens_none).size(14.0);
                    ui.add_visible(!free, egui::Label::new(none.color(theme.text_dim)));
                }
            }
            if measured.on && measured.possible && !qrx {
                show_measured(ui, &measured.at, now_s, theme);
            }
            ui.add_space(4.0);
            let mut on = measured.on;
            if ui
                .checkbox(&mut on, txt().card_dx_read)
                .on_hover_text(txt().dx_listen_tip)
                .changed()
            {
                out.read_callers = Some(on);
            }
            if measured.on && !measured.possible {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(txt().dx_listen_off)
                            .size(f32::from(theme.caption_pt))
                            .color(theme.text_dim),
                    )
                    .wrap(),
                );
            }
        });
    ui.add_space(6.0);
}

/// The longest line of a chip of the stations worked, points; the rest is cut with an ellipsis.
const CHIP_TEXT_PT: f32 = 260.0;
/// What the frame of a chip adds to its line: the margins and the edges.
const CHIP_FRAME_PT: f32 = 2.0 * (12.0 + 1.0);

/// The mark ⓘ beside a caption: its tooltip says what the value is. The screen reader reads the tip, not the glyph (as `aria-label` of the
/// page's ⓘ; review T66.12).
fn info_mark(ui: &mut egui::Ui, tip: &'static str, theme: &Theme) {
    let info = ui.label(
        egui::RichText::new("\u{24d8}")
            .size(12.0)
            .color(theme.text_dim),
    );
    info.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tip));
    info.on_hover_text(tip);
}

/// The measured listening place under the announced one: its caption, the offset with its age, and how sure it is.
fn show_measured(ui: &mut egui::Ui, at: &DxListenView, now_s: f64, theme: &Theme) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 0.0; // a caption, not a row of controls: the switch stays in a short window
        ui.label(
            egui::RichText::new(txt().card_dx_measured.to_uppercase())
                .size(11.0)
                .color(theme.text_dim),
        );
        info_mark(ui, txt().card_dx_measured_tip, theme);
    });
    match (at.offset_hz, at.offset_t) {
        (Some(hz), Some(t)) => {
            let age = now_s - t;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(offset_text(hz, crate::strings::lang().decimal_comma()))
                        .monospace()
                        .size(MEASURED_PT)
                        .strong()
                        // dimmed when it is old, or from before a change of the tone
                        .color(if at.moved {
                            theme.text_dim
                        } else {
                            listen_color(age, theme)
                        }),
                )
                .on_hover_text(txt().card_dx_measured_tip);
                ui.label(
                    egui::RichText::new(ago_text(age))
                        .size(f32::from(theme.caption_pt))
                        .color(theme.text_dim),
                );
            });
        }
        _ => {
            ui.label(
                egui::RichText::new(txt().card_dx_unknown)
                    .size(14.0)
                    .color(theme.text_dim),
            )
            .on_hover_text(txt().card_dx_measured_tip);
        }
    }
    let line = measured_line(at);
    if !line.is_empty() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(line)
                    .size(f32::from(theme.caption_pt))
                    .color(theme.text_dim),
            )
            .wrap(),
        )
        .on_hover_text(txt().card_dx_measured_tip);
    }
}

/// The stations worked of the DX card: chips with the time, the callsign and the country; a click copies the callsign.
#[allow(clippy::too_many_arguments)]
fn dx_worked(
    ui: &mut egui::Ui,
    view: &DxView,
    at: &DxListenView,
    my_call: &str,
    country: &dyn Fn(&str) -> Option<String>,
    theme: &Theme,
    clock: &dyn Fn(f64) -> String,
    out: &mut DxCardOut,
) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(txt().card_dx_worked)
            .size(13.0)
            .strong(),
    );
    let mine = my_call.trim().to_uppercase();
    if view.worked.is_empty() {
        ui.weak(txt().none);
    }
    // a worked station whose callsign is still too unknown to show is left out of the list (T23.6, T39.49)
    ui.horizontal_wrapped(|ui| {
        for w in view
            .worked
            .iter()
            .rev()
            .filter(|w| crate::callpanel::display_worthy(&w.call))
        {
            let is_mine = !mine.is_empty() && w.call == mine;
            // where the station called, before the country, which may be cut
            let place = at
                .links
                .iter()
                .find(|l| l.call == w.call && l.t == w.t)
                .and_then(|l| l.offset_hz)
                .map(|hz| {
                    format!(
                        "{}  ",
                        offset_text(hz, crate::strings::lang().decimal_comma())
                    )
                })
                .unwrap_or_default();
            let line = format!(
                "{}  {}  {place}{}",
                clock(w.t),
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
            // a chip: the line in a frame, a click copies the callsign
            // a chip that does not fit in the rest of the row begins the next one: squeezed into a rest narrower than its frame it ran past the
            // edge and made the panel wider
            let galley = egui::WidgetText::from(text.clone()).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            );
            let row = ui.max_rect().width();
            let text_w = galley
                .size()
                .x
                .ceil()
                .min(CHIP_TEXT_PT)
                .min(row - CHIP_FRAME_PT)
                .max(0.0);
            if text_w + CHIP_FRAME_PT > ui.available_size_before_wrap().x {
                ui.end_row();
            }
            let r = egui::Frame::new()
                .stroke(egui::Stroke::new(1.0, theme.edge))
                .corner_radius(egui::CornerRadius::same(16))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_max_width(text_w);
                    ui.add(egui::Label::new(text).truncate().sense(egui::Sense::CLICK))
                })
                .inner;
            let tip = format!("{full}\n{}", txt().card_copy_tip);
            if r.on_hover_text(tip).clicked() {
                out.copied = Some(w.call.clone());
            }
        }
    });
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
    // in the narrowest side panel two long translations take two rows
    ui.horizontal_wrapped(|ui| {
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
    /// "Call now" shows after the text (T67.46d); its place is kept while it does not.
    pub free: bool,
    /// The callsign of the DX station is asked for in the same place, as on the card.
    pub no_call: bool,
    /// A callsign the card offers as the DX station (a button "Ustaw" follows the line).
    pub suggest: Option<String>,
}

impl DxLine {
    /// Whether "call now" or the request for the callsign (and the place of the first while it is dark) stands in the line. Beside the button of a proposed
    /// callsign only a lit "call now" does: the button says all that the request does, and with both a narrow screen has a second row.
    pub(crate) fn has_words(&self) -> bool {
        self.free || self.suggest.is_none()
    }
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
        self.exchange_card_of(channel).1
    }

    /// The callsign of the caller on the exchange card and where it comes from.
    pub(crate) fn caller_on_card(&self) -> (Option<String>, Origin) {
        let (card, areas) = self.exchange_card_of(None);
        let [_, [first, ..]] = self.state.exch.unjudged(card, &areas);
        let [_, read] = self.state.exch.read_on(card, &areas);
        (areas.caller.call, Origin::of(read, first))
    }

    /// The callsigns of the list on the card of [`CwApp::exchange_areas_of`] (T67.20).
    pub(crate) fn listed_of(&self, channel: Option<u32>) -> crate::listed::Listed {
        let (card, areas) = self.exchange_card_of(channel);
        cw_lang::exch_card::listed_calls(&areas, &self.state.exch.read_on(card, &areas))
    }

    /// The caller's number of the card of `channel` in a one-line form, when it was read once ([`once_in_line`]).
    pub(crate) fn once_of(&self, channel: Option<u32>) -> Option<(String, usize)> {
        let (_, areas) = self.exchange_card_of(channel);
        once_in_line(&areas.caller, self.state.exch.format())
    }

    /// The stations of `rows` for which the exchange card shows a callsign of the list, by their channel. With a card for every channel a station has its own.
    pub(crate) fn listed_stations(
        &self,
        rows: &[cw_lang::radar::RadarRow],
        cards: &[cw_lang::qso::ChannelCard],
    ) -> crate::next_ui::ListedStations {
        let exch = &self.state.exch;
        let one = cards.is_empty().then(|| self.listed_of(None));
        let of = |r: &cw_lang::radar::RadarRow| {
            let own = || {
                let at = exch.resolve(r.channel);
                let c = cards.iter().find(|c| c.channel == at)?;
                Some(self.listed_on(c))
            };
            let listed = one.clone().or_else(own)?;
            let call = &r.call.as_ref()?.text;
            let l = cw_lang::exch_card::listed_instead(&listed, call)?;
            Some((r.channel, l.clone()))
        };
        rows.iter().filter_map(of).collect()
    }

    /// The callsigns of the list on the card `c` of a channel.
    fn listed_on(&self, c: &cw_lang::qso::ChannelCard) -> crate::listed::Listed {
        let read = self.state.exch.read_on(Some(c.channel), &c.areas);
        cw_lang::exch_card::listed_calls(&c.areas, &read)
    }

    /// The card of [`CwApp::exchange_areas_of`] (`None`: the one card of all channels) and its areas.
    fn exchange_card_of(&self, channel: Option<u32>) -> (Option<u32>, cw_lang::qso::Areas) {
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
            Some(c) => (Some(c.channel), c.areas),
            None => (None, self.state.exch.areas(zones)),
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
        .then_some(self.cty.as_deref())
        .flatten()
    }

    /// Clock text of a stream time: UTC when the anchor is known, else minutes:seconds.
    pub(crate) fn clock_text(&self, t_s: f64) -> String {
        clock_for(self.utc_anchor.as_ref(), t_s)
    }

    /// The notes card in the side panel.
    fn notes_side(&mut self, ui: &mut egui::Ui) {
        let my = self.extra.my_call.trim().to_uppercase();
        self.state.notes.set_my_call((!my.is_empty()).then_some(my));
        let view = self.state.notes.view();
        let clock = self.utc_anchor.clone();
        let now_clock = self.clock_text(self.state.stream_time_s);
        let mut out = NotesOut::default();
        let mut goto = None;
        let line_stroke = splitter_line_stroke(ui, &self.theme);
        let bg = self.theme.bg_panel;
        let mut films = self.replay.link();
        let side = egui::Panel::right(side_panel_id(&self.extra.side_card))
            .frame(crate::theme::side_frame(ui.style()))
            .resizable(true)
            .default_size(self.extra.side_px)
            .size_range(crate::settings::SIDE_PX_MIN..=crate::settings::SIDE_PX_MAX)
            .show(ui, |ui| {
                ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
                apply_side_scroll_style(ui);
                let scroll = side_scroll(ui, |ui| {
                    out = show_notes(
                        ui,
                        &view,
                        self.state.notes.history(),
                        &self.theme,
                        &|t| clock_for(clock.as_ref(), t),
                        &now_clock,
                    );
                    // the history of the alarms has its own place below the card, as on the page
                    goto = crate::alert_ui::alert_history(
                        ui,
                        &self.state.alert,
                        &self.theme,
                        false,
                        &mut films,
                    );
                });
                crate::theme::paint_scroll_fade(ui, &scroll, bg);
            });
        ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
        self.remember_side_width(ui.ctx(), side.response.rect.width());
        if films.clicked {
            let ctx = ui.ctx().clone();
            self.open_replay(&ctx, None);
        }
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

    /// The DX station of the DX area for the waterfall (M66, T66.7): `DX` before its label and, while it is free to call, a heavy line in the
    /// colour of "ok". A step of every frame before the waterfall is drawn ([`CwApp::drain_events`]), not a part of the DX card, which is drawn
    /// after the waterfall and not at all in a narrow window. Only a sure callsign equal to the one set counts, and without labels there is no
    /// mark, as on the page.
    pub(crate) fn mark_dx_station(&mut self) {
        let call = self.extra.dx_call.trim().to_uppercase();
        if self.extra.workspace_kind() != crate::workspace::Workspace::Dx
            || call.is_empty()
            || self.wf_label_level() == cw_lang::wf_label::LabelLevel::Off
        {
            // in the Contest area the stations are the Radar's, which a narrow window does not write again
            self.wf_stations.retain(|s| s.dx.is_none());
            return;
        }
        let now = self.state.sound_now_s();
        let free = dx_free(&self.dx_seen(now), now);
        self.wf_stations = self
            .channel_call_labels()
            .into_iter()
            .filter(|(_, label)| is_dx_label(label, &call))
            .map(|(channel, label)| crate::waterfall_ui::WfStation {
                channel,
                call: Some(label),
                dx: Some(free),
                ..Default::default()
            })
            .collect();
    }

    /// What the DX card knows at `now`, its times as if the receiver had never been away: `now` less one of them is its age by the clock.
    fn dx_seen(&self, now: f64) -> DxView {
        let ages = self.ages();
        let mut view = self.state.dx.view(now);
        if let Some(l) = &mut view.listening {
            l.t = ages.as_if(l.t, now);
        }
        view.free_since = view.free_since.map(|t| ages.as_if(t, now));
        view
    }

    /// Where the DX station listens, with the time of the newest place as in [`CwApp::dx_seen`].
    pub(crate) fn dx_places_seen(&self, now: f64) -> DxListenView {
        let mut view = self.state.dx_listen.view(now);
        view.offset_t = view.offset_t.map(|t| self.ages().as_if(t, now));
        view
    }

    /// The DX card in the side panel.
    fn dx_side(&mut self, ui: &mut egui::Ui) {
        let call = self.extra.dx_call.trim().to_uppercase();
        self.state
            .dx
            .set_dx_call((!call.is_empty()).then(|| call.clone()));
        let now = self.state.sound_now_s();
        let unjudged = self.state.dx.view(now);
        let unjudged = self.state.dx_unjudged(&unjudged);
        let view = self.dx_seen(now);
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
        let clock = self.utc_anchor.clone();
        let areas = self.state.exch.areas(self.zone_table());
        let read = self.state.exch.read_on(None, &areas);
        let rst = dx_report(&areas, &read, &self.extra.dx_call);
        let measured = DxMeasured {
            on: self.extra.dx_listen,
            possible: self.pileup_possible(),
            at: self.dx_places_seen(now),
            no_call: self.dx_call_wanted(),
        };
        let mut out = DxCardOut::default();
        let mut set_call = false;
        let mut goto = None;
        // the DX area has no Radar card
        let line_stroke = splitter_line_stroke(ui, &self.theme);
        let bg = self.theme.bg_panel;
        let mut films = self.replay.link();
        let side = egui::Panel::right(side_panel_id(&self.extra.side_card))
            .frame(crate::theme::side_frame(ui.style()))
            .resizable(true)
            .default_size(self.extra.side_px)
            .size_range(crate::settings::SIDE_PX_MIN..=crate::settings::SIDE_PX_MAX)
            .show(ui, |ui| {
                ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
                apply_side_scroll_style(ui);
                let scroll = side_scroll(ui, |ui| {
                    let theme = &self.theme;
                    let dx_call = &mut self.extra.dx_call;
                    let my_call = &self.extra.my_call;
                    out = crate::card_kit::card_frame(theme)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let head = ui
                                .label(
                                    egui::RichText::new(txt().card_dx)
                                        .strong()
                                        .size(crate::theme::CARD_HEADING_PT),
                                )
                                .on_hover_text(txt().card_dx_tip);
                            films.button_at(ui, head.rect);
                            if unjudged {
                                dx_first_mark(ui, theme, head.rect, films.room(ui));
                            }
                            // the callsign field large, in the callsign colour, as the mock-up
                            ui.label(
                                egui::RichText::new(txt().card_dx_call)
                                    .size(f32::from(theme.caption_pt))
                                    .color(theme.text_dim),
                            );
                            let r = ui.add(
                                egui::TextEdit::singleline(dx_call)
                                    .desired_width(f32::INFINITY)
                                    .min_size(egui::vec2(0.0, crate::theme::TOUCH_MIN))
                                    .align(egui::Align2::LEFT_CENTER)
                                    .font(egui::FontId::monospace(20.0))
                                    .text_color(theme.call),
                            );
                            set_call = r.lost_focus();
                            ui.add_space(6.0);
                            show_dx(
                                ui,
                                &view,
                                &measured,
                                now,
                                my_call,
                                &country,
                                theme,
                                &|t| clock_for(clock.as_ref(), t),
                                rst.as_deref(),
                            )
                        })
                        .inner;
                    goto = crate::alert_ui::alert_history(
                        ui,
                        &self.state.alert,
                        &self.theme,
                        false,
                        &mut films,
                    );
                });
                crate::theme::paint_scroll_fade(ui, &scroll, bg);
            });
        self.remember_side_width(ui.ctx(), side.response.rect.width());
        if films.clicked {
            let ctx = ui.ctx().clone();
            self.open_replay(&ctx, None);
        }
        if goto.is_some() {
            self.alert_goto = goto;
        }
        if let Some(on) = out.read_callers {
            self.change(crate::settings_ui::Setting::DxListen(on));
        }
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

    /// The rows of the Radar now, with their ages by the clock.
    pub(crate) fn radar_rows(&self) -> Vec<cw_lang::radar::RadarRow> {
        let ages = self.ages();
        let (now, running) = (self.state.stream_time_s, self.worker.is_some());
        (self.state.radar).rows_aged(now, running, &|t, now| ages.more(t, now))
    }

    /// What the Radar card is drawn from this frame, with the scores and the queue of Smart S&P (M50, T50.3, T50.4) and the forecast (T50.5).
    /// Nothing of it goes to the decoder, the log or the radio. Empty (`on` false) outside the Contest area.
    pub(crate) fn radar_frame(&mut self) -> RadarFrame {
        let on = self.state.radar_on;
        let mut rows = if on { self.radar_rows() } else { Vec::new() };
        // one source of the certainty of a callsign: a station on an exchange card is as sure as the card shows it (decision after the review
        // T66.12; the page's `Cards::card_certainty`)
        if !rows.is_empty() {
            let cards = self.state.exch.cards_as_heard(self.zone_table());
            let cards: Vec<&cw_lang::qso::Areas> = cards.iter().collect();
            cw_lang::exch_card::card_certainty(&mut rows, &cards);
        }
        self.note_heard(&rows);
        // the queue has the stations of the SDR in the background too; the Radar and the waterfall stay with what the radio hears (FUNC2.12)
        let mut queue_rows = rows.clone();
        if on {
            self.ears_clock(&rows);
            queue_rows.extend(self.ears_rows(&rows));
        }
        self.state.sap.set_profile(self.extra.sap_profile());
        self.state.sap.set_own_call(&self.extra.my_call);
        let worked = self.worked_rows(&queue_rows);
        let sap = self.state.sap.update_with(
            self.state.stream_time_s,
            self.state.radar.epoch(),
            &queue_rows,
            &|r| worked.contains(&r.channel),
        );
        self.note_next(&queue_rows);
        // the card opens with the first station and stays open to the end of the session: what stands under it moves once and no more. A connected
        // radio has its lines and its two buttons there, which keep their place
        self.next_open = on
            && (self.rig_connected()
                || crate::next_ui::has_stations(&sap)
                || self.next_open && self.worker.is_some());
        self.state.radar.set_forecast(self.extra.radar_forecast);
        let (ages, now) = (self.ages(), self.state.stream_time_s);
        let forecasts = (self.state.radar).forecast_aged(now, &|t, now| ages.more(t, now));
        // the stations for the labels of the waterfall (M66, T66.4)
        self.wf_stations = rows
            .iter()
            .map(|r| {
                let sc = sap.scores.iter().find(|s| s.channel == r.channel);
                crate::waterfall_ui::WfStation {
                    channel: r.channel,
                    call: r.call.as_ref().map(|c| {
                        if c.uncertain {
                            format!("{}?", c.text)
                        } else {
                            c.text.clone()
                        }
                    }),
                    left_s: sc.and_then(|s| s.window_left_s),
                    group: sc.filter(|s| s.outside.is_none()).map(|s| s.group),
                    role: None,
                    dx: None,
                    worked: worked.contains(&r.channel),
                }
            })
            .collect();
        for r in &mut rows {
            r.freq_hz = self.named_hz(r); // from here on they are only drawn, on the card of the Radar
        }
        RadarFrame {
            on,
            rows,
            queue_rows,
            sap,
            forecasts,
            rtty: self.effective_rtty().is_some(),
            listening: self.worker.is_some(),
            starts: self.start_words(),
            window_hz: {
                let view = self.shown_view();
                Some((view.hz_at(0.0), view.hz_at(1.0)))
            },
            reveal: false,
            next_open: self.next_open,
        }
    }

    /// Takes over what the Radar card changed: the folds, the preferences, the forecast switch and an action of the queue, whose key is the
    /// epoch of the view this frame drew (T50.4).
    pub(crate) fn apply_radar_out(&mut self, out: crate::radar_ui::RadarOut, epoch: u32) {
        if let Some(focus) = out.focus {
            self.radar_focus = focus;
        }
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
        let now = self.state.sound_now_s();
        let view = self.dx_seen(now);
        Some(DxLine {
            text: dx_line(
                &view,
                (self.pileup_wanted() && self.pileup_possible())
                    .then(|| self.dx_places_seen(now))
                    .as_ref(),
                &call,
                now,
            ),
            free: dx_free(&view, now),
            no_call: self.dx_call_wanted(),
            suggest: view.suggest.clone(),
        })
    }

    /// The field of the DX callsign is empty in CW: among several signals nobody knows which of them is the DX station, and with one "call now" stays dark
    /// after `CQ ZL7DX ZL7DX UP` and `TU ZL7DX UP` (T67.50: the card says why).
    fn dx_call_wanted(&self) -> bool {
        !self.extra.rtty_enabled && self.extra.dx_call.trim().is_empty()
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
        if shown && !self.band_shown() {
            crate::settings::clamp_side_px(self.extra.side_px)
        } else {
            0.0
        }
    }

    /// The cards of the channels as the list shows them: the age of a closed one counts from its last letter, with the time the receiver was away.
    pub(crate) fn channel_cards_now(&self) -> Vec<cw_lang::qso::ChannelCard> {
        let mut cards = self.state.exch.channel_cards(self.zone_table());
        let (ages, now) = (self.ages(), self.state.stream_time_s);
        for age in cards.iter_mut().filter_map(|c| c.closed_for.as_mut()) {
            *age += ages.more(now - *age, now);
        }
        cards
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
        let cards = self.channel_cards_now();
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
        let mut radar = self.radar_frame();
        // a folded card has no list: the request waits until it is open again
        if !self.extra.radar_collapsed {
            radar.reveal = std::mem::take(&mut self.radar_reveal);
        }
        let mut radar_out = crate::radar_ui::RadarOut::default();
        // M66 (T66.6): the chips of the two stations (a station of the queue is chosen in the Radar), the supposed end and the roles on the waterfall
        let first = self.state.first_marks(&areas, selected);
        let unjudged = self.state.exch.unjudged(selected, &areas);
        let read = self.state.exch.read_on(selected, &areas);
        let card_extra = {
            let chip = |a: &cw_lang::qso::Area, read: &Option<String>| {
                radar
                    .rows
                    .iter()
                    .find(|r| {
                        r.call.as_ref().is_some_and(|c| {
                            let station = cw_lang::exch_card::is_station;
                            !c.uncertain && station(a, read.as_deref(), &c.text)
                        })
                    })
                    .map(|r| r.channel)
                    .filter(|ch| radar.sap.queue.tag(*ch).is_some())
            };
            let ending = cw_lang::exch_card::ending_channel(&radar.rows, &areas, &read);
            let end_note = ending.map(|ch| {
                let fc = radar
                    .forecasts
                    .iter()
                    .find(|f| f.channel == ch && self.extra.radar_forecast);
                match fc {
                    Some(f) => format!(
                        "{} · {}",
                        txt().radar_phase_closing,
                        crate::radar_ui::forecast_text(f)
                    ),
                    None => txt().radar_phase_closing.to_string(),
                }
            });
            CardExtra {
                chips: [chip(&areas.run, &read[0]), chip(&areas.caller, &read[1])],
                end_note,
                // a low window: each area in one line, so that the map and the list of the Radar under the card stay in view (T66.9)
                compact: low_side(ui.ctx().content_rect().height()),
                // the steps and the previous exchanges folded while the Radar has stations
                fold: (!radar.rows.is_empty()).then_some(self.exchange_more_open),
                collapsed: self.extra.exchange_collapsed,
                worked: [&areas.run, &areas.caller].map(|a| {
                    let call = a.call.as_deref().unwrap_or("?");
                    self.worked_at(call, self.mode_kind()).map(Self::worked_tip)
                }),
                logged: self.logged_note(),
                first,
                unjudged,
                read: read.clone(),
            }
        };
        for st in &mut self.wf_stations {
            st.role = st.call.as_deref().and_then(|c| {
                let unsure = c.ends_with('?');
                cw_lang::exch_card::role_of(&areas, &read, c.trim_end_matches('?'), unsure)
            });
        }
        let listed_stations = self.listed_stations(&radar.queue_rows, &cards);
        let listed_lines: Vec<_> = cards.iter().map(|c| self.listed_on(c)).collect();
        let mut next_out = None;
        let contest_hint = self.rtty_contest_hint();
        let line_stroke = splitter_line_stroke(ui, &self.theme);
        let bg = self.theme.bg_panel;
        let mut films = self.replay.link();
        let side = egui::Panel::right(side_panel_id(&self.extra.side_card))
            .frame(crate::theme::side_frame(ui.style()))
            .resizable(true)
            .default_size(self.extra.side_px)
            .size_range(crate::settings::SIDE_PX_MIN..=crate::settings::SIDE_PX_MAX)
            .show(ui, |ui| {
                ui.style_mut().visuals.widgets.noninteractive.bg_stroke = line_stroke;
                apply_side_scroll_style(ui);
                let scroll = side_scroll(ui, |ui| {
                    if radar.on {
                        let here = self.here_line();
                        let freq = |r: &cw_lang::radar::RadarRow| self.station_place(r);
                        next_out = show_queue_strip(
                            ui,
                            &radar.queue_rows,
                            &radar.sap,
                            here.as_ref(),
                            &freq,
                            &listed_stations,
                            radar.next_open,
                            &self.theme,
                        );
                        self.queue_shown = true;
                        self.home_shown = here.as_ref().is_some_and(|h| h.home.is_some());
                        ui.add_space(6.0);
                    }
                    out = crate::card_kit::card_frame(&self.theme)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            // the list of the cards of the channels inside the card, under its heading, as the page (review T66.12)
                            show_exchange_in(
                                ui,
                                &areas,
                                exchange_hint(&self.extra.my_call, self.extra.listen_only),
                                &previous,
                                &format,
                                &self.theme,
                                &|t| self.clock_text(t),
                                swap,
                                &card_extra,
                                &mut |ui| {
                                    picked = show_channel_list(
                                        ui,
                                        &cards,
                                        &listed_lines,
                                        selected,
                                        follow,
                                        &format,
                                        &self.theme,
                                    );
                                },
                            )
                        })
                        .inner;
                    // RTTY without a chosen contest: the card says where the contest is chosen (T50.10, P7)
                    if let Some(h) = contest_hint {
                        ui.label(
                            egui::RichText::new(h)
                                .size(f32::from(self.theme.caption_pt))
                                .color(self.theme.text_dim),
                        );
                    }
                    // the Radar card under the exchange card in every window
                    if radar.on {
                        ui.add_space(6.0);
                        radar_out = show_radar_frame(ui, &radar, &self.extra, &self.theme);
                    }
                    goto = crate::alert_ui::alert_history(
                        ui,
                        &self.state.alert,
                        &self.theme,
                        false,
                        &mut films,
                    );
                });
                crate::theme::paint_scroll_fade(ui, &scroll, bg);
            });
        self.remember_side_width(ui.ctx(), side.response.rect.width());
        if films.clicked {
            let ctx = ui.ctx().clone();
            self.open_replay(&ctx, None);
        }
        if goto.is_some() {
            self.alert_goto = goto;
        }
        match next_out {
            Some(crate::next_ui::NextOut::Act(kind, ch)) => radar_out.act = Some((kind, ch)),
            Some(crate::next_ui::NextOut::Tune) => {
                let q = &radar.sap.queue;
                self.tune_clicked = q
                    .next_station()
                    .map(|c| (q.epoch, c, std::time::Instant::now()));
                ui.ctx().request_repaint();
            }
            Some(crate::next_ui::NextOut::Back) => {
                self.home_clicked = self.home.map(|h| (h.hz, std::time::Instant::now()));
                ui.ctx().request_repaint();
            }
            None => {}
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
        if out.more {
            self.exchange_more_open = !self.exchange_more_open;
        }
        if out.fold {
            // kept in the settings as the Radar's fold (saved with them)
            self.extra.exchange_collapsed = !self.extra.exchange_collapsed;
        }
        if let Some(ch) = out.select {
            self.sap_act(
                cw_lang::sap::ActionKind::Select,
                Some(ch),
                radar.sap.queue.epoch,
            );
        }
        if out.focus_call {
            // the field of the own callsign in the bar takes the focus (the same state a click on the callsign sets)
            self.my_call_edit = Some(self.extra.my_call.trim().to_uppercase());
            self.my_call_fresh = true;
        }
        if let Some((text, origin)) = out.copied {
            self.copied = Some((copied_note(&text, &origin), std::time::Instant::now()));
            ui.ctx().copy_text(text);
        }
    }
}

/// Whether the label of a channel names the DX station `call` (M66, T66.7): the label of the card is the bare callsign or, for the station that
/// calls CQ, `CQ` and the callsign (the page's `who.replace(/^CQ /, '')`).
pub(crate) fn is_dx_label(label: &str, call: &str) -> bool {
    !call.is_empty() && label.strip_prefix("CQ ").unwrap_or(label) == call
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_dx_label_is_found_bare_or_after_cq() {
        assert!(super::is_dx_label("ZL7DX", "ZL7DX"));
        assert!(super::is_dx_label("CQ ZL7DX", "ZL7DX"));
        assert!(
            !super::is_dx_label("ZL7DX?", "ZL7DX"),
            "an unsure callsign is no DX station"
        );
        assert!(!super::is_dx_label("CQ ZL7DXA", "ZL7DX"));
        assert!(!super::is_dx_label("", ""));
    }

    #[test]
    fn t574_a_window_up_to_800_points_high_has_the_low_side_panel() {
        // the three laptop sizes of the task and the limit itself; the page has the same one (`max-height: 800px`)
        for h in [768.0, 720.0, 600.0, 800.0] {
            assert!(low_side(h), "{h}");
        }
        for h in [800.5, 900.0, 1080.0] {
            assert!(!low_side(h), "{h}");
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
    fn the_measured_place_in_words() {
        assert_eq!(offset_text(1449.0, true), "+1,4\u{a0}kHz");
        assert_eq!(offset_text(-620.0, false), "\u{2212}0.6\u{a0}kHz");
        assert_eq!(offset_text(-100.0, true), "simplex");
        let mut at = DxListenView::default();
        assert_eq!(measured_line(&at), "", "no answer yet");
        (at.recent, at.known) = (2, 0);
        assert_eq!(measured_line(&at), "odczytane: 0 z 2");
        (at.recent, at.known, at.offset_hz) = (4, 3, Some(1400.0));
        at.trend = Some(Trend::Up);
        assert_eq!(measured_line(&at), "odczytane: 3 z 4 · idzie w górę");
        // the last place is too old to be shown: its count would contradict "not known"
        at.offset_hz = None;
        assert_eq!(measured_line(&at), "");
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
        assert_eq!(ago_text(0.2), "teraz");
        assert_eq!(ago_text(0.6), "1 s temu");
        assert_eq!(ago_text(125.0), "2 min temu");
        let v = DxView {
            free_since: Some(10.0),
            ..DxView::default()
        };
        // FREE_SHOWN_S is 4 s (T39.48): still shown 2.5 s after the end of the transmission, gone after 4.5 s, not shown before it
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
        let none = [None, None];
        assert_eq!(
            dx_report(&areas, &none, " dl1abc "),
            Some("599".to_string())
        );
        assert_eq!(dx_report(&areas, &none, ""), None, "no DX callsign");
        assert_eq!(dx_report(&areas, &none, "SP9XYZ"), None, "another station");
        // T67.20: the card has read SP9XYZ and shows the callsign of the list
        let read = [None, Some("SP9XYZ".to_string())];
        for dx in ["SP9XYZ", "DL1ABC"] {
            assert_eq!(dx_report(&areas, &read, dx), Some("599".to_string()));
        }
        assert_eq!(
            dx_report(&areas, &none, "CQ1ABC"),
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
    /// M66, T66.6: the card draws with the chips, the supposed end and the states of the fields in every combination, a clean frame asks for nothing,
    /// and the card is as high with the extras as without them (nothing moves when a chip or the end note comes).
    #[test]
    fn the_new_exchange_card_draws_with_and_without_the_extras_and_keeps_its_height() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let areas = cw_lang::qso::Areas {
            run: cw_lang::qso::Area {
                call: Some("DL1ABC".into()),
                to: None,
                exchange: None,
            },
            caller: cw_lang::qso::Area {
                call: Some("?".into()),
                to: Some("DL1ABC".into()),
                exchange: None,
            },
        };
        let mut heights = Vec::new();
        for extra in [
            CardExtra::default(),
            CardExtra {
                chips: [Some(1), None],
                end_note: Some("probable end".into()),
                compact: false,
                fold: None,
                worked: [Some("worked".into()), None],
                logged: Some(LoggedNote {
                    texts: vec!["\u{2713} DL1ABC \u{b7} second opinion: DL1ABK".into()],
                    tip: "worked".into(),
                    doubt: true,
                }),
                collapsed: false,
                first: [first_marks(), AreaFirst::default()],
                unjudged: [[true; 4], [false; 4]],
                read: [None, Some("DL1AXC".into())],
            },
        ] {
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let top = ui.cursor().top();
                let o = show_exchange_with(
                    ui,
                    &areas,
                    None,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                    &extra,
                );
                assert_eq!(o.select, None, "no click, no choice");
                h = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            heights.push(h);
        }
        // (T66.15: one look; the first pair of heights was the old look's, the pair left is the new one)
        assert!(
            (heights[0] - heights[1]).abs() < 1.0,
            "the areas move: {heights:?}"
        );
    }

    /// The marks of an area whose callsign and field only the second opinion read (T67.16).
    fn first_marks() -> AreaFirst {
        let first = |text: &str| First {
            text: text.into(),
            second: true,
        };
        AreaFirst {
            call: Some(first("DL1AB")),
            field: Some(first("1U")),
            ..AreaFirst::default()
        }
    }

    /// An area with a callsign, a report and a zone that are sure and fit.
    fn sure_area() -> cw_lang::qso::Area {
        cw_lang::qso::Area {
            call: Some("DL1ABC".into()),
            to: None,
            exchange: Some(ExchangeView {
                field: Some("14".into()),
                field_alts: Vec::new(),
                zone_ok: None,
                ..view()
            }),
        }
    }

    /// T67.16: a value that only the second opinion read says so, and what was read in its place first; the name of its button too. A value that is not
    /// shown has no mark.
    #[test]
    fn t6716_a_value_of_the_second_opinion_tells_what_was_read_first() {
        let area = sure_area();
        let mut marks = first_marks();
        marks.report = Some(First {
            text: String::new(),
            second: false,
        });
        let f = area_fields(&area, &marks, &ExchangeFormat::RstZone);
        let copy = txt().card_copy_tip;
        assert_eq!(f[0].tip(), format!("druga opinia\nsurowo: DL1AB\n{copy}"));
        assert_eq!(
            f[0].button_name(),
            "ZNAK: DL1ABC, druga opinia, surowo: DL1AB"
        );
        // the context read it where the network had nothing
        assert_eq!(f[1].tip(), format!("surowo: nic\n{copy}"));
        assert_eq!(f[2].tip(), format!("druga opinia\nsurowo: 1U\n{copy}"));
        // the zone check keeps its words
        let mut wrong = f[2].clone();
        wrong.warn_note = Some(("15 ≠ DL1ABC".into(), String::new()));
        assert_eq!(wrong.tip(), "druga opinia\nsurowo: 1U\n15 ≠ DL1ABC");
        let plain = area_fields(&area, &AreaFirst::default(), &ExchangeFormat::RstZone);
        assert_eq!(
            (plain[0].tip(), plain[0].button_name().as_str()),
            (copy.into(), "ZNAK: DL1ABC")
        );
        assert_eq!(plain[0].to_copy(), Some(("DL1ABC".into(), Origin::Read)));
        // the first reading, not judged yet
        let mut early = plain[0].clone();
        early.unjudged = true;
        let tip = format!("pierwszy odczyt; druga opinia za chwilę\n{copy}");
        assert_eq!(early.tip(), tip);
        assert_eq!(early.button_name(), "ZNAK: DL1ABC, pierwszy odczyt");
        assert_eq!(early.to_copy(), Some(("DL1ABC".into(), Origin::First)));
        early.copy.clear();
        assert_eq!(early.to_copy(), None);
        let note = |o: Origin| fill(txt().copied_call, &[&copied_note("DL1ABC", &o)]);
        assert_eq!(note(Origin::First), "skopiowano DL1ABC (pierwszy odczyt)");
        assert_eq!(note(Origin::Read), "skopiowano DL1ABC");
        assert_eq!(
            note(Origin::List("DL1ABD".into())),
            "skopiowano DL1ABC (słyszany wcześniej; karta odczytała DL1ABD)"
        );
        for call in [None, Some("?".to_string())] {
            let area = cw_lang::qso::Area {
                call,
                ..Default::default()
            };
            let f = area_fields(&area, &first_marks(), &ExchangeFormat::RstZone);
            assert!(f.iter().all(|f| f.first.is_none()), "{f:?}");
        }
    }

    /// T67.16 (RU-15): in both forms of the card the marked values are underlined and what was read first is struck through beside them; no value moves and
    /// the card is as high as without the marks. Without room nothing is drawn beside a value.
    #[test]
    fn t6716_the_first_readings_stand_beside_the_values_and_move_nothing() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let areas = cw_lang::qso::Areas {
            run: sure_area(),
            caller: Default::default(),
        };
        // the height of the card, and its texts: where, what, underlined, struck through
        type Drawn = (f32, Vec<(egui::Pos2, String, bool, bool)>);
        let draw = |compact: bool, width: f32, marks: AreaFirst| -> Drawn {
            let extra = CardExtra {
                compact,
                first: [marks, AreaFirst::default()],
                ..CardExtra::default()
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(width);
                let top = ui.cursor().top();
                show_exchange_with(
                    ui,
                    &areas,
                    None,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                    &extra,
                );
                h = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            let texts = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => {
                    let format = &t.galley.job.sections.first()?.format;
                    Some((
                        t.pos,
                        t.galley.text().to_string(),
                        format.underline.width > 1.0,
                        format.strikethrough.width > 0.0,
                    ))
                }
                _ => None,
            });
            (h, texts.collect())
        };
        for compact in [false, true] {
            let (h, plain) = draw(compact, 300.0, AreaFirst::default());
            let (h1, shown) = draw(compact, 300.0, first_marks());
            assert!((h - h1).abs() < 0.01, "{compact}: {h} and {h1}");
            let (first, rest): (Vec<_>, Vec<_>) = shown.into_iter().partition(|t| t.3);
            let words: Vec<&str> = first.iter().map(|t| t.1.as_str()).collect();
            // in the one line the number first, which nobody can guess
            let expected = if compact {
                ["1U", "DL1AB"]
            } else {
                ["DL1AB", "1U"]
            };
            assert_eq!(words, expected, "{compact}");
            // the rest is where it was; the callsign is underlined, and in the one line the zone (the line under it in its tile is not of the text)
            assert_eq!(plain.len(), rest.len());
            for (a, b) in plain.iter().zip(&rest) {
                assert!((a.0 - b.0).length() < 0.01 && a.1 == b.1, "{a:?} and {b:?}");
            }
            let lines: Vec<&str> = rest.iter().filter(|t| t.2).map(|t| t.1.as_str()).collect();
            let expected: &[&str] = if compact {
                &["DL1ABC", "14"]
            } else {
                &["DL1ABC"]
            };
            assert_eq!(lines, expected, "{compact}");
            assert!(plain.iter().all(|t| !t.2 && !t.3));
            // beside the values: at the end of the one line, right of the callsign and inside the tile
            let of = |word: &str| rest.iter().find(|t| t.1 == word).unwrap().0;
            let (call, zone) = (of("DL1ABC"), of("14"));
            if compact {
                assert!(first[0].0.x > zone.x && first[1].0.x > first[0].0.x);
            } else {
                assert!(first[0].0.x > call.x && first[0].0.y < zone.y);
                assert!(first[1].0.x > zone.x && first[1].0.y > zone.y);
            }
            // no room: the marks stay, the first readings are left to the tooltip
            let (_, narrow) = draw(compact, 185.0, first_marks());
            let cut: Vec<_> = narrow.iter().filter(|t| t.3).collect();
            assert!(compact == cut.is_empty(), "{compact}: {cut:?}");
        }
        // a little room in the one line: the callsign is there whole or not at all
        let mut seen = Vec::new();
        for width in 185..300 {
            let (_, texts) = draw(true, width as f32, first_marks());
            let words: Vec<String> = texts.into_iter().filter(|t| t.3).map(|t| t.1).collect();
            if seen.last() != Some(&words) {
                seen.push(words);
            }
        }
        let steps: [&[&str]; 3] = [&[], &["1U"], &["1U", "DL1AB"]];
        assert_eq!(seen, steps);
    }

    /// T67.20: a callsign of the list says what the card itself has read, in its tooltip and in the name of its button. It has dots under it, in both forms of the
    /// card, and neither the line of the second opinion nor its first reading; nothing else moves.
    #[test]
    fn t6720_a_callsign_of_the_list_says_what_the_card_has_read_and_has_dots_under_it() {
        let area = sure_area();
        let mut f = area_fields(&area, &AreaFirst::default(), &ExchangeFormat::RstZone);
        f[0].read = Some("DL1AXC".into());
        let copy = txt().card_copy_tip;
        let tip = "słyszany tu wcześniej; tym razem karta odczytała DL1AXC";
        assert_eq!(f[0].tip(), format!("{tip}\n{copy}"));
        assert_eq!(f[0].button_name(), format!("ZNAK: DL1ABC, {tip}"));
        let origin = Origin::List("DL1AXC".into());
        assert_eq!(f[0].to_copy(), Some(("DL1ABC".into(), origin)));
        assert_eq!(f[1].tip(), copy);

        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let areas = cw_lang::qso::Areas {
            run: sure_area(),
            caller: sure_area(),
        };
        // the height of the card, its texts with their places, whether one is underlined, and the dots
        type Drawn = (f32, Vec<(String, egui::Rect, bool)>, Vec<egui::Pos2>);
        let draw_with = |compact: bool, read: Option<String>, mark: AreaFirst| -> Drawn {
            let extra = CardExtra {
                compact,
                read: [None, read],
                first: [AreaFirst::default(), mark],
                ..CardExtra::default()
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(300.0);
                let top = ui.cursor().top();
                show_exchange_with(
                    ui,
                    &areas,
                    None,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                    &extra,
                );
                h = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            let (mut texts, mut dots) = (Vec::new(), Vec::new());
            for c in &out.shapes {
                match &c.shape {
                    egui::Shape::Text(t) => {
                        let line = t
                            .galley
                            .job
                            .sections
                            .iter()
                            .map(|s| s.format.underline.width);
                        let at = t.galley.rect.translate(t.pos.to_vec2());
                        texts.push((t.galley.text().to_string(), at, line.sum::<f32>() > 1.0));
                    }
                    egui::Shape::Circle(c) => dots.push(c.center),
                    _ => {}
                }
            }
            (h, texts, dots)
        };
        let draw = |compact, read| draw_with(compact, read, AreaFirst::default());
        for compact in [false, true] {
            let (h, plain, none) = draw(compact, None);
            let (h1, shown, dots) = draw(compact, Some("DL1AXC".into()));
            assert!(none.is_empty() && (h - h1).abs() < 0.01, "{compact}");
            // what it has read is added under the callsign, which gives it some of its height (T67.46d); no other text moves
            let was = plain.iter().rposition(|t| t.0 == "DL1ABC").unwrap();
            let mut others = shown.clone();
            assert_eq!(others.remove(was + 1).0, "DL1AXC", "{compact}");
            let (now, before) = (others.remove(was), plain[was].1);
            assert!(
                before.expand2(egui::vec2(0.0, 2.0)).contains_rect(now.1),
                "{compact}: {now:?}"
            );
            let still = plain.iter().enumerate().filter(|(i, _)| *i != was);
            assert_eq!(
                still.map(|(_, t)| t.clone()).collect::<Vec<_>>(),
                others,
                "{compact}"
            );
            assert!(shown.iter().all(|t| !t.2), "{compact}: no line");
            // the second one is that of the caller
            let calls: Vec<egui::Rect> = shown
                .iter()
                .filter(|t| t.0 == "DL1ABC")
                .map(|t| t.1)
                .collect();
            let call = calls[1].expand(1.5);
            assert!(
                dots.len() > 8 && dots.iter().all(|d| call.contains(*d)),
                "{compact}: {dots:?} {call:?}"
            );
            assert!(dots
                .iter()
                .all(|d| d.y > call.center().y + 0.3 * call.height()));
            // the second opinion read another callsign of the same caller before: its mark is not for this one
            let mark = AreaFirst {
                call: first_marks().call,
                ..AreaFirst::default()
            };
            let (_, marked, _) = draw_with(compact, None, mark.clone());
            assert!(marked.iter().any(|t| t.2), "{compact}");
            let both = draw_with(compact, Some("DL1AXC".into()), mark);
            assert_eq!(both, (h1, shown, dots), "{compact}: neither of its marks");
        }
    }

    /// T67.50 b3: at least 3 points between the dots under a callsign of the list and what the card has read, in every form of the card and at every scale of the
    /// letters; nothing leaves the place, so the card does not grow.
    #[test]
    fn t6750_the_dots_do_not_touch_what_the_card_has_read() {
        let theme = Theme::dark();
        let mut f = area_fields(
            &sure_area(),
            &AreaFirst::default(),
            &ExchangeFormat::RstZone,
        )
        .remove(0);
        let read = "DL1AXC";
        f.read = Some(read.into());
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            ctx.set_pixels_per_point(scale);
            for (high, sizes) in [(30.0, TILE_READ), (22.0, LINE_READ)] {
                let mut place = egui::Rect::NOTHING;
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    place = listed_call(ui, &f, read, egui::vec2(90.0, high), sizes, &theme).rect;
                });
                out.textures_delta.clear();
                let (mut call, mut small, mut dots) = (place, place, f32::NEG_INFINITY);
                for c in &out.shapes {
                    match &c.shape {
                        egui::Shape::Text(t) => {
                            let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                            *(if t.galley.text() == read {
                                &mut small
                            } else {
                                &mut call
                            }) = ink;
                        }
                        egui::Shape::Circle(c) => dots = dots.max(c.center.y + c.radius),
                        _ => {}
                    }
                }
                let what = format!("{scale} {sizes:?}: {place:?} {call:?} {dots} {small:?}");
                assert!(small.top() - dots >= DOTS_ROOM - 0.01, "{what}");
                assert!(dots >= call.bottom(), "{what}");
                // (at most a point and a pixel of the screen under the place, in the empty room between the lines)
                let end = place.bottom() + 1.0 + 1.0 / scale;
                assert!(call.top() >= place.top() && small.bottom() <= end, "{what}");
            }
        }
    }

    /// T67.45: the caller's number that was read in one transmission only is in the colour of what is not sure, with its tip, in the tiles and in the one
    /// line; the run station's is not, a number read twice is not, and nothing moves.
    #[test]
    fn t6745_a_number_read_once_is_drawn_to_check_by_ear() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let draw = |compact: bool, again: bool| {
            let mut caller = sure_area();
            let v = caller.exchange.as_mut().unwrap();
            v.field = Some("300".into());
            v.field_again = again;
            let areas = cw_lang::qso::Areas {
                run: sure_area(),
                caller,
            };
            let extra = CardExtra {
                compact,
                ..CardExtra::default()
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(300.0);
                let format = ExchangeFormat::RstSerial;
                let clock = |t| format!("{t}");
                let swap = SwapView::default();
                show_exchange_with(ui, &areas, None, &[], &format, &theme, &clock, swap, &extra);
                h = ui.cursor().top();
            });
            out.textures_delta.clear();
            let of = |word: &str| {
                let color = out.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text() == word => {
                        Some(t.galley.job.sections.first()?.format.color)
                    }
                    _ => None,
                });
                color.filter(|c| *c != egui::Color32::PLACEHOLDER)
            };
            (h, of("300"), of("14"), of(ONCE), of(DOUBT))
        };
        for compact in [false, true] {
            let once = draw(compact, false);
            let twice = draw(compact, true);
            assert_eq!(once.1, Some(theme.by_ear()), "{compact}");
            assert_eq!(twice.1, Some(theme.text), "{compact}");
            assert_eq!(once.2, Some(theme.text), "{compact}: the run station");
            assert_eq!((once.3.is_some(), once.4.is_some()), (!compact, compact));
            assert!(twice.3.is_none() && twice.4.is_none());
            assert!((once.0 - twice.0).abs() < 0.01);
        }
    }

    #[test]
    fn t6745_the_number_read_once_in_a_line_is_that_of_the_caller() {
        let mut caller = sure_area();
        let format = ExchangeFormat::RstSerial;
        caller.exchange.as_mut().unwrap().field = Some("14".into());
        let once = once_in_line(&caller, &format).unwrap();
        let (a, b) = (egui::Color32::WHITE, egui::Color32::RED);
        let job = |text: &str| line_job(text, egui::FontId::monospace(13.0), a, a);
        let line = "DL1ABC: 5NN 14 | SP8ABC: 5NN 14 \u{b7} x";
        let out = with_once(job(line), Some(&once), b);
        assert_eq!(out.text, line.replace(" \u{b7}", "? \u{b7}"));
        let red: Vec<_> = (out.sections.iter().filter(|s| s.format.color == b))
            .map(|s| s.byte_range.start.0..s.byte_range.end.0)
            .collect();
        assert!(red == [29..31, 31..32], "{red:?}");
        assert_eq!(with_once(job(line), None, b).sections.len(), 1);
        // the row of a channel has no report, and the same number of the run station is not marked
        let row = with_once(job(" 480 DL1ABC 14 | F5XYZ 14"), Some(&once), b);
        assert_eq!(row.text, " 480 DL1ABC 14 | F5XYZ 14?");
        assert_eq!(row.sections[1].byte_range.start.0, 23);
        caller.exchange.as_mut().unwrap().field_again = true;
        assert!(once_in_line(&caller, &format).is_none());
    }

    /// T67.16: while the second opinion has not judged a value of the card, the heading says "1st reading" beside the title, in every language and at every
    /// width of the panel where the words are whole; nothing lies over them, and only the note of a swap has less room.
    #[test]
    fn t6716_the_heading_says_that_a_value_is_a_first_reading() {
        use crate::strings::{with_lang, Lang};
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let areas = cw_lang::qso::Areas {
            run: sure_area(),
            caller: Default::default(),
        };
        // the height of the card, and its texts with their places
        type Drawn = (f32, Vec<(String, egui::Rect)>);
        let draw = |width: f32, unjudged: bool, swapped: bool, collapsed: bool| -> Drawn {
            let extra = CardExtra {
                unjudged: [[unjudged, false, false, false], [false; 4]],
                collapsed,
                ..CardExtra::default()
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(width);
                let top = ui.cursor().top();
                show_exchange_with(
                    ui,
                    &areas,
                    None,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView { on: true, swapped },
                    &extra,
                );
                h = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            // (an empty text or a space has no place)
            let texts = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => {
                    Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                }
                _ => None,
            });
            (h, texts.collect())
        };
        for lang in Lang::ALL {
            with_lang(lang, || {
                let mark = |t: &(String, egui::Rect)| t.0 == txt().card_first;
                for width in [200.0, 220.0, 248.0, 280.0, 340.0, 480.0] {
                    for swapped in [false, true] {
                        let (h, plain) = draw(width, false, swapped, false);
                        assert!(!plain.iter().any(mark));
                        let (h1, shown) = draw(width, true, swapped, false);
                        assert!((h - h1).abs() < 0.01, "{lang:?} {width}");
                        let (marks, rest): (Vec<_>, Vec<_>) = shown.into_iter().partition(mark);
                        // at the width of a wide panel in every language, at the default one in most of them
                        assert!(marks.len() == 1 || width < 340.0, "{lang:?} {width}");
                        for (_, at) in &marks {
                            assert!(at.right() <= plain[0].1.left() + width, "{lang:?} {width}");
                            let under = rest.iter().find(|t| t.1.shrink(0.5).intersects(*at));
                            assert!(under.is_none(), "{lang:?} {width}: {under:?}");
                            assert!(at.left() > rest[0].1.right(), "right of the title");
                        }
                        // the rest is where it was
                        let note = |t: &&(String, egui::Rect)| t.0 != txt().card_swapped;
                        let (a, b) = (plain.iter().filter(note), rest.iter().filter(note));
                        assert!(a.clone().count() == b.clone().count());
                        for (a, b) in a.zip(b) {
                            let same = a.0 == b.0 && (a.1.min - b.1.min).length() < 0.01;
                            assert!(same, "{lang:?} {width}: {a:?} {b:?}");
                        }
                    }
                }
                // folded, the card shows no value
                assert!(!draw(480.0, true, false, true).1.iter().any(mark));
            });
        }
        for lang in [Lang::Pl, Lang::En, Lang::De] {
            with_lang(lang, || {
                let (_, texts) = draw(248.0, true, false, false);
                let there = texts.iter().any(|t| t.0 == txt().card_first);
                assert!(there, "{lang:?}: at the default width of the panel");
            });
        }
    }

    /// T67.22: what the second opinion has against a contact in the log stands in the heading in the longest words that fit, whole, in every language, and
    /// nothing moves for it. It takes the place of the title, of the note of a swap and of "1st reading".
    #[test]
    fn t6722_the_heading_says_what_the_second_opinion_has_against_the_log() {
        use crate::strings::{fill, with_lang, Lang};
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        // the spacing and the type of the program
        Theme::apply(&ctx, crate::theme::ThemeChoice::Dark);
        let theme = Theme::dark();
        let texts = || {
            let says = fill(txt().logged_second, &["G4XYZ"]);
            vec![
                format!("\u{2713} G4XYA \u{b7} {says}"),
                "\u{2713} G4XYA \u{2260} G4XYZ?".to_string(),
                "\u{2260} G4XYZ?".to_string(),
                "\u{2260}".to_string(),
            ]
        };
        // the height of the card, and its texts with their places and colours; a text that is cut ends with "…"
        type Drawn = (f32, Vec<(String, egui::Rect, egui::Color32)>);
        let draw = |width: f32, doubt: bool, unjudged: bool, collapsed: bool| -> Drawn {
            let extra = CardExtra {
                unjudged: [[unjudged, false, false, false], [false; 4]],
                collapsed,
                logged: doubt.then(|| LoggedNote {
                    texts: texts(),
                    tip: "tip".into(),
                    doubt: true,
                }),
                ..CardExtra::default()
            };
            let areas = cw_lang::qso::Areas {
                run: sure_area(),
                caller: Default::default(),
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_max_width(width);
                let top = ui.cursor().top();
                show_exchange_with(
                    ui,
                    &areas,
                    None,
                    &[],
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView {
                        on: true,
                        swapped: true,
                    },
                    &extra,
                );
                h = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            let shown = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => {
                    let job = &t.galley.job.sections.last()?.format;
                    let place = t.visual_bounding_rect();
                    let cut = if t.galley.elided { "\u{2026}" } else { "" };
                    let text = format!("{}{cut}", t.galley.text());
                    Some((text, place, job.color))
                }
                _ => None,
            });
            (h, shown.collect())
        };
        // the callsign in the log is quiet, what the second opinion reads stands out; without a doubt nothing does
        let parts = |words: &str, doubt: bool| -> Vec<(String, egui::Color32)> {
            let job = logged_words(words, doubt, &theme);
            let part = |s: &egui::text::LayoutSection| {
                let at = &s.byte_range;
                (job.text[at.start.0..at.end.0].to_string(), s.format.color)
            };
            job.sections.iter().map(part).collect()
        };
        let two = |log: &str, read: &str| {
            vec![
                (log.to_string(), theme.text_dim),
                (read.to_string(), theme.warn),
            ]
        };
        let words = "\u{2713} G4XYA \u{2260} G4XYZ?";
        assert_eq!(
            parts(words, true),
            two("\u{2713} G4XYA ", "\u{2260} G4XYZ?")
        );
        assert_eq!(
            parts("\u{2713} G4XYA \u{b7} second opinion: G4XYZ", true),
            two("\u{2713} G4XYA ", "\u{b7} second opinion: G4XYZ")
        );
        assert_eq!(
            parts("\u{2260}", true),
            [("\u{2260}".to_string(), theme.warn)]
        );
        assert_eq!(parts(words, false), [(words.to_string(), theme.text_dim)]);
        for lang in Lang::ALL {
            with_lang(lang, || {
                let words = texts();
                let mut last = words.len();
                for width in [180.0, 220.0, 248.0, 280.0, 340.0, 420.0, 520.0] {
                    for unjudged in [false, true] {
                        let what = format!("{lang:?} {width} {unjudged}");
                        let (h, plain) = draw(width, false, unjudged, false);
                        let (h1, shown) = draw(width, true, unjudged, false);
                        assert!((h - h1).abs() < 0.01, "{what}");
                        let which = |t: &str| words.iter().position(|w| w == t);
                        let notes: Vec<_> =
                            shown.iter().filter(|t| which(&t.0).is_some()).collect();
                        assert!(notes.len() == 1, "{what}: {shown:?}");
                        assert_eq!(notes[0].2, theme.warn, "{what}");
                        assert!(plain.iter().any(|t| t.0 == txt().card_exchange), "{what}");
                        for other in [txt().card_exchange, txt().card_swapped, txt().card_first] {
                            assert!(!shown.iter().any(|t| t.0 == other), "{what}: {other}");
                        }
                        let place = notes[0].1;
                        let left = plain[0].1.left();
                        assert!(place.right() <= left + width, "{what}: {place:?}");
                        assert!(
                            (place.left() - left).abs() < 3.0,
                            "{what}: {place:?} {left}"
                        );
                        let under = shown
                            .iter()
                            .find(|t| t.0 != notes[0].0 && t.1.shrink(0.5).intersects(place));
                        assert!(under.is_none(), "{what}: {under:?}");
                        // more room, more words; at the usual width of the panel both callsigns in most languages, and the new one in all
                        let now = which(&notes[0].0).unwrap();
                        assert!(now <= last, "{what}");
                        last = now;
                        if width == 248.0 {
                            let most = if matches!(lang, Lang::Pl | Lang::En) {
                                1
                            } else {
                                2
                            };
                            assert!(now <= most, "{what}: {}", notes[0].0);
                        }
                    }
                }
                assert_eq!(last, 0, "{lang:?}: all the words in a wide panel");
                let folded = draw(340.0, true, true, true).1;
                assert!(folded.iter().any(|t| words.contains(&t.0)), "{lang:?}");
            });
        }
    }

    /// T66.9: in a low window the new card draws each area in one line, without the steps and the previous exchanges: it is
    /// at most 200 points high (the queue of the Radar stays in view at 1024×600) and the previous exchanges do not lengthen it.
    #[test]
    fn t669_the_compact_card_is_one_line_per_area_and_keeps_out_the_previous_exchanges() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let areas = cw_lang::qso::Areas {
            run: cw_lang::qso::Area {
                call: Some("DL1ABC".into()),
                to: None,
                exchange: Some(view()),
            },
            caller: cw_lang::qso::Area {
                call: Some("OK1ABC".into()),
                to: Some("DL1ABC".into()),
                exchange: Some(ExchangeView {
                    call: Some("OK1ABC".into()),
                    ..view()
                }),
            },
        };
        let history = [view(), view()];
        let height = |compact: bool, history: &[ExchangeView]| {
            let extra = CardExtra {
                compact,
                ..CardExtra::default()
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let top = ui.cursor().top();
                show_exchange_with(
                    ui,
                    &areas,
                    None,
                    history,
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                    &extra,
                );
                h = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            h
        };
        let full = height(false, &[]);
        let compact = height(true, &[]);
        assert!(compact <= 200.0, "compact card {compact}");
        assert!(compact < full * 0.6, "compact {compact}, full {full}");
        assert!(
            (height(true, &history) - compact).abs() < 1.0,
            "the previous exchanges lengthen the compact card"
        );
        assert!(height(false, &history) > full, "the full card lists them");
    }

    /// Review T66.12: while the Radar has stations the steps and the previous exchanges are behind one button, folded by default;
    /// open, the card is as without the button plus its line; the button says how many previous exchanges there are.
    #[test]
    fn t6612_the_steps_and_the_previous_exchanges_fold_while_the_radar_has_stations() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let areas = cw_lang::qso::Areas {
            run: cw_lang::qso::Area {
                call: Some("DL1ABC".into()),
                to: None,
                exchange: Some(view()),
            },
            ..Default::default()
        };
        let history = [view(), view()];
        let draw = |fold: Option<bool>| {
            let extra = CardExtra {
                fold,
                ..CardExtra::default()
            };
            let mut h = 0.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let top = ui.cursor().top();
                show_exchange_with(
                    ui,
                    &areas,
                    None,
                    &history,
                    &ExchangeFormat::RstZone,
                    &theme,
                    &|t| format!("{t}"),
                    SwapView::default(),
                    &extra,
                );
                h = ui.cursor().top() - top;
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
            (h, texts)
        };
        let has = |texts: &[String], what: &str| texts.iter().any(|t| t.contains(what));
        let (plain, plain_t) = draw(None);
        let (folded, folded_t) = draw(Some(false));
        let (open, open_t) = draw(Some(true));
        let prev = txt().card_previous.to_uppercase();
        assert!(
            has(&plain_t, &prev) && !has(&plain_t, "\u{25b8}"),
            "no button without stations"
        );
        assert!(!has(&folded_t, &prev), "folded: no previous exchanges");
        assert!(
            has(&folded_t, &more_text(false, 2)),
            "the button names the two: {folded_t:?}"
        );
        assert!(has(&open_t, &prev) && has(&open_t, &more_text(true, 2)));
        assert!(folded + 40.0 < plain, "folded {folded}, plain {plain}");
        assert!(open > plain, "open {open}, plain {plain}");
        assert!(more_text(false, 0).ends_with(txt().card_previous));
        // the card folded to its heading: no areas, the height of the heading
        let mut h = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let top = ui.cursor().top();
            show_exchange_with(
                ui,
                &areas,
                None,
                &history,
                &ExchangeFormat::RstZone,
                &theme,
                &|t| format!("{t}"),
                SwapView::default(),
                &CardExtra {
                    collapsed: true,
                    ..CardExtra::default()
                },
            );
            h = ui.cursor().top() - top;
        });
        out.textures_delta.clear();
        let shown: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            h <= crate::theme::TOUCH_MIN + 4.0,
            "folded height {h} (the heading and the spacing under it)"
        );
        assert!(
            !has(&shown, "DL1ABC") && has(&shown, "\u{25b8}"),
            "{shown:?}"
        );
    }

    /// T66.9 (RU-15, RU6-7 in the compact card): the report and the field stand at one place for a short and a six-character callsign.
    #[test]
    fn t669_the_columns_of_the_compact_lines_line_up() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let field = |caption: &'static str, value: &str| CardField {
            caption,
            value: value.into(),
            sent: None,
            times: None,
            alts: Vec::new(),
            warn: false,
            warn_note: None,
            copy: value.into(),
            note: None,
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
        };
        let mut lines = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut copied = None;
            for call in ["K1A", "DL1ABC"] {
                let fit = line_fit(ui, &[], f32::INFINITY, false);
                lines.push(paint_area_line(
                    ui,
                    fit,
                    "CQ",
                    "CQ",
                    &[
                        field("CALL", call),
                        field("RST", "5NN"),
                        field("ZONE", "14"),
                    ],
                    &theme,
                    &mut copied,
                    None,
                ));
            }
        });
        out.textures_delta.clear();
        assert_eq!(lines[0].len(), 3);
        for col in 1..3 {
            assert!(
                (lines[0][col].left() - lines[1][col].left()).abs() < 0.5,
                "column {col}: {lines:?}"
            );
        }
    }

    /// T66.10: the roles of the compact card (CQ, the caller) are whole in their column in all sixteen languages, the column is as wide as the longer one.
    #[test]
    fn t6610_the_roles_fit_their_column_in_every_language() {
        use crate::strings::{with_lang, Lang};
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for lang in Lang::ALL {
                with_lang(lang, || {
                    for role in [txt().role_cq, txt().role_caller] {
                        let w = ui
                            .painter()
                            .layout_no_wrap(
                                role.to_string(),
                                egui::FontId::proportional(ROLE_PT),
                                egui::Color32::WHITE,
                            )
                            .size()
                            .x;
                        assert!(w <= ROLE_COL_W, "{lang:?} {role}: {w}");
                        assert!(w + 2.0 <= role_col_w(ui) + 1.0, "{lang:?} {role}");
                    }
                });
            }
        });
        out.textures_delta.clear();
    }

    /// T66.10: the tightest lines of the compact card fit the area at the default width of the side panel in every language: a CW contest
    /// with a cut zone and the sign of a wrong zone, and CQ WW RTTY with a second field (the page: `test-m66-langs.mjs`, 900×768). The area is
    /// 248 points wide at the default panel (300 points; measured on the screenshot at 1366×768), 236 inside its margins.
    #[test]
    fn t6610_the_tightest_compact_lines_fit_the_area_in_every_language() {
        use crate::strings::{with_lang, Lang};
        const INSIDE: f32 = 248.0 - 2.0 * 6.0;
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let field = |caption: &'static str, value: &str| CardField {
            caption,
            value: value.into(),
            sent: None,
            times: None,
            alts: Vec::new(),
            warn: false,
            warn_note: None,
            copy: value.into(),
            note: None,
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
        };
        let wrong = |mut f: CardField| {
            f.warn = true;
            f.warn_note = Some(("15 ≠ DL1ABC".into(), "15 ≠ DL1ABC".into()));
            f
        };
        let cut = vec![
            field("CALL", "DL1ABC"),
            field("RST", "5NN"),
            wrong(CardField {
                sent: Some("A5".into()),
                ..field("ZONE", "15")
            }),
        ];
        let two = vec![
            field("CALL", "DL1ABC"),
            field("RST", "5NN"),
            wrong(field("ZONE", "15")),
            field("STATE", "CA"),
        ];
        for lang in Lang::ALL {
            with_lang(lang, || {
                for fields in [&cut, &two] {
                    let mut right = 0.0;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        let left = ui.cursor().left();
                        ui.allocate_ui(egui::vec2(INSIDE, 40.0), |ui| {
                            let mut copied = None;
                            // the lines as wide as they are drawn in a panel of the usual width: nothing gives way
                            let fit = line_fit(ui, &[], f32::INFINITY, false);
                            let rects = paint_area_line(
                                ui,
                                fit,
                                txt().role_caller,
                                "",
                                fields,
                                &theme,
                                &mut copied,
                                Some("worked"),
                            );
                            right = ui.min_rect().right() - left;
                            // no value is cut short to fit: each is as wide as its text
                            for (f, r) in fields.iter().zip(&rects).skip(1) {
                                let need = ui
                                    .painter()
                                    .layout_no_wrap(
                                        f.value.clone(),
                                        egui::FontId::monospace(18.0),
                                        theme.text,
                                    )
                                    .size()
                                    .x;
                                assert!(
                                    r.width() + 0.5 >= need,
                                    "{lang:?} {} cut: {} < {need}",
                                    f.value,
                                    r.width()
                                );
                            }
                        });
                    });
                    out.textures_delta.clear();
                    assert!(right <= INSIDE + 0.5, "{lang:?} {}: {right}", fields.len());
                }
            });
        }
    }

    /// T67.38a: in every width the panel can have, both lines of the compact card hold the whole number, in one column, inside the area.
    #[test]
    fn t6738a_the_number_is_whole_in_every_width_of_the_panel() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let field = |value: &str| CardField {
            caption: "",
            value: value.into(),
            sent: None,
            times: None,
            alts: Vec::new(),
            warn: false,
            warn_note: None,
            copy: value.into(),
            note: None,
            first: None,
            unjudged: false,
            read: None,
            by_ear: false,
        };
        let areas = [
            vec![field("DL1ABC/QRP"), field("599"), field("1034")],
            vec![field("K1A"), field("5NN"), field("7")],
        ];
        // the frames of the panel, the card and the area take 64 points of the panel (300 points: 236 inside, as above)
        let panels = [200.0_f32, 212.0, 243.0, 270.0, 300.0, 520.0];
        for (panel, worked) in panels.into_iter().flat_map(|p| [(p, false), (p, true)]) {
            let room = panel - 64.0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let left = ui.cursor().left();
                let fit = line_fit(ui, &[&areas[0], &areas[1]], room, worked);
                let mut columns = Vec::new();
                for fields in &areas {
                    ui.allocate_ui(egui::vec2(room, 40.0), |ui| {
                        let mut copied = None;
                        let rects = paint_area_line(
                            ui,
                            fit,
                            "CQ",
                            "",
                            fields,
                            &theme,
                            &mut copied,
                            worked.then_some("worked"),
                        );
                        let need = ui
                            .painter()
                            .layout_no_wrap(
                                fields[2].value.clone(),
                                egui::FontId::monospace(LINE_PT),
                                theme.text,
                            )
                            .size()
                            .x;
                        assert!(rects[2].width() + 0.5 >= need, "{panel}: {rects:?}");
                        assert!(rects[2].right() - left <= room + 0.5, "{panel}: {rects:?}");
                        columns.push(rects[2].left());
                    });
                }
                assert!(
                    (columns[0] - columns[1]).abs() < 0.5,
                    "{panel}: {columns:?}"
                );
                // nothing gives way before it has to
                let whole = panel >= 270.0;
                assert_eq!(fit.rst_pt >= LINE_PT && fit.role, whole, "{panel}: {fit:?}");
                // the mark of a station worked before is there in every width, and the callsign keeps some letters
                assert!(!worked || fit.role_w >= mark_w(ui), "{panel}: {fit:?}");
                assert!(fit.call_w >= 30.0, "{panel}: {fit:?}");
            });
            out.textures_delta.clear();
        }
    }

    /// T67.50: a callsign of up to ten characters stands whole in the compact line at the default width of the panel, read or taken from the list, with the
    /// sign of a station worked before and without it; seven characters keep the full size, and the columns do not move.
    #[test]
    fn t6750_a_long_callsign_is_whole_in_the_compact_line() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let mut columns = Vec::new();
        for (call, listed) in [
            ("DL1ABC", false),
            ("DL12ABC", false),
            ("LZ1ABC/P", false),
            ("LZ1ABC/P", true),
            ("DL/SP9ABC", false),
            ("SP9ABC/QRP", false),
            ("SP9ABC/QRP", true),
        ] {
            let mut area = sure_area();
            area.call = Some(call.into());
            let format = ExchangeFormat::RstZone;
            let mut fields = area_fields(&area, &AreaFirst::default(), &format);
            assert_eq!(fields[0].value, call);
            fields[0].read = listed.then(|| "SP9ABD".into());
            for worked in [None, Some("worked")] {
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let fit = line_fit(ui, &[&fields], 236.0, worked.is_some());
                    let mut copied = None;
                    let line =
                        paint_area_line(ui, fit, "CQ", "", &fields, &theme, &mut copied, worked);
                    columns.push(line[1].left());
                });
                out.textures_delta.clear();
                let drawn = out.shapes.iter().find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text() == call => Some(t.galley.clone()),
                    _ => None,
                });
                let galley = drawn.expect("the callsign is drawn");
                assert!(!galley.elided, "{call} {listed} {worked:?}");
                let pt = galley.job.sections[0].format.font_id.size;
                assert!(pt >= 12.0, "{call} {listed}: {pt}");
                assert!(listed || call.len() > 7 || pt == LINE_PT, "{call}: {pt}");
            }
        }
        assert!(
            columns.iter().all(|c| (c - columns[0]).abs() < 0.5),
            "{columns:?}"
        );
    }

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
    fn the_stations_worked_never_make_the_dx_panel_wider_or_run_past_it() {
        use crate::strings::{with_lang, Lang};
        let stations = [
            ("DL5XX", "Fed. Rep. of Germany"),
            ("K3ABC", "United States"),
            ("JA1ABC", "Japan"),
            ("SP9XYZ", "Poland"),
            ("G3AB", "England"),
            ("VK0QRV", ""),
            ("PY2ABC/MM", "Trindade & Martim Vaz Islands"),
            ("F5AB", "France"),
            ("UA9ABC", "Asiatic Russia"),
            ("S51A", "Slovenia"),
        ];
        let country = |c: &str| {
            let hit = stations.iter().find(|s| s.0 == c)?;
            Some(hit.1.to_string())
        };
        let theme = Theme::dark();
        // the width given to the panel and the window sizes of the small laptops
        for (lang, size, given) in Lang::ALL.iter().flat_map(|l| {
            [
                (*l, egui::vec2(1366.0, 768.0), 312.0),
                (*l, egui::vec2(1100.0, 700.0), 260.0),
                (*l, egui::vec2(900.0, 600.0), 200.0),
            ]
        }) {
            with_lang(lang, || {
                let ctx = egui::Context::default();
                crate::glyphs::install(&ctx);
                for n in 1..=stations.len() {
                    let worked =
                        stations[..n]
                            .iter()
                            .enumerate()
                            .map(|(i, s)| cw_lang::dxwatch::DxWorked {
                                call: s.0.into(),
                                t: i as f64 * 10.0,
                                t_start: i as f64 * 10.0,
                                partial: false,
                            });
                    let view = DxView {
                        worked: worked.collect(),
                        ..DxView::default()
                    };
                    for _ in 0..3 {
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        };
                        let mut panel = egui::Rect::NOTHING;
                        let mut content = 0.0;
                        let mut out = ctx.run_ui(input, |ui| {
                            let side = egui::Panel::right("side")
                                .frame(crate::theme::side_frame(ui.style()))
                                .resizable(true)
                                .default_size(given)
                                .size_range(200.0..=520.0)
                                .show(ui, |ui| {
                                    let shown = egui::ScrollArea::vertical().show(ui, |ui| {
                                        crate::card_kit::card_frame(&theme).show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            let mut out = DxCardOut::default();
                                            let clock = crate::recording::mmss;
                                            dx_worked(
                                                ui,
                                                &view,
                                                &DxListenView::default(),
                                                "",
                                                &country,
                                                &theme,
                                                &clock,
                                                &mut out,
                                            );
                                        });
                                    });
                                    content = shown.content_size.x - shown.inner_rect.width();
                                });
                            panel = side.response.rect;
                        });
                        out.textures_delta.clear();
                        assert!(
                            (panel.width() - given).abs() < 0.5 && content < 0.5,
                            "{lang:?}, {n} stations: the panel is {} points wide, given {given}; its content is {content} too wide",
                            panel.width()
                        );
                    }
                }
            });
        }
    }

    /// T67.46a: "call now" stands for four seconds, and nothing under it may move for that.
    #[test]
    fn the_dx_card_has_the_same_height_while_the_station_is_free() {
        use crate::strings::{with_lang, Lang};
        let theme = Theme::dark();
        for lang in Lang::ALL {
            with_lang(lang, || {
                let ctx = egui::Context::default();
                crate::glyphs::install(&ctx);
                let frame = |now_s: f64, no_call: bool| {
                    let view = DxView {
                        free_since: Some(10.0),
                        ..DxView::default()
                    };
                    let mut at = egui::Rect::NOTHING;
                    let mut out = ctx.run_ui(Default::default(), |ui| {
                        ui.set_max_width(240.0);
                        let card = ui.scope(|ui| {
                            let mut out = DxCardOut::default();
                            let measured = DxMeasured {
                                no_call,
                                ..DxMeasured::default()
                            };
                            show_dx_now(ui, &view, &measured, now_s, &theme, &mut out);
                        });
                        at = card.response.rect;
                    });
                    out.textures_delta.clear();
                    at.size()
                };
                frame(11.0, false);
                assert_eq!(frame(11.0, false), frame(20.0, false), "{lang:?}");
                // T67.46d: and so it is with the request for the callsign in that place
                assert_eq!(frame(11.0, true), frame(20.0, true), "{lang:?}");
                assert_eq!(frame(20.0, false), frame(20.0, true), "{lang:?}");
            });
        }
    }

    /// T67.46a: the time of the callsign and of the first word of the exchange, not of the paragraph they are in.
    #[test]
    fn the_lists_show_the_time_of_the_words_and_not_of_their_paragraph() {
        fn collect(shape: &egui::Shape, out: &mut String) {
            match shape {
                egui::Shape::Text(t) => *out += &format!("{}\n", t.galley.text()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let view = DxView {
            worked: vec![cw_lang::dxwatch::DxWorked {
                call: "SP9XYZ".into(),
                t: 95.0,
                t_start: 5.0,
                partial: false,
            }],
            ..DxView::default()
        };
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            ..Default::default()
        };
        let draw = |ui: &mut egui::Ui| {
            let (at, mut out) = Default::default();
            let clock = crate::recording::mmss;
            dx_worked(
                ui,
                &view,
                &at,
                "",
                &|_| None,
                &Theme::dark(),
                &clock,
                &mut out,
            );
        };
        let mut texts = String::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(input(), |ui| draw(ui));
            out.textures_delta.clear();
            texts.clear();
            out.shapes
                .iter()
                .for_each(|s| collect(&s.shape, &mut texts));
        }
        assert!(texts.contains("01:35  SP9XYZ"), "{texts}");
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
        // M66, T66.6: the card has a row of steps, a reserved line for the supposed end and a frame round each area
        // U15: the reserved line under each area is as high as its text (it was 23 points, 245 for this card, with the spacing): the
        // card is shorter by what was empty
        // T51.4: 12 points of caption and 8 points of spacing between the rows (the grid of the plan, it was 6) add 7 points
        // T66.15 (one look, the budget of 320 was the old look's): the areas are framed blocks with the callsign large on its own line and the
        // report and the field as tiles side by side (measured 443); one more row of tiles (a field stacked under the others) is about 70 points
        assert!(height < 460.0, "{height}");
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

    /// T67.46d: under a callsign of the list stands what the card has read, in the tiles and in the line of a low window; the card stays as high as it was, and
    /// no frame says that the callsign is sure.
    #[test]
    fn what_the_card_has_read_stands_under_the_callsign_of_the_list() {
        fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push((t.galley.text().into(), t.visual_bounding_rect()))
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let theme = Theme::dark();
        let draw = |compact: bool, width: f32, read: Option<&str>| {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let area = |call: &str| cw_lang::qso::Area {
                call: Some(call.into()),
                to: None,
                exchange: Some(view()),
            };
            let areas = cw_lang::qso::Areas {
                run: area("DL1ABC"),
                caller: area("K1ABC"),
            };
            let extra = CardExtra {
                compact,
                read: [None, read.map(str::to_string)],
                ..CardExtra::default()
            };
            let size = egui::vec2(width, 800.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut height = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                let (top, clock) = (ui.cursor().top(), |t: f64| format!("{t}"));
                let (format, swap) = (ExchangeFormat::RstZone, SwapView::default());
                show_exchange_with(ui, &areas, None, &[], &format, &theme, &clock, swap, &extra);
                height = ui.cursor().top() - top;
            });
            out.textures_delta.clear();
            let mut shown = Vec::new();
            let mut edges = Vec::new();
            for c in &out.shapes {
                texts(&c.shape, &mut shown);
                if let egui::Shape::Rect(r) = &c.shape {
                    edges.push(r.stroke.color);
                }
            }
            (height, shown, edges)
        };
        for (compact, width) in [(false, 340.0), (false, 248.0), (true, 340.0), (true, 248.0)] {
            let what = format!("compact {compact}, {width}");
            let (plain, _, sure) = draw(compact, width, None);
            let (height, shown, edges) = draw(compact, width, Some("K1ABE"));
            assert!((plain - height).abs() < 0.5, "{what}: {plain}, {height}");
            let of = |text: &str| shown.iter().find(|t| t.0 == text).map(|t| t.1);
            let (call, read) = (of("K1ABC").expect(&what), of("K1ABE").expect(&what));
            assert!(read.center().y > call.center().y, "{what}");
            assert!(read.height() < 0.75 * call.height(), "{what}");
            assert!((read.left() - call.left()).abs() < 2.0, "{what}");
            let green = |edges: &[egui::Color32]| edges.iter().filter(|e| **e == theme.ok).count();
            assert_eq!(green(&sure), green(&edges) + 1, "{what}");
        }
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
            let r = paint_zone_sign_sized(ui, egui::Color32::RED, egui::Color32::BLACK, 1.0);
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
        // Tab goes through the controls of the card to the hint line; Enter on it is a click. Changed in the review T66.12: the heading has the
        // fold button of the card first (the swap is disabled without an exchange), so the hint is the second Tab stop, as on the page
        for _ in 0..2 {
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
        }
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
        let f = area_fields(&area, &AreaFirst::default(), &ExchangeFormat::RstZone);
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
            dx_line(&view, None, " zl7dx ", 100.0),
            "ZL7DX · UP 2 (26 s temu) · 78/h"
        );
        let at = DxListenView {
            offset_hz: Some(1449.0),
            offset_t: Some(88.0),
            ..DxListenView::default()
        };
        assert_eq!(
            dx_line(&view, Some(&at), "ZL7DX", 100.0),
            "ZL7DX · UP 2 (26 s temu) · zmierzone: +1,4\u{a0}kHz (12 s temu) · 78/h"
        );
        assert_eq!(
            dx_line(&view, Some(&DxListenView::default()), "", 100.0),
            "UP 2 (26 s temu) · zmierzone: nie wiem · 78/h"
        );
        // no data: the dash, and no callsign before the first one
        assert_eq!(dx_line(&DxView::default(), None, "", 0.0), "—/h");
    }

    /// T44.41: what the DX card says is as old as the clock says, while the receiver is away and after it is back; a file has the ages of its sound.
    #[test]
    fn t4441_the_ages_of_the_window_count_the_time_without_a_receiver() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-ages-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = crate::app::CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.extra.side_card = "dx".into();
        for (i, c) in "TU SP9DX UP ".chars().enumerate() {
            let token = match c {
                ' ' => cw_core::token::SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            let ch = crate::state::tests::ch(token, 9.0 + 0.2 * i as f64);
            app.state
                .apply(cw_engine::EngineEvent::Char { channel: 0, ch });
        }
        app.state.dx.tick(13.0);
        app.state.stream_time_s = 13.0;
        let old = 13.0 - app.state.dx.view(13.0).listening.expect("UP").t;
        let line = |app: &mut crate::app::CwApp| app.narrow_dx_line(800.0).unwrap().text;
        let plain = line(&mut app);
        assert!(
            plain.contains(&format!("UP ({})", ago_text(old))),
            "{plain}"
        );
        app.away_s = 36.0;
        let away = line(&mut app);
        assert!(
            away.contains(&format!("UP ({})", ago_text(old + 36.0))),
            "{away}"
        );
        app.away_s = 0.0;
        let mut clock = cw_engine::utc::StreamClock::new(1000.0);
        app.utc_anchor = Some(clock.clone());
        assert_eq!(line(&mut app), plain);
        clock.set(12.5, 1052.5);
        app.utc_anchor = Some(clock);
        let back = line(&mut app);
        assert!(
            back.contains(&format!("UP ({})", ago_text(old + 40.0))),
            "{back}"
        );
        // an alarm of the second opinion says the same, and a line of the Radar and a chip have the same clock
        assert!((app.ages().of(13.0 - old, 13.0) - old - 40.0).abs() < 1e-6);
    }

    #[test]
    fn only_the_dx_area_has_the_line_and_only_below_900_points() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-dxline-{}", std::process::id()));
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
        assert!(!line.free);
        // T67.46d, T67.50: the callsign is asked for where the field is empty, with one signal and with several, in CW only
        for (mode, rtty, call, asked) in [
            (crate::settings::ModeChoice::Single, false, "", true),
            (crate::settings::ModeChoice::Single, false, "zl7dx", false),
            (crate::settings::ModeChoice::Multi, false, " ", true),
            (crate::settings::ModeChoice::Multi, false, "zl7dx", false),
            (crate::settings::ModeChoice::Single, true, "", false),
        ] {
            app.mode = mode;
            app.extra.rtty_enabled = rtty;
            app.extra.dx_call = call.into();
            assert_eq!(app.dx_call_wanted(), asked, "{mode:?} {call:?}");
            let line = app.narrow_dx_line(800.0).expect("the line");
            assert_eq!(line.no_call, asked, "{mode:?} {call:?}");
            assert!(line.has_words(), "the request or the place of the words");
            for (free, words) in [(false, false), (true, true)] {
                let suggest = Some("ZL7DX".to_string());
                let beside = DxLine {
                    free,
                    suggest,
                    ..app.narrow_dx_line(800.0).expect("the line")
                };
                assert_eq!(beside.has_words(), words, "beside the button, {free}");
            }
        }
        app.extra.rtty_enabled = false;
        app.extra.side_card = "exchange".into();
        assert!(app.narrow_dx_line(800.0).is_none());
    }

    #[test]
    fn the_mark_of_the_dx_card_stands_beside_the_title_and_moves_nothing() {
        // T67.30: (left, top, right) of each text of the heading and of the row under it
        let draw = |marked: bool| {
            let mut out = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(240.0);
                let head = ui.label("DX");
                if marked {
                    dx_first_mark(ui, &Theme::dark(), head.rect, 60.0);
                }
                ui.label("under");
            });
            out.textures_delta.clear();
            let texts = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => {
                    let r = t.visual_bounding_rect();
                    Some((t.galley.text().to_string(), r))
                }
                _ => None,
            });
            texts.collect::<std::collections::BTreeMap<_, _>>()
        };
        let (plain, marked) = (draw(false), draw(true));
        assert!(!plain.contains_key(txt().card_first));
        assert_eq!(plain["under"], marked["under"]);
        let (mark, head) = (marked[txt().card_first], marked["DX"]);
        assert!(mark.left() > head.right() && mark.bottom() <= marked["under"].top() + 1.0);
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
            // the last letter of the channel was at 7.3 s, not the closing at 60 s (T44.44)
            channel_line(&ch[0], &F::RstZone).contains("1\u{a0}min\u{a0}temu"),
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
                        show_channel_list(ui, &cards, &[], selected, false, &F::RstZone, &theme);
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

    /// The channel of an IQ recording has a radio frequency: kHz with the hertz and the decimal mark of the language, as in the rows of the text.
    #[test]
    fn a_radio_frequency_in_the_list_of_channel_cards_is_in_khz() {
        use cw_lang::exchange::ExchangeFormat as F;
        let mut m = cw_lang::qso::QsoBank::new(F::RstZone, "");
        m.set_per_channel(true);
        let toks = cw_core::token::encode("CQ TEST DL1ABC TEST ").unwrap();
        for (i, t) in toks.into_iter().enumerate() {
            let c = cw_core::decoder::DecodedChar::new(t, 0.1 * i as f64, 0.9);
            m.push(0, &c);
        }
        m.tick(3.0);
        let mut card = m.channel_cards(None).remove(0);
        for (hz, pl, en) in [
            (7_011_496.2, "7011,496", "7011.496"),
            (600.4, " 600", " 600"),
        ] {
            card.hz = hz;
            for (lang, want) in [
                (crate::strings::Lang::Pl, pl),
                (crate::strings::Lang::En, en),
            ] {
                crate::strings::with_lang(lang, || {
                    let line = channel_line(&card, &F::RstZone);
                    assert!(line.starts_with(&format!("{want}  DL1ABC")), "{line}");
                    let one = channel_line_prefix(hz, "DL1ABC | –");
                    assert_eq!(one, format!("{}: DL1ABC | –", want.trim()));
                });
            }
        }
    }

    /// T44.44: the age of a closed card counts from its last letter, with the time the receiver was away between it and the closing.
    #[test]
    fn a_closed_card_is_as_old_as_its_last_letter_also_across_an_outage() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-closedage-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = crate::app::CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.state.exch.set_per_channel(true);
        for (i, t) in cw_core::token::encode("DL1ABC")
            .unwrap()
            .into_iter()
            .enumerate()
        {
            let c = cw_core::decoder::DecodedChar::new(t, 9.5 + 0.1 * i as f64, 0.9);
            app.state.exch.push(0, &c);
        }
        app.state.exch.tick(25.0);
        app.state.exch.end_channel(0);
        app.state.exch.tick(30.0);
        app.state.stream_time_s = 30.0;
        let mut clock = cw_engine::utc::StreamClock::new(1000.0);
        // the sound stood at 12.5 s for 120 s
        clock.set(12.5, 1132.5);
        app.utc_anchor = Some(clock);
        let age = app.channel_cards_now()[0].closed_for.unwrap();
        crate::strings::with_lang(crate::strings::Lang::En, || {
            assert_eq!(ago_text(age), "2 min ago");
        });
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
