//! The "Radar" card of the Contest area (M50, T50.1 and T50.2): the stations of the received slice, CW and RTTY on equal terms, with
//! the pitch, the callsign (and how sure it is), the speed or the baud rate and shift, the level, the age of the last reading and the
//! phase of the newest transmission with what it is read from. The rows come from [`cw_lang::radar::RadarBoard`]; the page draws the
//! same rows (`web/radar.js`). The card shows observations: nothing here says who answered whom, and a phase that is a supposition
//! says so.

use crate::cards::ago_text;
use crate::strings::{fill, s as txt};
use crate::theme::Theme;
use cw_lang::radar::{
    ForecastView, Freshness, PhaseKind, PhaseSource, RadarCall, RadarMode, RadarRow,
};
use cw_lang::sap::{ActionKind, Group, Profile, Reason, ReasonKind, SapView, Score, Strategy};

/// The words of one row, as the page words them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowTexts {
    /// The shape of the freshness (a shape besides the colour).
    pub mark: &'static str,
    /// The word of the freshness (the tooltip of the mark).
    pub fresh_word: &'static str,
    /// `1234 Hz`.
    pub freq: String,
    /// The callsign, `?` after it when it is not sure, a dash when there is none.
    pub call: String,
    /// `24 WPM`, or `45,45 Bd / 170 Hz` for RTTY.
    pub rate: String,
    /// `15,5 dB`, a dash when there is no reading.
    pub level: String,
    /// The age, with the word "gone" before it for a closed row.
    pub age: String,
    /// The phase and what it is read from, `None` when no phase is sure.
    pub phase: Option<PhaseTexts>,
    /// The end of the text, shown when no phase is sure.
    pub tail: String,
    /// `3 of 40 characters unsure`, `None` when nothing is doubtful.
    pub doubt: Option<String>,
}

/// The phase line of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhaseTexts {
    /// The phase (with "now" while the transmission goes on).
    pub head: String,
    /// "fact: from the words" or "supposition: ...".
    pub how: String,
    /// The words it is read from.
    pub quote: String,
    /// A supposition (the closing); drawn in the warning colour.
    pub guess: bool,
}

/// The shape of a freshness and the word of it.
pub fn freshness_mark(f: Freshness, closed: bool) -> (&'static str, &'static str) {
    let t = txt();
    if closed {
        return ("×", t.radar_closed);
    }
    match f {
        Freshness::Live => ("●", t.radar_live),
        Freshness::Recent => ("◐", t.radar_recent),
        Freshness::Old => ("○", t.radar_old),
        Freshness::Stopped => ("■", t.radar_stopped),
    }
}

/// The text of the callsign of a row.
pub fn call_text(call: Option<&RadarCall>) -> String {
    match call {
        None => "—".to_string(),
        Some(c) if c.uncertain => format!("{}?", c.text),
        Some(c) => c.text.clone(),
    }
}

/// `x` with at most two decimals, the decimal mark of the language of the window.
fn decimal(x: f64) -> String {
    let mut s = format!("{:.2}", (x * 100.0).round() / 100.0);
    while s.contains('.') && (s.ends_with('0') || s.ends_with('.')) {
        s.pop();
    }
    if crate::strings::lang().decimal_comma() {
        s = s.replace('.', ",");
    }
    s
}

/// The speed of a CW row, the baud rate and shift of an RTTY row.
pub fn rate_text(r: &RadarRow) -> String {
    match r.mode {
        RadarMode::Rtty => {
            let baud = r.baud.map_or("—".to_string(), |b| decimal(f64::from(b)));
            let shift = r
                .shift_hz
                .map_or("—".to_string(), |s| format!("{}", s.round()));
            format!("{baud} Bd / {shift} Hz")
        }
        RadarMode::Cw => r
            .wpm
            .map_or("— WPM".to_string(), |w| format!("{} WPM", w.round())),
    }
}

/// The level of a row.
pub fn level_text(r: &RadarRow) -> String {
    r.snr_db.map_or("— dB".to_string(), |v| {
        format!("{} dB", crate::learn_ui::one_decimal(f64::from(v)))
    })
}

pub(crate) fn phase_word(k: PhaseKind) -> &'static str {
    let t = txt();
    match k {
        PhaseKind::Cq => t.radar_phase_cq,
        PhaseKind::Exchange => t.radar_phase_exchange,
        PhaseKind::Repeat => t.radar_phase_repeat,
        PhaseKind::Closing => t.radar_phase_closing,
    }
}

fn source_word(s: PhaseSource) -> &'static str {
    let t = txt();
    match s {
        PhaseSource::Words => t.radar_src_words,
        PhaseSource::Automaton => t.radar_src_automaton,
        PhaseSource::WordsAndStation => t.radar_src_station,
    }
}

