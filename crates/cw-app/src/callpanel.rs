//! The callsign panel (T15.16): the candidates of the `CallTracker` as chips, with the country,
//! the other spellings and a fading with age. The drawing only calls the pure functions here.

use crate::chipslots::{remove_after_s, ChipSlots, FreezeHold, FREEZE_HOLD_S};
use crate::state::MAX_CALLS;
use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_engine::utc::StreamClock;
use cw_engine::{CallCandidate, CallStatus};
pub use cw_lang::calltracker::display_worthy;
use cw_lang::cty::CtyTable;
use std::cmp::Ordering;
use std::time::Duration;

/// Chips are fully visible until this age (seconds since the last reception) ...
pub const FADE_START_S: f64 = 60.0;
/// ... and at this age (by default; setting `chip_fade_s`) they have faded to [`FADE_MIN_ALPHA`].
#[cfg(test)]
pub const FADE_END_S: f64 = 300.0;
/// The lowest opacity of an old chip.
pub const FADE_MIN_ALPHA: f32 = 0.45;

/// How the chips are ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortMode {
    /// The most recently heard first.
    #[default]
    Newest,
    /// The surest first: heard most often, then the highest lowest-confidence.
    Surest,
}

impl SortMode {
    /// The other mode (a click on the header).
    pub fn toggled(self) -> SortMode {
        match self {
            SortMode::Newest => SortMode::Surest,
            SortMode::Surest => SortMode::Newest,
        }
    }
}

/// Opacity of a chip heard `age_s` seconds ago: 1.0 until 60 s, then linear down to 0.45 at
/// `fade_end_s` (300 s by default, [`FADE_END_S`]).
pub fn chip_alpha(age_s: f64, fade_end_s: f64) -> f32 {
    if !age_s.is_finite() || age_s <= FADE_START_S {
        return 1.0;
    }
    if age_s >= fade_end_s || fade_end_s <= FADE_START_S {
        return FADE_MIN_ALPHA;
    }
    let t = ((age_s - FADE_START_S) / (fade_end_s - FADE_START_S)) as f32;
    1.0 - t * (1.0 - FADE_MIN_ALPHA)
}

/// The order of two candidates for a sort `mode`: newest first (the last heard), or surest first (heard most often, then the
/// highest lowest confidence).
pub fn chip_order(mode: SortMode, a: &CallCandidate, b: &CallCandidate) -> Ordering {
    match mode {
        SortMode::Newest => b.t_last.total_cmp(&a.t_last),
        SortMode::Surest => b
            .seen
            .cmp(&a.seen)
            .then(b.min_conf.total_cmp(&a.min_conf))
            .then(b.t_last.total_cmp(&a.t_last)),
    }
}

/// The candidates worth showing, in the order of `mode` (the input is not changed); see [`display_worthy`]. The panel shows
/// the chips in their places instead ([`CallPanel`]); this order picks the newest complete one for Ctrl+Shift+C.
pub fn sort_calls(calls: &[CallCandidate], mode: SortMode) -> Vec<&CallCandidate> {
    let mut v: Vec<&CallCandidate> = calls.iter().filter(|c| display_worthy(&c.text)).collect();
    v.sort_by(|a, b| chip_order(mode, a, b));
    v
}

/// The state of the callsign panel (T38.17): the chips in their places, the freeze under the pointer and the order the user
/// picked last.
#[derive(Debug, Default)]
pub struct CallPanel {
    /// The order the user picked last; the places are set in it once, at the click.
    pub sort: SortMode,
    slots: ChipSlots,
    freeze: FreezeHold,
    /// The visible part of the list at the last frame: the pointer over it freezes the list.
    area: Option<egui::Rect>,
    /// A chip had the keyboard focus at the last frame: the list stays frozen while it has it (UX38-11, as the page, UX38-4).
    focus_on_chip: bool,
    /// When a button was last down or the wheel turned on the list: a movement too (as on the page).
    touched_s: Option<f64>,
}

impl CallPanel {
    /// The chips in their places (not all of them are worth a chip: see [`display_worthy`]).
    pub fn slots(&self) -> &[CallCandidate] {
        self.slots.slots()
    }

    /// One frame of the list: the places follow `incoming` (newest first) unless the list is frozen, which one with chips is while `over`
    /// (the pointer is on it) and for [`FREEZE_HOLD_S`] after. Returns whether the list is frozen.
    pub fn sync(
        &mut self,
        incoming: &[CallCandidate],
        now_s: f64,
        over: bool,
        wall_s: f64,
        remove_after: f64,
        capacity: usize,
    ) -> bool {
        // an empty list has nothing to hold under the pointer: the first callsign comes at once
        // (so does a list that was cleared under it)
        let shown = !incoming.is_empty() && self.slots().iter().any(|c| display_worthy(&c.text));
        let frozen = self.freeze.frozen(over, wall_s) && shown;
        if !frozen {
            self.slots.update(incoming, now_s, remove_after, capacity);
        }
        frozen
    }

    /// The user picked an order (the sort button): the places are set once in that order.
    pub fn set_sort(&mut self, mode: SortMode) {
        self.sort = mode;
        self.slots.reorder(mode);
    }
}

/// The callsign Ctrl+Shift+C copies (T39.45): the station worked on the exchange card of a contest (`contest_call`) when it is
/// complete, else the newest chip whose text is complete (no `?`). `None` when there is none. The operator's own callsign
/// (`own_call`) is never copied (S-2): the station that calls us is the one wanted, and it is on the other chips.
pub fn newest_callable(
    calls: &[CallCandidate],
    contest_call: Option<&str>,
    own_call: &str,
) -> Option<String> {
    let complete = |s: &str| !s.is_empty() && !s.contains('?');
    let wanted =
        |s: &str| complete(s) && !(!own_call.is_empty() && s.eq_ignore_ascii_case(own_call));
    if let Some(c) = contest_call.filter(|c| wanted(c)) {
        return Some(c.to_string());
    }
    sort_calls(calls, SortMode::Newest)
        .into_iter()
        .find(|c| wanted(&c.text))
        .map(|c| c.text.clone())
}