/// The words of a row.
pub fn row_texts(r: &RadarRow) -> RowTexts {
    let t = txt();
    let closed = r.closed_for_s.is_some();
    let (mark, fresh_word) = freshness_mark(r.freshness, closed);
    let age_s = if closed { r.closed_for_s } else { r.age_s };
    let age = age_s.map_or(String::new(), |a| ago_text(a.floor()));
    let age = if closed {
        format!("{} · {age}", t.radar_closed)
    } else {
        age
    };
    let phase = r.phase.as_ref().map(|p| {
        let guess = p.kind.is_supposition();
        let head = if p.ongoing {
            format!("{} · {}", phase_word(p.kind), t.radar_ongoing)
        } else {
            phase_word(p.kind).to_string()
        };
        PhaseTexts {
            head,
            how: format!(
                "{}: {}",
                if guess { t.radar_guess } else { t.radar_fact },
                source_word(p.source)
            ),
            quote: fill(t.quoted, &[&p.quote]),
            guess,
        }
    });
    RowTexts {
        mark,
        fresh_word,
        freq: format!("{} Hz", r.freq_hz.round()),
        call: call_text(r.call.as_ref()),
        rate: rate_text(r),
        level: level_text(r),
        age,
        phase,
        tail: r.tail.clone(),
        doubt: r
            .doubt
            .filter(|d| d.unsure > 0)
            .map(|d| fill(t.radar_doubt, &[&d.unsure.to_string(), &d.of.to_string()])),
    }
}

/// The line of an empty card: waiting for a signal while the receiver runs, that it is being opened, else "not listening" (T57.1, D7).
/// `now`: whether something is received, and what is said of a start that is under way.
pub fn none_text(now: (bool, Option<&'static str>)) -> &'static str {
    match now {
        (_, Some(starts)) => starts,
        (true, None) => txt().stations_none,
        (false, None) => txt().radar_idle,
    }
}

/// The summary of the card (what the folded card shows in place of the rows); `now` as in [`none_text`].
pub fn summary_text(rows: usize, now: (bool, Option<&'static str>)) -> String {
    if rows == 0 {
        none_text(now).to_string()
    } else {
        fill(txt().radar_summary, &[&rows.to_string()])
    }
}

/// The words of Smart S&P for one row (T50.3): the group, the reasons (each a fact or a supposition) and what to keep in mind. The points and their
/// components order the queue and are not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SapTexts {
    /// The word of the group (`window to call`, `get ready`, `watch`).
    pub head: String,
    /// The group, for the colour.
    pub group: Group,
    /// The time left of the window to call (`6 s left`), only in the window group (T50.10, P1); it stands apart from the head so that the
    /// line may break before the time.
    pub left: Option<String>,
    /// The reasons with whether each is a fact.
    pub reasons: Vec<(String, bool)>,
    /// The notes: what speaks against the station or leaves it open.
    pub caveats: Vec<String>,
}

/// A number of a reason as a whole number (a dash when it is not there).
fn whole(v: Option<f32>) -> String {
    v.map_or("—".to_string(), |x| format!("{}", x.round() as i64))
}

/// The words of a reason.
pub fn reason_text(r: &Reason) -> String {
    let t = txt();
    match r.kind {
        ReasonKind::CqEnded => t.sap_r_cq_ended.to_string(),
        ReasonKind::CqGoing => t.sap_r_cq_going.to_string(),
        ReasonKind::Ending => t.sap_r_ending.to_string(),
        ReasonKind::Exchange => t.sap_r_exchange.to_string(),
        ReasonKind::Repeat => t.sap_r_repeat.to_string(),
        ReasonKind::TempoOk => fill(t.sap_r_tempo_ok, &[&whole(r.value)]),
        ReasonKind::TempoFast => fill(t.sap_r_tempo_fast, &[&whole(r.value)]),
        ReasonKind::TempoSlow => fill(t.sap_r_tempo_slow, &[&whole(r.value)]),
        ReasonKind::Strong | ReasonKind::Weak => {
            let db = r.value.map_or("—".to_string(), |v| {
                crate::learn_ui::one_decimal(f64::from(v))
            });
            fill(
                if r.kind == ReasonKind::Strong {
                    t.sap_r_strong
                } else {
                    t.sap_r_weak
                },
                &[&db],
            )
        }
        ReasonKind::TextClean => t.sap_r_text_clean.to_string(),
        ReasonKind::CqRepeat => fill(t.sap_r_cq_repeat, &[&whole(r.value)]),
        ReasonKind::CallSure => t.sap_r_call_sure.to_string(),
        ReasonKind::CallUnsure => t.sap_r_call_unsure.to_string(),
        ReasonKind::CallNone => t.sap_r_call_none.to_string(),
        ReasonKind::Doubt => fill(t.sap_r_doubt, &[&whole(r.value)]),
        ReasonKind::NoData => t.sap_r_no_data.to_string(),
    }
}

/// The word of a group.
pub fn group_word(g: Group) -> &'static str {
    let t = txt();
    match g {
        Group::Window => t.sap_group_window,
        Group::Prepare => t.sap_group_prepare,
        Group::Watch => t.sap_group_watch,
    }
}

/// The words of the time left of the window to call of a score (`None` outside the window group).
pub fn left_text(s: &Score) -> Option<String> {
    s.window_left_s
        .map(|n| fill(txt().sap_window_left, &[&n.to_string()]))
}

/// The words of the score of a row; `None` for a row that is outside the scoring (closed, old, stopped).
pub fn sap_texts(s: &Score) -> Option<SapTexts> {
    if s.outside.is_some() {
        return None;
    }
    Some(SapTexts {
        head: group_word(s.group).to_string(),
        group: s.group,
        left: left_text(s),
        reasons: s.reasons.iter().map(|r| (reason_text(r), r.fact)).collect(),
        caveats: s.caveats.iter().map(reason_text).collect(),
    })
}

/// The words of a forecast: `probable end in 4-7 s` (the interval of whole seconds; one number when the two are the same).
pub fn forecast_text(f: &ForecastView) -> String {
    let span = if f.from_s >= f.to_s {
        f.to_s.to_string()
    } else {
        format!("{}\u{2013}{}", f.from_s, f.to_s)
    };
    fill(txt().fc_label, &[&span])
}

/// What the card did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RadarOut {
    /// The new folded state when the header was clicked.
    pub collapsed: Option<bool>,
    /// The new preferences of Smart S&P when the speed or the strategy was changed.
    pub profile: Option<Profile>,
    /// An action of the queue (T50.4) with the station it was meant for, taken from the view the card was drawn from.
    pub act: Option<(ActionKind, Option<u32>)>,
    /// The new state of the switch of the forecast of the end of a QSO (T50.5) when it was clicked.
    pub forecast: Option<bool>,
    /// The new state of the folded scoring settings (T50.10, P2) when their header was clicked.
    pub settings_open: Option<bool>,
    /// The station outside the queue the card shows, with the choice of the queue it was clicked under (`None`: the map was not drawn).
    pub focus: Option<(Option<u32>, Option<u32>)>,
}

/// Draws the card: a header that folds it (with the number of stations beside the title) and the rows.
#[allow(clippy::too_many_arguments)]
pub fn show_radar(
    ui: &mut egui::Ui,
    rows: &[RadarRow],
    sap: &SapView,
    forecasts: &[ForecastView],
    forecast_on: bool,
    collapsed: bool,
    settings_open: bool,
    rtty_receiver: bool,
    now: (bool, Option<&'static str>),
    rows_max_h: Option<f32>,
    map: &crate::radar_map_ui::MapOpts,
    theme: &Theme,
) -> RadarOut {
    let mut profile = sap.profile;
    let mut forecast_switch = forecast_on;
    let mut settings_click = None;
    let mut map_out = RadarOut::default();
    let mut body = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        // the new look (M66, the mock-up "A · Pas widma"): the map, the details card, the list, then the settings (the buttons of
        // the queue stand over the exchange card: `cards::show_queue_strip`); the places of the queue are the pins and the lines that carry a mark
        if !rows.is_empty() {
            map_out = crate::radar_map_ui::show_map_look(
                ui, rows, sap, forecasts, map, theme, rows_max_h,
            );
            ui.add_space(4.0);
            let own_tempo = cw_lang::sap::own_tempo_applies(rows, rtty_receiver);
            let settings = egui::CollapsingHeader::new(txt().sap_settings)
                .id_salt("radar-settings")
                .open(Some(settings_open))
                .show(ui, |ui| {
                    show_profile(ui, &mut profile, own_tempo);
                    ui.checkbox(&mut forecast_switch, txt().fc_setting)
                        .on_hover_text(txt().fc_setting_tip);
                });
            crate::theme::focus_ring(ui, &settings.header_response);
            if settings.header_response.clicked() {
                settings_click = Some(!settings_open);
            }
            return;
        }
        // no station yet: the settings as one folded line, then "none" (the map comes with the first station)
        let own_tempo = cw_lang::sap::own_tempo_applies(rows, rtty_receiver);
        let settings = egui::CollapsingHeader::new(txt().sap_settings)
            .id_salt("radar-settings")
            .open(Some(settings_open))
            .show(ui, |ui| {
                show_profile(ui, &mut profile, own_tempo);
                ui.checkbox(&mut forecast_switch, txt().fc_setting)
                    .on_hover_text(txt().fc_setting_tip);
            });
        crate::theme::focus_ring(ui, &settings.header_response);
        if settings.header_response.clicked() {
            settings_click = Some(!settings_open);
        }
        ui.weak(none_text(now));
    };
    let fold_clicked = {
        // the heading of the page: the title in bold at the left, the number of
        // stations and the fold button at the right edge
        let mut clicked = false;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 0.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(txt().radar_title)
                        .strong()
                        .size(crate::theme::CARD_HEADING_PT),
                )
                .on_hover_text(txt().radar_tip);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let what = if collapsed {
                        txt().radar_expand
                    } else {
                        txt().radar_collapse
                    };
                    let b = ui.add(
                        egui::Button::new(if collapsed { "\u{25b8}" } else { "\u{25be}" })
                            .min_size(egui::vec2(28.0, 0.0)),
                    );
                    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, what));
                    crate::theme::focus_ring(ui, &b);
                    clicked = b.on_hover_text(what).clicked();
                    // cut where the title leaves no room (the pointer shows it whole, and an open card says it below): a longer
                    // line made the whole side panel wider than its setting
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(summary_text(rows.len(), now))
                                .size(f32::from(theme.caption_pt))
                                .color(theme.text_dim),
                        )
                        .truncate(),
                    );
                });
            },
        );
        // under the heading, so that a folded card shows it too
        if sap.queue.lost.is_some() {
            ui.label(egui::RichText::new(txt().sap_q_lost).color(theme.warn));
        }
        if !collapsed {
            body(ui);
        }
        clicked
    };
    RadarOut {
        collapsed: fold_clicked.then_some(!collapsed),
        profile: (profile != sap.profile).then_some(profile),
        act: map_out.act,
        forecast: (forecast_switch != forecast_on).then_some(forecast_switch),
        settings_open: settings_click,
        focus: map_out.focus,
    }
}