/// The text of a chip: `DL1ABC ✓ ×3 · DL` (state, the number of receptions from 2, the main
/// prefix of the country).
pub fn chip_label(c: &CallCandidate, country_prefix: Option<&str>) -> String {
    let mut s = c.text.clone();
    match c.status {
        CallStatus::Exact => s.push_str(" ✓"),
        CallStatus::Partial => s.push_str(" ≈"),
        CallStatus::Unknown => {}
    }
    if c.seen >= 2 {
        s.push_str(&format!(" ×{}", c.seen));
    }
    if let Some(p) = country_prefix {
        s.push_str(&format!(" · {p}"));
    }
    s
}

/// The main prefix of the country of a callsign with no `?`.
pub fn country_prefix<'a>(table: Option<&'a CtyTable>, text: &str) -> Option<&'a str> {
    if text.contains('?') {
        return None;
    }
    table?
        .lookup(text)
        .map(|m| m.entity.prefix.trim_start_matches('*'))
}

/// The other spellings to show under a chip: the tracker's `alts`, then (for a partial one) the
/// callsigns of the book that fit.
pub fn chip_alternatives(c: &CallCandidate) -> Vec<String> {
    let mut v = c.alts.clone();
    if c.status == CallStatus::Partial {
        for m in &c.matches {
            if !v.contains(m) {
                v.push(m.clone());
            }
        }
    }
    v
}

/// A colour with its opacity multiplied by `alpha`.
fn faded(c: egui::Color32, alpha: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(
        c.r(),
        c.g(),
        c.b(),
        (f32::from(c.a()) * alpha.clamp(0.0, 1.0)).round() as u8,
    )
}

/// The text of a chip as a job: the callsign in the `call` colour (`?` dim), the rest dim.
fn chip_job(
    c: &CallCandidate,
    label: &str,
    own: bool,
    theme: &Theme,
    alpha: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::monospace(16.0);
    let main = if own { theme.mycall_fg } else { theme.call };
    for ch in label.chars().take(c.text.chars().count()) {
        let colour = if ch == '?' { theme.text_faint } else { main };
        job.append(
            &ch.to_string(),
            0.0,
            egui::TextFormat {
                font_id: font.clone(),
                color: faded(colour, alpha),
                ..Default::default()
            },
        );
    }
    let rest: String = label.chars().skip(c.text.chars().count()).collect();
    // the mark of a worked station stands last and in its own colour, as on the exchange card
    let (rest, mark) = match rest.strip_suffix(crate::n1mm::WORKED_MARK) {
        Some(r) => (r, crate::n1mm::WORKED_MARK),
        None => (rest.as_str(), ""),
    };
    for (text, colour) in [(rest, theme.text_dim), (mark, theme.warn)] {
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::monospace(13.0),
                color: faded(colour, alpha),
                ..Default::default()
            },
        );
    }
    job
}

/// The width a chip takes beside its text: the margins of the frame, its stroke and a little room.
const CHIP_PAD: f32 = 16.0;

/// The chips of a panel `avail` points wide in rows: the indices of the chips of each row, in order, a chip of `widths[i]` points
/// with `gap` between neighbours. A chip wider than the panel has a row of its own.
pub fn chip_rows(widths: &[f32], avail: f32, gap: f32) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut used = 0.0;
    for (i, w) in widths.iter().enumerate() {
        match rows.last_mut() {
            Some(row) if used + gap + w <= avail => {
                row.push(i);
                used += gap + w;
            }
            _ => {
                rows.push(vec![i]);
                used = *w;
            }
        }
    }
    rows
}

/// What the panel needs besides the candidates.
pub struct PanelCtx<'a> {
    /// Colours.
    pub theme: &'a Theme,
    /// The country file.
    pub cty: Option<&'a CtyTable>,
    /// Stream time now (for the age of a chip).
    pub now_s: f64,
    /// The ages by the clock.
    pub ages: &'a cw_engine::utc::Ages,
    /// The operator's own callsign (empty: none).
    pub my_call: &'a str,
    /// Unix seconds at stream time 0 (UTC of the tooltip), if known.
    pub clock: Option<&'a StreamClock>,
    /// Why the marks `√` and `≈` cannot appear (T24.6), or `None` when they can.
    pub marks_note: Option<&'a str>,
    /// Age in seconds at which a chip has faded completely.
    pub fade_end_s: f64,
    /// The stations of the chips worked on this band, with the time (Unix seconds, N1MM).
    pub worked: &'a std::collections::BTreeMap<String, i64>,
    /// How many chips the panel keeps (the setting; 0 means [`MAX_CALLS`]).
    pub chips_max: usize,
    /// The first reading has a callsign that waits for the second opinion ([`crate::state::AppState::calls_wait`]).
    pub waits: bool,
}

/// The panel of the callsigns grows to this height (points) and scrolls beyond it: heading, the sort line and four rows of chips with
/// their spellings (eight callsigns in a panel of 240 points). Before R5c it was 96 and the second row was a sliver with no scrollbar (RU5-1).
pub const CALLS_MAX_HEIGHT: f32 = 300.0;
/// The panel of the callsigns takes at most this part of the height the window has left for it (the text is the one thing that must
/// stay readable in a small window beside the logger, RU6-1) and scrolls beyond it.
pub const CALLS_MAX_SHARE: f32 = 1.0 / 3.0;
/// ... but never less than this (the heading and the sort line; the chips scroll) while the window is that tall. T39.18: 84
/// left a 420-point window with about one line of text; the chips are reached by scrolling there.
pub const CALLS_MIN_HEIGHT: f32 = 40.0;

/// The height (points) the scroll area of the callsigns and the alarms may take of `available` points (RU6-1): a third of the
/// height, between [`CALLS_MIN_HEIGHT`] and [`CALLS_MAX_HEIGHT`].
pub fn calls_max_height(available: f32) -> f32 {
    (available * CALLS_MAX_SHARE).clamp(CALLS_MIN_HEIGHT, CALLS_MAX_HEIGHT)
}