/// The mark of a place of the queue as it is written beside a row and on the waterfall: `[1]`, `[P]`.
pub fn queue_mark(tag: &str) -> String {
    format!("[{tag}]")
}

/// The queue "Next Best Station" (T50.4): up to three proposals and the pinned station, with the buttons. A click on an entry chooses it;
/// the buttons act on the choice. Nothing of it reaches the radio or the log.
///
/// Only the buttons, five in a row on targets of 44 points with the key under the word (the places of the queue are the pins and the lines of the
/// map, M66); in a `low` window each is one line with the key after the word (FUNC2.9). The note of a lost station stands in the Radar card: here it pushed the cards down for the 10 s it stands.
pub fn show_queue(
    ui: &mut egui::Ui,
    sap: &SapView,
    low: bool,
    theme: &Theme,
) -> Option<(ActionKind, Option<u32>)> {
    let q = &sap.queue;
    let mut act = None;
    let mut places: Vec<u32> = Vec::new();
    places.extend(q.pinned);
    places.extend(q.slots.iter().copied());
    {
        let pinned_now = q.selected.is_some() && q.selected == q.pinned;
        let has = q.selected.is_some();
        // the sound of the radio has no such station (FUNC2.12)
        let far = q.selected.is_some_and(crate::ears::is_far);
        let pin = if pinned_now {
            txt().sap_q_unpin
        } else {
            txt().sap_q_pin
        };
        let buttons = [
            (!places.is_empty(), txt().sap_q_next, "N", ActionKind::Next),
            (has, pin, "F", ActionKind::TogglePin),
            (has, txt().sap_q_skip, "K", ActionKind::Skip),
            (has && !far, txt().sap_q_listen, "H", ActionKind::Listen),
            (q.can_back, txt().sap_q_back, "B", ActionKind::Back),
        ];
        // five buttons in one row where their words fit, else whole buttons go to the next row and each row fills the width: a word is
        // never shrunk or cut (T66.10; the page: flex with `nowrap` words)
        let gap = 3.0;
        let line = |w: &str, key: &str| {
            if low {
                format!("{w} {key}")
            } else {
                w.to_string()
            }
        };
        let word = |w: &str| {
            ui.painter()
                .layout_no_wrap(
                    w.to_string(),
                    egui::FontId::proportional(KEY_WORD_PT),
                    theme.text,
                )
                .size()
                .x
        };
        // the pin button is as wide as the wider of its two words: a pin or an unpin changed the number of rows in German
        let natural: Vec<f32> = buttons
            .iter()
            .map(|b| match b.3 {
                ActionKind::TogglePin => {
                    word(&line(txt().sap_q_pin, b.2)).max(word(&line(txt().sap_q_unpin, b.2)))
                        + KEY_PAD
                }
                _ => word(&line(b.1, b.2)) + KEY_PAD,
            })
            .collect();
        let rows = flow_rows(&natural, ui.available_width(), gap);
        let mut it = buttons.into_iter();
        ui.spacing_mut().item_spacing.y = gap;
        for row in rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for w in row {
                    let Some((on, text, key, kind)) = it.next() else {
                        break;
                    };
                    let size = egui::vec2(
                        w,
                        if low {
                            LOW_KEY_H
                        } else {
                            crate::theme::TOUCH_MIN
                        },
                    );
                    let under = (!low).then_some(key);
                    let tip = if far && kind == ActionKind::Listen {
                        format!("{key}  ·  {}", txt().ears_listen)
                    } else {
                        format!("{key}  ·  {text}  ·  {}", txt().sap_q_tip)
                    };
                    if key_button(ui, on, &line(text, key), under, size, theme)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        act = Some((kind, None));
                    }
                }
            });
        }
    }
    act
}

/// The height of a button of the queue in a low window (points).
pub const LOW_KEY_H: f32 = 28.0;
/// The size of the word of a button of the queue in the new look (points; the page: 12 px).
pub const KEY_WORD_PT: f32 = 12.0;
/// The room around the word of a button of the queue (points): its natural width is the word and this.
pub const KEY_PAD: f32 = 8.0;