/// The callsigns keep one whole row of chips under their heading and sort line in every window (S-3: a chip row cut in half looked
/// like an error; U16: the fade over a list of one half row made it worse); 72 points hold the heading, the sort line and that row.
pub const CALLS_ROW_MIN: f32 = 72.0;

/// The height of the callsigns' scroll area with `available` points left for it (S-3): a third of the height, never under
/// [`CALLS_ROW_MIN`].
pub fn calls_cap(available: f32) -> f32 {
    calls_max_height(available).max(CALLS_ROW_MIN)
}

/// Draws the panel; returns the text to copy when a chip or a spelling was clicked. The chips keep their places while the
/// pointer is on the list (and a moment after), see [`CallPanel::sync`].
pub fn show_calls(
    ui: &mut egui::Ui,
    panel: &mut CallPanel,
    calls: &[CallCandidate],
    cx: &PanelCtx,
) -> Option<String> {
    // the list is frozen under a pointer that moves or has just moved, and while a chip has the keyboard focus (UX38-11)
    let pointer = panel.area.is_some_and(|r| ui.rect_contains_pointer(r));
    let (now_s, still_s, down, wheel) = ui.input(|i| {
        let p = &i.pointer;
        let still_s = f64::from(p.time_since_last_movement());
        let wheel = i.smooth_scroll_delta() != egui::Vec2::ZERO;
        (i.time, still_s, p.any_down(), wheel)
    });
    if pointer && (down || wheel) {
        panel.touched_s = Some(now_s);
    }
    let still_s = panel.touched_s.map_or(still_s, |t| still_s.min(now_s - t));
    let over = pointer && FreezeHold::held_by(still_s, down) || panel.focus_on_chip;
    let capacity = if cx.chips_max == 0 {
        MAX_CALLS
    } else {
        cx.chips_max
    };
    panel.slots.ages = cx.ages.clone();
    let frozen = panel.sync(
        calls,
        cx.now_s,
        over,
        ui.input(|i| i.time),
        remove_after_s(cx.fade_end_s),
        capacity,
    );
    if frozen {
        // the changes that wait are shown once the hold is over, even with no new data
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(FREEZE_HOLD_S));
    }
    let mut copy = None;
    let mut chip_focus = false;
    // the list has callsigns, also when it is folded, and one more may come
    let waits = cx.waits && panel.slots().iter().any(|c| display_worthy(&c.text));
    // the heading of a card: 14 points (T51.4); the sort button stands at its right edge, not in a row of its own
    let head = egui::CollapsingHeader::new(
        egui::RichText::new(txt().calls_header).size(crate::theme::CARD_HEADING_PT),
    )
    .default_open(true)
    .show(ui, |ui| {
        if let Some(note) = cx.marks_note {
            ui.weak(note);
        }
        // nobody was heard, or the callsign of the first reading waits for the second opinion
        let empty = if cx.waits {
            txt().calls_wait
        } else {
            txt().none
        };
        if calls.is_empty() {
            ui.weak(empty);
            return;
        }
        // the chips are laid out in rows of the width of the panel, each chip whole: a group in a wrapping row does not wrap by
        // itself, so the row went out of the panel, the text beside it was wrapped for the wider area and the last chip broke
        // letter by letter (PD-1, PD-8, PR-2)
        let order: Vec<&CallCandidate> = panel
            .slots()
            .iter()
            .filter(|c| display_worthy(&c.text))
            .collect();
        if order.is_empty() {
            // every candidate is still too unknown to show: the same line as with none at all
            ui.weak(empty);
            return;
        }
        let jobs: Vec<(egui::text::LayoutJob, f32, bool)> = order
            .iter()
            .map(|c| {
                let mut label = chip_label(c, country_prefix(cx.cty, &c.text));
                if cx.worked.contains_key(&c.text) {
                    label.push_str(" · ");
                    label.push_str(crate::n1mm::WORKED_MARK);
                }
                let alpha = chip_alpha(cx.ages.of(c.t_last, cx.now_s), cx.fade_end_s);
                let own = !cx.my_call.is_empty() && c.text == cx.my_call;
                (chip_job(c, &label, own, cx.theme, alpha), alpha, own)
            })
            .collect();
        let widths: Vec<f32> = jobs
            .iter()
            .map(|(j, _, _)| ui.painter().layout_job(j.clone()).size().x + CHIP_PAD)
            .collect();
        let rows = chip_rows(&widths, ui.available_width(), ui.spacing().item_spacing.x);
        let alt_h = {
            let small = egui::TextStyle::Small.resolve(ui.style()).size;
            let font = egui::FontId::monospace(small);
            ui.ctx().fonts_mut(|f| f.row_height(&font))
        };
        // the room of the second spellings divides the rows, so there is no other gap
        ui.spacing_mut().item_spacing.y = 0.0;
        for row in rows {
            ui.horizontal_top(|ui| {
                for i in row {
                    let c = order[i];
                    let (job, alpha, _) = &jobs[i];
                    // each chip has its own id (its candidate's number), so the keyboard focus stays on the same chip when
                    // the list changes around it (UX38-11)
                    ui.push_id(c.id, |ui| {
                        ui.vertical(|ui| {
                            let r = egui::Frame::new()
                                .fill(faded(cx.theme.bg_widget, *alpha))
                                .stroke(egui::Stroke::NONE)
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(job.clone()).sense(egui::Sense::click()),
                                    )
                                });
                            let r = r
                                .inner
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(chip_tooltip(c, cx));
                            chip_focus |= r.has_focus();
                            crate::theme::focus_ring(ui, &r);
                            if r.clicked() {
                                copy = Some(c.text.clone());
                            }
                            // every chip keeps the room of a second spelling under it, as wide as the chip: when one comes, or goes, nothing
                            // moves, neither the next chip nor the text below the list (T67.46b)
                            let size = egui::vec2(r.rect.width() + 12.0, alt_h);
                            let (_, strip) = ui.allocate_space(size);
                            let mut strip_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(strip)
                                    .layout(egui::Layout::left_to_right(egui::Align::Min)),
                            );
                            strip_ui.set_clip_rect(strip.intersect(ui.clip_rect()));
                            for alt in chip_alternatives(c) {
                                let word = egui::RichText::new(&alt)
                                    .small()
                                    .monospace()
                                    .color(faded(cx.theme.alt, *alpha));
                                let label =
                                    egui::Label::new(word).extend().sense(egui::Sense::click());
                                let a = strip_ui
                                    .add(label)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                chip_focus |= a.has_focus();
                                if a.clicked() {
                                    copy = Some(alt);
                                }
                            }
                        })
                    });
                }
            });
        }
    });
    panel.focus_on_chip = chip_focus;
    if head.body_response.is_some() {
        let (title, tip) = match panel.sort {
            SortMode::Newest => (txt().sort_newest, txt().sort_tip),
            SortMode::Surest => (txt().sort_surest, txt().sort_tip),
        };
        let h = head.header_response.rect;
        let font = egui::TextStyle::Small.resolve(ui.style());
        let w = ui
            .painter()
            .layout_no_wrap(title.to_string(), font, egui::Color32::WHITE)
            .size()
            .x
            + 2.0 * ui.spacing().button_padding.x;
        let at = egui::Rect::from_min_size(
            egui::pos2(ui.max_rect().right() - w, h.top()),
            egui::vec2(w, h.height()),
        );
        let mut sort_ui = ui.new_child(egui::UiBuilder::new().max_rect(at));
        crate::theme::Theme::quiet_actions(&mut sort_ui);
        let r = sort_ui
            .add(egui::Button::new(egui::RichText::new(title).small()))
            .on_hover_text(tip);
        if r.clicked() {
            panel.set_sort(panel.sort.toggled());
        }
    }
    if waits {
        // painted after the heading: nothing moves when it comes and goes
        let h = head.header_response.rect;
        let font = egui::FontId::proportional(crate::theme::CARD_HEADING_PT);
        let dots = ui
            .painter()
            .layout_no_wrap("…".into(), font, cx.theme.text_dim);
        let size = egui::vec2(dots.size().x, h.height());
        let at = egui::Rect::from_min_size(h.right_top(), size);
        let r = ui.interact(at, ui.scope_id().with("calls-wait"), egui::Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, txt().calls_wait));
        r.on_hover_text(txt().calls_wait);
        let y = at.center().y - dots.size().y / 2.0;
        ui.painter()
            .galley(egui::pos2(at.left(), y), dots, cx.theme.text_dim);
    }
    crate::theme::focus_ring(ui, &head.header_response);
    // what is drawn, not the whole place for the list: below a short one is the text, where a pointer may rest for hours
    panel.area = Some(ui.min_rect().intersect(ui.clip_rect()));
    copy
}