/// The rows of buttons of natural widths `widths` in the width `available` with `gap` between them: as many whole buttons in a row as fit, in
/// order, and the room left in a row shared equally by its buttons (CSS `flex: 1 0 auto` with `flex-wrap: wrap`). A button wider than the
/// row stands alone with the width of the row. A button alone in the last row of several keeps its own width: stretched over the row it looked
/// like the main button, and it is the rarely used "Undo" (review T66.12; the page's `.sq-alone`). Gives the width of each button, row by row.
pub fn flow_rows(widths: &[f32], available: f32, gap: f32) -> Vec<Vec<f32>> {
    let mut rows: Vec<Vec<f32>> = Vec::new();
    let mut row: Vec<f32> = Vec::new();
    let mut used = 0.0;
    for &w in widths {
        let need = if row.is_empty() { w } else { used + gap + w };
        if !row.is_empty() && need > available {
            rows.push(std::mem::take(&mut row));
            used = 0.0;
        }
        used = if row.is_empty() { w } else { used + gap + w };
        row.push(w);
    }
    if !row.is_empty() {
        rows.push(row);
    }
    let wrapped = rows.len() > 1;
    let last = rows.len().saturating_sub(1);
    for (i, row) in rows.iter_mut().enumerate() {
        if wrapped && i == last && row.len() == 1 {
            row[0] = row[0].min(available);
            continue;
        }
        let sum: f32 = row.iter().sum::<f32>() + gap * (row.len() as f32 - 1.0);
        let extra = (available - sum) / row.len() as f32;
        for w in row.iter_mut() {
            *w = (*w + extra).max(1.0);
        }
    }
    rows
}

/// A button of the queue in the new look: the word over its key (`Next` / `N`), or in one line without `key`, the edge colour of the palette.
fn key_button(
    ui: &mut egui::Ui,
    enabled: bool,
    text: &str,
    key: Option<&str>,
    size: egui::Vec2,
    theme: &Theme,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let fill = if enabled && resp.hovered() {
        crate::theme::mix(theme.bg_widget, theme.call, 0.15)
    } else {
        theme.bg_widget
    };
    ui.painter().rect(
        rect,
        egui::CornerRadius::same(8),
        fill,
        egui::Stroke::new(1.0, theme.edge),
        egui::StrokeKind::Inside,
    );
    let colour = if enabled {
        theme.text
    } else {
        theme.text_dim.gamma_multiply(0.7)
    };
    let painter = ui.painter_at(rect);
    let word_y = if key.is_some() {
        rect.center().y - 7.0
    } else {
        rect.center().y
    };
    // the word gets smaller (down to 9 points) to fit a narrow button, and is cut with "…" below that (long languages, a narrow panel)
    let room = rect.width() - 6.0;
    let mut size = KEY_WORD_PT;
    let mut galley =
        painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(size), colour);
    while galley.size().x > room && size > 9.0 {
        size -= 0.5;
        galley = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(size), colour);
    }
    if galley.size().x > room {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_string(),
            egui::TextFormat::simple(egui::FontId::proportional(size), colour),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        galley = painter.layout_job(job);
    }
    let at =
        egui::Align2::CENTER_CENTER.anchor_size(egui::pos2(rect.center().x, word_y), galley.size());
    painter.galley(at.min, galley, colour);
    if let Some(k) = key {
        painter.text(
            egui::pos2(rect.center().x, rect.center().y + 8.0),
            egui::Align2::CENTER_CENTER,
            k,
            egui::FontId::proportional(11.0),
            theme.text_dim,
        );
    }
    crate::theme::focus_ring(ui, &resp);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    resp
}

/// The preferences of Smart S&P (T50.3): the own speed (the three levels of the Learn area and a field) and the strategy.
///
/// `own_tempo` is false with the RTTY receiver and no CW row in the list (T50.10, P4): the speed counts for CW only, so it is not asked for.
fn show_profile(ui: &mut egui::Ui, profile: &mut Profile, own_tempo: bool) {
    use cw_lang::station_grade::Level;
    ui.horizontal_wrapped(|ui| {
        if own_tempo {
            ui.label(txt().sap_own_tempo)
                .on_hover_text(txt().sap_own_tempo_tip);
            // the three levels of the Learn area as their speeds (10, 18, 28): the narrow panel has no room for their names
            for level in Level::ALL {
                let name = format!("{}", level.max_wpm());
                let on = (profile.own_wpm - level.max_wpm()).abs() < 1e-3;
                if ui
                    .selectable_label(on, name)
                    .on_hover_text(txt().sap_own_tempo_tip)
                    .clicked()
                {
                    profile.own_wpm = level.max_wpm();
                }
            }
            ui.add(
                egui::DragValue::new(&mut profile.own_wpm)
                    .range(cw_lang::sap::OWN_WPM_RANGE.0..=cw_lang::sap::OWN_WPM_RANGE.1)
                    .speed(0.2)
                    .fixed_decimals(0)
                    .suffix(" WPM"),
            )
            .on_hover_text(txt().sap_own_tempo_tip);
        }
        ui.label(txt().sap_strategy)
            .on_hover_text(txt().sap_strategy_tip);
        let name = |s: Strategy| match s {
            Strategy::Easy => txt().sap_strategy_easy,
            Strategy::Fast => txt().sap_strategy_fast,
            Strategy::Quiet => txt().sap_strategy_quiet,
        };
        egui::ComboBox::from_id_salt("sap-strategy")
            .selected_text(name(profile.strategy))
            .show_ui(ui, |ui| {
                for s in Strategy::ALL {
                    ui.selectable_value(&mut profile.strategy, s, name(s));
                }
            })
            .response
            .on_hover_text(txt().sap_strategy_tip);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_lang::radar::{Doubt, RadarPhase};

    /// T66.10: the buttons of the queue wrap by whole buttons and every row fills the width.
    #[test]
    fn t6610_the_queue_buttons_flow_by_whole_buttons() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        // five that fit: one row, the room shared equally
        let one = flow_rows(&[40.0, 30.0, 60.0, 40.0, 50.0], 256.0, 4.0);
        assert_eq!(one.len(), 1);
        assert!(
            close(one[0][0], 40.0 + 4.0) && close(one[0][2], 60.0 + 4.0),
            "{one:?}"
        );
        assert!(close(one[0].iter().sum::<f32>() + 16.0, 256.0));
        // too wide: the last button goes whole to the next row; changed in the review T66.12: alone there it keeps its own width (it filled the
        // row before and looked like the main button)
        let two = flow_rows(&[50.0, 70.0, 80.0, 50.0, 50.0], 266.0, 4.0);
        assert_eq!(
            two.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![4, 1],
            "{two:?}"
        );
        assert!(close(two[1][0], 50.0), "{two:?}");
        assert!(close(
            two[0].iter().sum::<f32>() + 4.0 * (two[0].len() as f32 - 1.0),
            266.0
        ));
        // two in the last row still share it
        let three = flow_rows(&[100.0, 100.0, 60.0, 60.0], 210.0, 4.0);
        assert_eq!(three.len(), 2);
        assert!(
            close(three[1].iter().sum::<f32>() + 4.0, 210.0),
            "{three:?}"
        );
        // a button wider than the row stands alone with the width of the row
        let alone = flow_rows(&[300.0, 20.0], 200.0, 4.0);
        assert_eq!(alone.len(), 2);
        assert!(close(alone[0][0], 200.0));
        assert!(close(alone[1][0], 20.0));
        assert!(flow_rows(&[], 200.0, 4.0).is_empty());
    }

    fn row() -> RadarRow {
        RadarRow {
            channel: 1,
            mode: RadarMode::Cw,
            freq_hz: 612.4,
            call: Some(RadarCall {
                text: "DL1ABC".into(),
                uncertain: false,
                in_book: true,
            }),
            first_call: false,
            last_read_s: Some(10.0),
            age_s: Some(12.7),
            freshness: Freshness::Recent,
            closed_for_s: None,
            wpm: Some(24.4),
            last_wpm: None,
            baud: None,
            shift_hz: None,
            snr_db: Some(15.55),
            doubt: Some(Doubt { unsure: 3, of: 40 }),
            tail: "CQ TEST DL1ABC".into(),
            phase: Some(RadarPhase {
                kind: PhaseKind::Cq,
                source: PhaseSource::Words,
                t_end: 10.0,
                ongoing: false,
                quote: "CQ TEST".into(),
            }),
            cq_count: 1,
            events: Vec::new(),
        }
    }

    #[test]
    fn a_cw_row_is_worded_with_speed_level_age_and_phase() {
        let x = row_texts(&row());
        assert_eq!(x.freq, "612 Hz");
        assert_eq!(x.call, "DL1ABC");
        assert_eq!(x.rate, "24 WPM");
        assert!(x.level.ends_with(" dB"));
        assert_eq!(x.mark, "◐");
        assert_eq!(x.age, ago_text(12.0));
        let p = x.phase.expect("a phase");
        assert!(!p.guess, "a CQ is a fact");
        assert_eq!(p.quote, "„CQ TEST”");
        assert!(x.doubt.is_some());
    }

    #[test]
    fn the_words_of_a_phase_stand_in_the_quotation_marks_of_the_language() {
        use crate::strings::{with_lang, Lang};
        let quote = |l| with_lang(l, || row_texts(&row()).phase.expect("a phase").quote);
        assert_eq!(quote(Lang::Pl), "„CQ TEST”");
        assert_eq!(quote(Lang::En), "“CQ TEST”");
        assert_eq!(quote(Lang::De), "„CQ TEST“");
        assert_eq!(quote(Lang::Fr), "« CQ TEST »");
        assert_eq!(quote(Lang::Ja), "「CQ TEST」");
    }

    #[test]
    fn an_rtty_row_has_baud_and_shift_and_no_speed() {
        let mut r = row();
        r.mode = RadarMode::Rtty;
        r.wpm = None;
        r.snr_db = None;
        r.baud = Some(45.45);
        r.shift_hz = Some(170.0);
        let x = row_texts(&r);
        assert!(x.rate.contains("Bd / 170 Hz"), "{}", x.rate);
        assert!(!x.rate.contains("WPM"));
        assert_eq!(x.level, "— dB");
    }

    #[test]
    fn a_closing_phase_is_a_supposition_and_a_closed_row_says_so() {
        let mut r = row();
        r.phase = Some(RadarPhase {
            kind: PhaseKind::Closing,
            source: PhaseSource::WordsAndStation,
            t_end: 10.0,
            ongoing: true,
            quote: "TU 73".into(),
        });
        r.closed_for_s = Some(65.0);
        r.call = Some(RadarCall {
            text: "DL1A?C".into(),
            uncertain: true,
            in_book: false,
        });
        let x = row_texts(&r);
        assert!(x.phase.as_ref().is_some_and(|p| p.guess));
        assert_eq!(x.mark, "×");
        assert!(x.age.contains(&ago_text(65.0)));
        assert_eq!(x.call, "DL1A?C?");
    }

    #[test]
    fn no_phase_shows_the_tail_and_the_summary_counts_the_rows() {
        let mut r = row();
        r.phase = None;
        r.doubt = None;
        let x = row_texts(&r);
        assert!(x.phase.is_none() && x.doubt.is_none());
        assert_eq!(x.tail, "CQ TEST DL1ABC");
        let (runs, stopped, opens) = (
            (true, None),
            (false, None),
            (false, Some(txt().file_loading)),
        );
        assert_eq!(summary_text(0, runs), txt().stations_none);
        // T57.1, D7: nothing is received: not "waiting for a signal"
        assert_eq!(summary_text(0, stopped), txt().radar_idle);
        assert_eq!(summary_text(0, opens), txt().file_loading);
        assert_ne!(txt().radar_idle, txt().stations_none);
        assert!(summary_text(3, runs).contains('3') && summary_text(3, stopped).contains('3'));
        assert_eq!(call_text(None), "—");
    }

    #[test]
    fn a_score_is_worded_with_group_reasons_and_notes() {
        let mut r = row();
        r.phase.as_mut().unwrap().ongoing = false;
        r.age_s = Some(2.0);
        let sap = cw_lang::sap::score_row(&r, &Profile::default());
        let x = sap_texts(&sap).expect("a scored row");
        // T66.12b: the points are computed (they order the queue) and not shown: the head is the group word alone
        assert!(sap.points.is_some(), "the row is scored");
        assert_eq!(x.head, txt().sap_group_window);
        assert!(!x.reasons.is_empty() && x.reasons.iter().all(|(_, fact)| *fact));
        // a closed row is no part of the scoring
        r.closed_for_s = Some(3.0);
        assert!(sap_texts(&cw_lang::sap::score_row(&r, &Profile::default())).is_none());
        // a supposition is not a fact
        let mut e = row();
        e.phase.as_mut().unwrap().kind = PhaseKind::Closing;
        let s = cw_lang::sap::score_row(&e, &Profile::default());
        let t = sap_texts(&s).unwrap();
        assert!(t.reasons.iter().any(|(_, fact)| !fact), "{:?}", t.reasons);
        assert_eq!(
            reason_text(&Reason {
                kind: ReasonKind::TempoOk,
                value: Some(21.6),
                fact: true
            }),
            fill(txt().sap_r_tempo_ok, &["22"])
        );
    }

    /// The map of the card as the tests draw it: no window of the waterfall known, the pills on.
    const MAP: crate::radar_map_ui::MapOpts = crate::radar_map_ui::MapOpts {
        window_hz: None,
        pills: true,
        reveal: false,
    };

    #[test]
    fn the_card_draws_in_both_states_and_reports_a_click_only_on_the_header() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let rows = vec![row()];
        for collapsed in [false, true] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                let fc = [ForecastView {
                    channel: 1,
                    from_s: 4,
                    to_s: 7,
                    cycles: 3,
                }];
                let o = show_radar(
                    ui,
                    &rows,
                    &view,
                    &fc,
                    true,
                    collapsed,
                    false,
                    false,
                    (true, None),
                    None,
                    &MAP,
                    &theme,
                );
                assert_eq!(o.collapsed, None, "no click, no change");
                assert_eq!(o.profile, None, "no click, no change");
                assert_eq!(o.forecast, None, "no click, no change");
                assert_eq!(o.settings_open, None, "no click, no change");
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn t5010_p2_p4_the_card_draws_with_the_settings_folded_or_open_and_with_or_without_the_own_speed(
    ) {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let rows = vec![row()];
        for (open, rtty) in [(false, false), (true, false), (true, true), (false, true)] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                let o = show_radar(
                    ui,
                    &rows,
                    &view,
                    &[],
                    false,
                    false,
                    open,
                    rtty,
                    (true, None),
                    None,
                    &MAP,
                    &theme,
                );
                assert_eq!(o.settings_open, None, "no click, no change");
                assert_eq!(o.profile, None);
            });
            out.textures_delta.clear();
        }
        // folded by default, in the settings of the program and its older files
        assert!(!crate::settings::Settings::default().radar_settings_open);
        let old: crate::settings::Settings = serde_json::from_str("{}").expect("an old file");
        assert!(!old.radar_settings_open);
    }

    #[test]
    fn t574_ten_rows_in_a_low_window_take_the_limit_and_the_card_stays_short() {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let rows: Vec<RadarRow> = (1..=10)
            .map(|c| {
                let mut r = row();
                r.channel = c;
                r
            })
            .collect();
        let height = |limit: Option<f32>| {
            let mut h = 0.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(420.0, 2000.0),
                )),
                ..Default::default()
            };
            // two passes: the first one lays the card out, the second one is the settled size
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                    let top = ui.cursor().min.y;
                    show_radar(
                        ui,
                        &rows,
                        &view,
                        &[],
                        false,
                        false,
                        false,
                        false,
                        (true, None),
                        limit,
                        &MAP,
                        &theme,
                    );
                    h = ui.min_rect().max.y - top;
                });
                out.textures_delta.clear();
            }
            h
        };
        let free = height(None);
        let limited = height(Some(768.0 * 0.4));
        // the limited card is shorter by about what the ten rows take over the limit
        assert!(free > limited + 200.0, "free {free}, limited {limited}");
        let limit = 768.0 * 0.4;
        let queue_and_head = height(Some(1.0));
        assert!(
            limited <= queue_and_head + limit + 1.0,
            "{limited} vs {queue_and_head}"
        );
    }

    #[test]
    fn the_radar_runs_in_the_contest_area_only() {
        use crate::workspace::Workspace;
        // a decision (2026-12-21): the DX area has no Radar card; the keys N F K H B and the line of the bar are the Contest's
        assert!(crate::run::radar_area(Workspace::Contest));
        assert!(!crate::run::radar_area(Workspace::Dx));
        assert!(!crate::run::radar_area(Workspace::Ragchew));
        assert!(!crate::run::radar_area(Workspace::Learn));
    }

    #[test]
    fn t5010_p1_the_window_row_and_the_queue_entry_say_the_time_left_and_other_groups_do_not() {
        let mut r = row();
        r.age_s = Some(2.0);
        r.phase.as_mut().unwrap().ongoing = false;
        let sap = cw_lang::sap::score_row(&r, &Profile::default());
        assert_eq!(sap.window_left_s, Some(6));
        let x = sap_texts(&sap).expect("a scored row");
        assert_eq!(x.left, Some(fill(txt().sap_window_left, &["6"])));
        assert!(
            !x.head.contains(&fill(txt().sap_window_left, &["6"])),
            "the time stands apart from the head"
        );
        let rows = vec![r.clone()];
        let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
        let entry =
            crate::next_ui::bar_lines(&rows, &view, &|_: &RadarRow| String::new(), false).remove(0);
        assert!(
            entry.ends_with(&fill(txt().sap_window_left, &["6"])),
            "{entry}"
        );
        // T66.12b: no points in the entry
        let pts = sap.points.expect("scored").to_string();
        assert!(!entry.split_whitespace().any(|w| w == pts), "{entry}");
        // a CQ that goes on is not a window: no time
        r.phase.as_mut().unwrap().ongoing = true;
        let s2 = cw_lang::sap::score_row(&r, &Profile::default());
        assert_eq!(sap_texts(&s2).unwrap().left, None);
        let rows = vec![r];
        let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
        let lines = crate::next_ui::bar_lines(&rows, &view, &|_: &RadarRow| String::new(), false);
        let left = fill(txt().sap_window_left, &["6"]);
        assert!(!lines.is_empty() && lines.iter().all(|l| !l.contains(&left)));
    }

    #[test]
    fn t5010_p5_the_next_line_names_the_first_place_of_the_queue_with_its_time() {
        let mut r = row();
        r.age_s = Some(2.0);
        r.freshness = Freshness::Live;
        r.phase.as_mut().unwrap().ongoing = false;
        let rows = vec![r];
        let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
        let hz = |r: &RadarRow| format!("{:.0} Hz", r.freq_hz);
        let lines = crate::next_ui::bar_lines(&rows, &view, &hz, true);
        let line = &lines[0];
        let lead = txt().bar_next.split("{}").next().unwrap_or_default();
        assert!(line.starts_with(&format!("· {lead}DL1ABC")), "{line}");
        assert!(line.contains("612 Hz"), "{line}");
        assert!(line.contains(txt().bar_free), "{line}");
        assert!(
            line.contains(&fill(txt().sap_window_left, &["6"])),
            "{line}"
        );
        assert!(line.ends_with("Ctrl+Enter"), "{line}");
        // the bar takes the first line it has room for: each is shorter, the last one is the callsign and the frequency
        assert!(lines.windows(2).all(|w| w[0].len() > w[1].len()));
        assert_eq!(lines.last().unwrap(), "\u{25b6} DL1ABC  612 Hz");
        let none = crate::next_ui::bar_lines(&[], &view, &hz, true);
        assert!(none.is_empty(), "an empty queue says nothing");
    }

    #[test]
    fn a_forecast_is_worded_as_an_interval_of_whole_seconds() {
        let f = |a, b| ForecastView {
            channel: 1,
            from_s: a,
            to_s: b,
            cycles: 3,
        };
        assert_eq!(
            forecast_text(&f(4, 7)),
            fill(txt().fc_label, &["4\u{2013}7"])
        );
        assert_eq!(
            forecast_text(&f(0, 1)),
            fill(txt().fc_label, &["0\u{2013}1"])
        );
        assert_eq!(forecast_text(&f(5, 5)), fill(txt().fc_label, &["5"]));
    }
}