/// The tooltip of a chip: Hz, confidence, the first and last time, the country and zones.
pub fn chip_tooltip(c: &CallCandidate, cx: &PanelCtx) -> String {
    let when = |t: f64| match cx.clock {
        Some(a) => crate::transcript::utc_hms(a.at(t)),
        None => crate::recording::mmss(t),
    };
    let mut tip = fill(
        txt().chip_tip,
        &[
            &format!("{:.0}", c.freq_max_hz),
            &format!("{:.2}", c.min_conf),
            &format!("{:.2}", c.mean_conf),
            &when(c.t_first),
            &when(c.t_last),
        ],
    );
    if !c.text.contains('?') {
        if let Some(place) = cx
            .cty
            .and_then(|t| crate::textpanel::call_place(t, &c.text))
        {
            tip.push('\n');
            tip.push_str(&place);
        }
    }
    if let Some(t) = cx.worked.get(&c.text) {
        tip.push('\n');
        tip.push_str(&crate::app::CwApp::worked_tip(*t));
    }
    if !c.alts.is_empty() {
        // under a short callsign not all of them may have room
        tip.push('\n');
        tip.push_str(&c.alts.join(", "));
    }
    if !c.matches.is_empty() {
        tip.push('\n');
        tip.push_str(&fill(txt().call_matches, &[&c.matches.join(", ")]));
    }
    tip.push('\n');
    tip.push_str(txt().call_click_tip);
    tip
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(
        text: &str,
        seen: u32,
        status: CallStatus,
        t_last: f64,
        min_conf: f32,
    ) -> CallCandidate {
        CallCandidate {
            id: 0,
            text: text.into(),
            min_conf,
            mean_conf: 0.95,
            seen,
            agree: seen,
            pos_conf: Vec::new(),
            t_first: 1.0,
            t_last,
            status,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 600.0,
            channel: 0,
        }
    }

    #[test]
    fn every_window_shows_one_whole_row_of_callsigns_and_a_tall_one_keeps_the_share() {
        // S-3, U16: the scroll area of the callsigns is at least 72 points (heading, sort line, one row) whatever the window height
        assert_eq!(calls_cap(100.0), CALLS_ROW_MIN);
        assert!((calls_cap(200.0) - 72.0).abs() < 1e-3);
        assert_eq!(calls_cap(5.0), CALLS_ROW_MIN);
        // a taller window keeps the share of the height
        assert!((calls_cap(450.0) - 150.0).abs() < 1e-3);
        assert!((calls_cap(5000.0) - CALLS_MAX_HEIGHT).abs() < 1e-3);
    }

    #[test]
    fn ctrl_shift_c_takes_the_contest_station_then_the_newest_complete_chip() {
        let calls = vec![
            cand("DL1ABC", 1, CallStatus::Unknown, 10.0, 0.9),
            cand("S5?B", 1, CallStatus::Unknown, 50.0, 0.4),
            cand("G3XYZ", 1, CallStatus::Unknown, 30.0, 0.9),
        ];
        // the newest chip with a `?` is skipped: the newest complete one is copied
        assert_eq!(newest_callable(&calls, None, "").as_deref(), Some("G3XYZ"));
        // in a contest the station of the exchange card comes first, when it is complete
        assert_eq!(
            newest_callable(&calls, Some("S52AB"), "").as_deref(),
            Some("S52AB")
        );
        assert_eq!(
            newest_callable(&calls, Some("S5?B"), "").as_deref(),
            Some("G3XYZ")
        );
        assert_eq!(newest_callable(&[], None, ""), None);
        // S-2: our own callsign (here the newest chip, in any case) is skipped, the one before it is copied
        let mut mine = calls.clone();
        mine.push(cand("sp9xyz", 1, CallStatus::Unknown, 90.0, 0.9));
        assert_eq!(
            newest_callable(&mine, None, "SP9XYZ").as_deref(),
            Some("G3XYZ")
        );
        assert_eq!(
            newest_callable(&mine, Some("SP9XYZ"), "SP9XYZ").as_deref(),
            Some("G3XYZ")
        );
        assert_eq!(newest_callable(&mine, None, ""), Some("sp9xyz".to_string()));
        assert_eq!(newest_callable(&[], Some(""), ""), None);
    }

    #[test]
    fn a_chip_fades_linearly_between_one_and_five_minutes() {
        assert_eq!(chip_alpha(0.0, FADE_END_S), 1.0);
        assert_eq!(chip_alpha(60.0, FADE_END_S), 1.0);
        assert!((chip_alpha(180.0, FADE_END_S) - 0.725).abs() < 1e-6);
        assert!((chip_alpha(300.0, FADE_END_S) - 0.45).abs() < 1e-6);
        assert!((chip_alpha(9999.0, FADE_END_S) - 0.45).abs() < 1e-6);
        assert_eq!(chip_alpha(-5.0, FADE_END_S), 1.0);
        assert_eq!(chip_alpha(f64::NAN, FADE_END_S), 1.0);
        // a longer fading time (setting): half way at 330 s when it ends at 600 s
        assert!((chip_alpha(330.0, 600.0) - 0.725).abs() < 1e-6);
        assert!((chip_alpha(600.0, 600.0) - 0.45).abs() < 1e-6);
        // a nonsense time (not after the start) fades at once instead of dividing by zero
        assert!((chip_alpha(61.0, 30.0) - 0.45).abs() < 1e-6);
    }

    #[test]
    fn newest_and_surest_orders() {
        let calls = vec![
            cand("AAA1A", 1, CallStatus::Unknown, 100.0, 0.9),
            cand("BBB2B", 3, CallStatus::Exact, 50.0, 0.7),
            cand("CCC3C", 3, CallStatus::Exact, 80.0, 0.9),
        ];
        let names = |m| {
            sort_calls(&calls, m)
                .iter()
                .map(|c| c.text.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(SortMode::Newest), vec!["AAA1A", "CCC3C", "BBB2B"]);
        assert_eq!(names(SortMode::Surest), vec!["CCC3C", "BBB2B", "AAA1A"]);
        assert_eq!(SortMode::Newest.toggled(), SortMode::Surest);
        assert_eq!(SortMode::Surest.toggled(), SortMode::Newest);
    }

    #[test]
    fn the_label_has_state_count_and_country() {
        let exact = cand("DL1ABC", 3, CallStatus::Exact, 1.0, 0.9);
        assert_eq!(chip_label(&exact, Some("DL")), "DL1ABC ✓ ×3 · DL");
        let partial = cand("DL?ABC", 1, CallStatus::Partial, 1.0, 0.4);
        assert_eq!(chip_label(&partial, None), "DL?ABC ≈");
        assert_eq!(
            chip_label(&cand("SP9ABC", 2, CallStatus::Unknown, 1.0, 0.9), None),
            "SP9ABC ×2"
        );
        assert_eq!(
            chip_label(&cand("SP9ABC", 1, CallStatus::Unknown, 1.0, 0.9), None),
            "SP9ABC"
        );
    }

    #[test]
    fn the_country_comes_from_the_table_only_for_a_complete_callsign() {
        let t = CtyTable::parse(
            "Poland:                   15:  28:  EU:   52.00:   -20.00:    -1.0:  SP:\n    SP,HF,SO,SQ,3Z;\n",
        )
        .unwrap();
        assert_eq!(country_prefix(Some(&t), "SP9XYZ"), Some("SP"));
        assert_eq!(country_prefix(Some(&t), "SP9?YZ"), None);
        assert_eq!(country_prefix(None, "SP9XYZ"), None);
        assert_eq!(country_prefix(Some(&t), "ZZ9ZZZ"), None);
    }

    #[test]
    fn the_alternatives_are_the_spellings_then_the_book_matches() {
        let mut c = cand("SP9A?C", 2, CallStatus::Partial, 1.0, 0.4);
        c.alts = vec!["SP9A6C".into()];
        c.matches = vec!["SP9ABC".into(), "SP9A6C".into()];
        assert_eq!(
            chip_alternatives(&c),
            vec!["SP9A6C".to_string(), "SP9ABC".to_string()]
        );
        let mut e = cand("SP9ABC", 2, CallStatus::Exact, 1.0, 0.9);
        e.matches = vec!["X".into()]; // matches are only for a partial candidate
        assert!(chip_alternatives(&e).is_empty());
    }

    #[test]
    fn fading_multiplies_the_opacity() {
        let c = faded(egui::Color32::from_rgb(10, 20, 30), 0.5);
        assert_eq!(c.a(), 128);
        assert_eq!(faded(egui::Color32::WHITE, 1.0), egui::Color32::WHITE);
        assert_eq!(faded(egui::Color32::WHITE, 0.0).a(), 0);
    }

    #[test]
    fn chips_are_put_in_rows_that_fit_the_panel() {
        assert_eq!(
            chip_rows(&[100.0, 100.0, 100.0], 250.0, 8.0),
            vec![vec![0, 1], vec![2]]
        );
        assert_eq!(
            chip_rows(&[100.0, 400.0, 50.0], 250.0, 8.0),
            vec![vec![0], vec![1], vec![2]],
            "a chip wider than the panel has its row"
        );
        assert!(chip_rows(&[], 250.0, 8.0).is_empty());
    }

    #[test]
    fn a_long_row_of_chips_wraps_to_the_width_of_the_panel_and_no_chip_breaks_inside() {
        // PD-8, PR-2, PD-1: with many chips the row went out of the panel (and the text beside it was wrapped for the wider area)
        // and the last chip broke letter by letter
        let theme = Theme::dark();
        let calls: Vec<CallCandidate> = [
            "DL1ABC", "SP9XYZ", "JA1ABC", "K3LR", "S52AB", "OK1ABC", "UA3XYZ", "G4XYZ", "W1AW",
            "3Y0J", "9A1A", "EA8ABC",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| cand(t, 3, CallStatus::Exact, 10.0 + i as f64, 0.9))
        .collect();
        for width in [300.0_f32, 450.0, 700.0] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            };
            let mut used = 0.0_f32;
            let mut out = ctx.run_ui(input, |ui| {
                let mut panel = CallPanel::default();
                let cx = PanelCtx {
                    worked: &Default::default(),
                    theme: &theme,
                    cty: None,
                    now_s: 20.0,
                    ages: &Default::default(),
                    my_call: "",
                    clock: None,
                    marks_note: None,
                    fade_end_s: 300.0,
                    chips_max: 0,
                    waits: false,
                };
                egui::ScrollArea::vertical().show(ui, |ui| {
                    show_calls(ui, &mut panel, &calls, &cx);
                    used = ui.min_rect().width();
                });
            });
            out.textures_delta.clear();
            assert!(
                used <= width + 1.0,
                "at {width} points the chips took {used}"
            );
            // no chip is taller than one line of its text: nothing broke inside
            let tall = out.shapes.iter().any(|s| {
                let r = s.shape.visual_bounding_rect();
                r.width() > 8.0 && r.width() < 40.0 && r.height() > 40.0
            });
            assert!(!tall, "a chip broke into letters at {width} points");
        }
    }

    #[test]
    fn eight_callsigns_in_a_panel_of_240_points_are_all_inside_the_height_of_the_panel() {
        // RU5-1: the rows after the first were cut off by a scroll area of 96 points; the whole panel is painted
        let theme = Theme::dark();
        let calls: Vec<CallCandidate> = [
            "DL1ABC", "K3LR", "S52AB", "OK1ABC", "G3XYZ", "F5ABC", "JA1XYZ", "SP9XYZ",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| cand(t, 3, CallStatus::Exact, 10.0 + i as f64, 0.9))
        .collect();
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(240.0, 900.0),
            )),
            ..Default::default()
        };
        let mut height = 0.0_f32;
        let mut out = ctx.run_ui(input, |ui| {
            let mut panel = CallPanel::default();
            let cx = PanelCtx {
                worked: &Default::default(),
                theme: &theme,
                cty: None,
                now_s: 20.0,
                ages: &Default::default(),
                my_call: "",
                clock: None,
                marks_note: None,
                fade_end_s: 300.0,
                chips_max: 0,
                waits: false,
            };
            let top = ui.min_rect().bottom();
            show_calls(ui, &mut panel, &calls, &cx);
            height = ui.min_rect().bottom() - top;
        });
        out.textures_delta.clear();
        // T51.4: the sort button stands at the heading of the card (outside this measure), so the rows are what is measured here
        assert!(height > 40.0, "something was painted: {height}");
        assert!(
            height <= CALLS_MAX_HEIGHT,
            "eight callsigns need {height} points, the panel has {CALLS_MAX_HEIGHT}"
        );
    }

    /// T67.16: while a callsign of the first reading waits for the second opinion, an empty list says so, and a list with callsigns has a pale ellipsis after
    /// its heading, which moves nothing.
    #[test]
    fn a_list_that_waits_for_the_second_opinion_says_so_and_moves_nothing() {
        let theme = Theme::dark();
        let calls = [cand("DL1ABC", 3, CallStatus::Exact, 10.0, 0.9)];
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 600.0));
        let draw_in = |ctx: &egui::Context, calls: &[CallCandidate], waits: bool, events| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let cx = PanelCtx {
                    worked: &Default::default(),
                    theme: &theme,
                    cty: None,
                    now_s: 20.0,
                    ages: &Default::default(),
                    my_call: "",
                    clock: None,
                    marks_note: None,
                    fade_end_s: 300.0,
                    chips_max: 0,
                    waits,
                };
                show_calls(ui, &mut CallPanel::default(), calls, &cx);
            });
            out.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Text(t) => Some((t.pos, t.galley.text().to_string())),
                _ => None,
            };
            out.shapes.iter().filter_map(text).collect::<Vec<_>>()
        };
        let draw = |calls: &[CallCandidate], waits: bool| {
            draw_in(&egui::Context::default(), calls, waits, Vec::new())
        };
        let has = |texts: &[(egui::Pos2, String)], t: &str| texts.iter().any(|x| x.1 == t);
        let (nobody, waiting) = (draw(&[], false), draw(&[], true));
        assert!(has(&nobody, txt().none) && !has(&nobody, txt().calls_wait));
        assert!(has(&waiting, txt().calls_wait) && !has(&waiting, txt().none));
        assert!(!has(&waiting, "…"));
        // one that is too unknown to show is like none
        let unknown = [cand("D???B", 1, CallStatus::Unknown, 10.0, 0.9)];
        assert!(has(&draw(&unknown, true), txt().calls_wait));
        let (plain, mut more) = (draw(&calls, false), draw(&calls, true));
        let dots = more.iter().position(|t| t.1 == "…").unwrap();
        let (at, _) = more.remove(dots);
        assert_eq!(plain, more);
        let heading = plain.iter().find(|t| t.1 == txt().calls_header).unwrap();
        assert!(at.x > heading.0.x && (at.y - heading.0.y).abs() < 6.0);
        // a folded list has it too
        let ctx = egui::Context::default();
        draw_in(&ctx, &calls, true, Vec::new());
        let at = heading.0 + egui::vec2(4.0, 4.0);
        for pressed in [true, false] {
            let click = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw_in(
                &ctx,
                &calls,
                true,
                vec![egui::Event::PointerMoved(at), click],
            );
        }
        // (it takes a moment to fold)
        (0..40).for_each(|_| drop(draw_in(&ctx, &calls, true, Vec::new())));
        let folded = draw_in(&ctx, &calls, true, Vec::new());
        let chip = folded.iter().any(|t| t.1.contains("DL1ABC"));
        assert!(!chip && has(&folded, "…"), "{folded:?}");
    }

    fn numbered(id: u32, text: &str, seen: u32, t_last: f64) -> CallCandidate {
        let mut c = cand(text, seen, CallStatus::Exact, t_last, 0.9);
        c.id = id;
        c
    }

    fn names(panel: &CallPanel) -> Vec<String> {
        panel.slots().iter().map(|c| c.text.clone()).collect()
    }

    fn run_panel(
        ctx: &egui::Context,
        theme: &Theme,
        panel: &mut CallPanel,
        calls: &[CallCandidate],
        now_s: f64,
    ) {
        run_panel_with(ctx, theme, panel, calls, now_s, Vec::new());
    }

    fn run_panel_with(
        ctx: &egui::Context,
        theme: &Theme,
        panel: &mut CallPanel,
        calls: &[CallCandidate],
        now_s: f64,
        events: Vec<egui::Event>,
    ) {
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let cx = PanelCtx {
                worked: &Default::default(),
                theme,
                cty: None,
                now_s,
                ages: &Default::default(),
                my_call: "",
                clock: None,
                marks_note: None,
                fade_end_s: 300.0,
                chips_max: 0,
                waits: false,
            };
            show_calls(ui, panel, calls, &cx);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn new_chips_and_changed_counts_do_not_move_the_chips() {
        // T38.17: a new station comes at the end, a count that grows changes the chip, not its place
        let theme = Theme::dark();
        let ctx = egui::Context::default();
        let mut panel = CallPanel::default();
        run_panel(
            &ctx,
            &theme,
            &mut panel,
            &[numbered(2, "BBB2B", 1, 20.0), numbered(1, "AAA1A", 1, 10.0)],
            20.0,
        );
        assert_eq!(names(&panel), ["BBB2B", "AAA1A"]);
        run_panel(
            &ctx,
            &theme,
            &mut panel,
            &[
                numbered(3, "CCC3C", 1, 30.0),
                numbered(2, "BBB2B", 5, 20.0),
                numbered(1, "AAA1A", 1, 10.0),
            ],
            30.0,
        );
        assert_eq!(names(&panel), ["BBB2B", "AAA1A", "CCC3C"]);
        assert_eq!(panel.slots()[0].seen, 5);
    }

    #[test]
    fn a_pointer_at_rest_does_not_keep_an_empty_list_empty() {
        // the pointer stood where the first chip came, or on the text below the list, and the list said "none" as long as it stayed there
        let theme = Theme::dark();
        let calls = |n: u32| -> Vec<CallCandidate> {
            let text = ["AAA1A", "BBB2B"];
            let one = |id: u32| numbered(id, text[id as usize - 1], 1, 10.0);
            (1..=n).rev().map(one).collect()
        };
        let shown = |y: f32| -> [usize; 3] {
            let ctx = egui::Context::default();
            let mut panel = CallPanel::default();
            [0, 1, 2].map(|n| {
                for _ in 0..2 {
                    let at = egui::pos2(60.0, y);
                    let events = vec![egui::Event::PointerMoved(at)];
                    run_panel_with(&ctx, &theme, &mut panel, &calls(n), 10.0, events);
                }
                panel.slots().len()
            })
        };
        assert_eq!(
            shown(30.0),
            [0, 1, 1],
            "on the list: the chip there is held"
        );
        assert_eq!(shown(400.0), [0, 1, 2], "on the text below the list");
        // a Clear with the pointer on the list
        let mut panel = CallPanel::default();
        panel.sync(&calls(2), 10.0, true, 0.0, 300.0, 12);
        assert!(!panel.sync(&[], 10.0, true, 0.1, 300.0, 12));
        assert!(panel.slots().is_empty());
    }

    #[test]
    fn a_row_of_chips_without_other_spellings_takes_one_line() {
        // the heading and three rows fit into the third of a window of 700 points that the list has (about 140 points)
        let theme = Theme::dark();
        let height = |n: u32, alts: &[&str]| {
            let ctx = egui::Context::default();
            let mut panel = CallPanel::default();
            let one = |id: u32| {
                let mut c = numbered(id, &format!("SP{id}QTH"), 1, 10.0);
                c.alts = alts.iter().map(|a| a.to_string()).collect();
                c
            };
            let calls: Vec<CallCandidate> = (1..=n).rev().map(one).collect();
            for _ in 0..2 {
                run_panel_with(&ctx, &theme, &mut panel, &calls, 10.0, Vec::new());
            }
            panel.area.unwrap().height()
        };
        let one = height(1, &[]);
        let nine = height(9, &[]);
        assert!(nine >= one + 40.0, "three rows: {one} {nine}");
        assert!(nine <= 130.0, "{one} {nine}");
        // T67.46b: the room of a second spelling is kept from the start, so what stands below the list does not move when one comes
        for n in [1, 9] {
            let with = height(n, &["SP1QTE", "SP1QTI"]);
            assert_eq!(with, height(n, &[]), "{n} chips");
        }
    }

    /// T67.46b: the strip under a short callsign cuts two second spellings, so the tip names them all; without them it has no such line.
    #[test]
    fn t6746b_the_tip_of_a_short_callsign_names_all_its_spellings() {
        let cx = PanelCtx {
            worked: &Default::default(),
            theme: &Theme::dark(),
            cty: None,
            now_s: 20.0,
            ages: &Default::default(),
            my_call: "",
            clock: None,
            marks_note: None,
            fade_end_s: 300.0,
            chips_max: 0,
            waits: false,
        };
        let mut c = cand("K1A", 1, CallStatus::Unknown, 10.0, 0.9);
        let none = chip_tooltip(&c, &cx);
        c.alts = vec!["SP9XYA".into(), "SP9XYB".into()];
        let both = chip_tooltip(&c, &cx);
        assert!(
            both.lines().any(|l| l == "SP9XYA, SP9XYB") && !none.contains("SP9"),
            "{both}"
        );
        assert_eq!(both.lines().count(), none.lines().count() + 1);
    }

    #[test]
    fn a_pointer_that_rests_on_the_list_lets_it_go_on() {
        let theme = Theme::dark();
        let calls = [numbered(2, "BBB2B", 1, 11.0), numbered(1, "AAA1A", 1, 10.0)];
        let ctx = egui::Context::default();
        let mut panel = CallPanel::default();
        let at = |x: f32| vec![egui::Event::PointerMoved(egui::pos2(x, 30.0))];
        run_panel_with(&ctx, &theme, &mut panel, &calls[1..], 10.0, at(60.0));
        // the frames of a headless run are 1/60 s apart
        let mut frames = |calls: &[CallCandidate], seconds: f64, moves: bool| {
            for k in 0..(seconds * 60.0) as u32 {
                let events = moves.then(|| at(60.0 + (k % 2) as f32));
                let events = events.unwrap_or_default();
                run_panel_with(&ctx, &theme, &mut panel, calls, 10.0, events);
            }
            panel.slots().len()
        };
        assert_eq!(frames(&calls, 5.0, true), 1, "it moves: held");
        assert_eq!(frames(&calls, 2.8, false), 1, "at rest for a moment");
        assert_eq!(frames(&calls, 0.4, false), 2, "at rest: the list goes on");
        // a click counts as a movement
        let click = |pressed| {
            let (pos, button) = (egui::pos2(60.0, 30.0), egui::PointerButton::Primary);
            let modifiers = egui::Modifiers::default();
            vec![egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            }]
        };
        for pressed in [true, false] {
            run_panel_with(&ctx, &theme, &mut panel, &calls, 10.0, click(pressed));
        }
        let mut more = calls.to_vec();
        more.insert(0, numbered(3, "CCC3C", 1, 12.0));
        for (frames, want) in [(160, 2), (30, 3)] {
            for _ in 0..frames {
                run_panel_with(&ctx, &theme, &mut panel, &more, 10.0, Vec::new());
            }
            assert_eq!(panel.slots().len(), want, "{frames} frames after a click");
        }
        assert!(FreezeHold::held_by(60.0, true), "a pressed button holds it");
    }

    #[test]
    fn a_frozen_panel_keeps_its_chips_until_the_thaw() {
        let mut panel = CallPanel::default();
        let before = [numbered(1, "AAA1A", 1, 10.0)];
        assert!(!panel.sync(&before, 10.0, false, 0.0, 300.0, 12));
        // the pointer is on the list: the newcomer and the changed text wait
        let after = [numbered(2, "BBB2B", 1, 11.0), numbered(1, "AAA1A", 1, 10.0)];
        assert!(panel.sync(&after, 11.0, true, 1.0, 300.0, 12));
        assert_eq!(names(&panel), ["AAA1A"]);
        // the hold after the pointer left: still frozen
        assert!(panel.sync(&after, 11.0, false, 2.0, 300.0, 12));
        assert_eq!(names(&panel), ["AAA1A"]);
        // thawed: the queued change is applied
        assert!(!panel.sync(&after, 11.0, false, 3.0, 300.0, 12));
        assert_eq!(names(&panel), ["AAA1A", "BBB2B"]);
    }

    #[test]
    fn a_smaller_chip_count_while_frozen_waits_for_the_thaw() {
        // T38.17: the list is frozen; the count went down: nothing is removed until the thaw, then the least recent chip goes
        let mut panel = CallPanel::default();
        let three = [
            numbered(3, "CCC3C", 1, 30.0),
            numbered(2, "BBB2B", 1, 20.0),
            numbered(1, "AAA1A", 1, 10.0),
        ];
        assert!(!panel.sync(&three, 30.0, false, 0.0, 300.0, 12));
        assert!(panel.sync(&three, 30.0, true, 1.0, 300.0, 2));
        assert_eq!(names(&panel), ["CCC3C", "BBB2B", "AAA1A"]);
        assert!(!panel.sync(&three, 30.0, false, 5.0, 300.0, 2));
        assert_eq!(names(&panel), ["CCC3C", "BBB2B"]);
    }

    #[test]
    fn a_silent_chip_goes_after_the_fade_time_but_not_during_a_freeze() {
        let mut panel = CallPanel::default();
        let both = [
            numbered(2, "BBB2B", 1, 100.0),
            numbered(1, "AAA1A", 1, 10.0),
        ];
        panel.sync(&both, 100.0, false, 0.0, 300.0, 12);
        // AAA1A silent for 301 s, but the pointer is on the list: it stays
        let later = [numbered(2, "BBB2B", 1, 100.0)];
        assert!(panel.sync(&later, 311.0, true, 1.0, 300.0, 12));
        assert_eq!(names(&panel), ["BBB2B", "AAA1A"]);
        // thawed: it goes
        assert!(!panel.sync(&later, 311.0, false, 5.0, 300.0, 12));
        assert_eq!(names(&panel), ["BBB2B"]);
    }

    #[test]
    fn the_sort_button_sets_the_places_once() {
        let mut panel = CallPanel::default();
        panel.sync(
            &[
                numbered(3, "CCC3C", 3, 80.0),
                numbered(2, "BBB2B", 3, 50.0),
                numbered(1, "AAA1A", 1, 100.0),
            ],
            100.0,
            false,
            0.0,
            300.0,
            12,
        );
        assert_eq!(names(&panel), ["CCC3C", "BBB2B", "AAA1A"]);
        panel.set_sort(panel.sort.toggled());
        assert_eq!(panel.sort, SortMode::Surest);
        assert_eq!(names(&panel), ["CCC3C", "BBB2B", "AAA1A"]);
        panel.set_sort(SortMode::Newest);
        assert_eq!(names(&panel), ["AAA1A", "CCC3C", "BBB2B"]);
    }
}
