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
use cw_lang::sap::{
    ActionKind, Component, Group, Profile, Reason, ReasonKind, SapView, Score, Strategy,
};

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
    /// `3 of 40 signs unsure`, `None` when nothing is doubtful.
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

fn phase_word(k: PhaseKind) -> &'static str {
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
            quote: format!("„{}”", p.quote),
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

/// The line of an empty card: waiting for a signal while the receiver runs, "not listening" while it does not (T57.1, D7).
pub fn none_text(listening: bool) -> &'static str {
    if listening {
        txt().stations_none
    } else {
        txt().radar_idle
    }
}

/// The summary of the card (what the folded card shows in place of the rows).
/// `listening` is false while nothing is received: the card then says so, not "waiting for a signal" (T57.1, D7).
pub fn summary_text(rows: usize, listening: bool) -> String {
    if rows == 0 {
        none_text(listening).to_string()
    } else {
        fill(txt().radar_summary, &[&rows.to_string()])
    }
}

/// The words of Smart S&P for one row (T50.3): the group with the points, the reasons (each a fact or a supposition), what to keep in mind,
/// and the components for the tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SapTexts {
    /// The group (`window to call`, `get ready`, `watch`) and the points or "no score".
    pub head: String,
    /// The group, for the colour.
    pub group: Group,
    /// The time left of the window to call (`6 s left`), only in the window group (T50.10, P1); it stands apart from the head so that the
    /// head keeps its points and the line may break before the time.
    pub left: Option<String>,
    /// The reasons with whether each is a fact.
    pub reasons: Vec<(String, bool)>,
    /// The notes: what speaks against the station or leaves it open.
    pub caveats: Vec<String>,
    /// The components with weight and value, and the note that the points are a preference.
    pub parts: String,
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

fn component_word(c: Component) -> &'static str {
    let t = txt();
    match c {
        Component::Phase => t.sap_c_phase,
        Component::Tempo => t.sap_c_tempo,
        Component::Quality => t.sap_c_quality,
        Component::CqRepeat => t.sap_c_cq,
        Component::Call => t.sap_c_call,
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
    let t = txt();
    let points = s.points.map_or(t.sap_no_points.to_string(), |p| {
        fill(t.sap_points, &[&p.to_string()])
    });
    let mut parts = format!("{}\n", t.sap_parts);
    for p in &s.parts {
        let v = p.value.map_or("—".to_string(), |v| {
            crate::learn_ui::one_decimal(f64::from(v))
        });
        parts.push_str(&format!(
            "{}: {} × {}\n",
            component_word(p.component),
            p.weight.round(),
            v
        ));
    }
    parts.push_str(t.sap_note);
    Some(SapTexts {
        head: format!("{} · {}", group_word(s.group), points),
        group: s.group,
        left: left_text(s),
        reasons: s.reasons.iter().map(|r| (reason_text(r), r.fact)).collect(),
        caveats: s.caveats.iter().map(reason_text).collect(),
        parts,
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
    trimmed: bool,
    listening: bool,
    rows_max_h: Option<f32>,
    theme: &Theme,
) -> RadarOut {
    let mut profile = sap.profile;
    let mut act = None;
    let mut forecast_switch = forecast_on;
    let mut settings_click = None;
    let title = if trimmed {
        txt().radar_title.to_string()
    } else {
        format!(
            "{}  ·  {}",
            txt().radar_title,
            summary_text(rows.len(), listening)
        )
    };
    let head = egui::CollapsingHeader::new(egui::RichText::new(title).strong())
        .id_salt("radar-card")
        .open(Some(!collapsed))
        .show(ui, |ui| {
            // the queue first (T50.10, P2): it is what the keys N F K H B act on; the settings are one folded line below it
            act = show_queue(ui, rows, sap, !trimmed, theme);
            if trimmed {
                // the trimmed card of the DX area (T50.11): the queue and nothing else
                return;
            }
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
            if rows.is_empty() {
                ui.weak(none_text(listening));
                return;
            }
            // a low window (T57.4): the rows scroll in their own area, the queue above stays in view
            let draw_rows = |ui: &mut egui::Ui| {
                for r in rows {
                    let score = sap.scores.iter().find(|s| s.channel == r.channel);
                    let fc = forecasts.iter().find(|f| f.channel == r.channel);
                    show_row(ui, r, score, sap.queue.tag(r.channel), fc, theme);
                    ui.add_space(2.0);
                }
            };
            match rows_max_h {
                Some(h) => {
                    egui::ScrollArea::vertical()
                        .id_salt("radar-rows")
                        .max_height(h)
                        .auto_shrink([false, true])
                        .show(ui, draw_rows);
                }
                None => draw_rows(ui),
            }
        });
    crate::theme::focus_ring(ui, &head.header_response);
    // the tooltip says what the card is (and is not), then what a click does
    let head_resp = head.header_response.on_hover_text(format!(
        "{}\n{}",
        txt().radar_tip,
        if collapsed {
            txt().radar_expand
        } else {
            txt().radar_collapse
        }
    ));
    RadarOut {
        collapsed: head_resp.clicked().then_some(!collapsed),
        profile: (profile != sap.profile).then_some(profile),
        act,
        forecast: (forecast_switch != forecast_on).then_some(forecast_switch),
        settings_open: settings_click,
    }
}

/// The mark of a place of the queue as it is written beside a row and on the waterfall: `[1]`, `[P]`.
pub fn queue_mark(tag: &str) -> String {
    format!("[{tag}]")
}

/// The text of one place of the queue: the mark, the pitch, the callsign, the points and, in the window group, the time left of the window
/// (T50.10, P1); `▶` in front of the chosen one. The line of the compact bar uses the same words (P5).
pub fn queue_entry_text(tag: &str, r: &RadarRow, score: Option<&Score>, chosen: bool) -> String {
    let x = row_texts(r);
    let points = score
        .and_then(|s| s.points)
        .map(|p| fill(txt().sap_points, &[&p.to_string()]))
        .unwrap_or_default();
    let left = score.and_then(left_text).unwrap_or_default();
    format!(
        "{}{}  {}  {}  {}  {}",
        if chosen { "\u{25b6}" } else { "" },
        queue_mark(tag),
        x.freq.replace(' ', "\u{a0}"),
        x.call,
        points,
        left
    )
    .trim_end()
    .to_string()
}

/// The line of the compact bar with the next station of the queue (T50.10, P5): `Next: [1]  612 Hz  DL1ABC  97 pts  6 s left`; `None`
/// while the queue is empty. The words of the entry are the queue's own.
pub fn next_line(rows: &[RadarRow], sap: &SapView) -> Option<String> {
    let ch = sap.queue.next_station()?;
    let row = rows.iter().find(|r| r.channel == ch)?;
    let tag = sap.queue.tag(ch).unwrap_or_default();
    let text = queue_entry_text(
        &tag,
        row,
        sap.scores.iter().find(|s| s.channel == ch),
        false,
    );
    Some(fill(txt().bar_next, &[&text]))
}

/// The queue "Next Best Station" (T50.4): up to three proposals and the pinned station, with the buttons. A click on an entry chooses it;
/// the buttons act on the choice. Nothing of it reaches the radio or the log.
fn show_queue(
    ui: &mut egui::Ui,
    rows: &[RadarRow],
    sap: &SapView,
    keys: bool,
    theme: &Theme,
) -> Option<(ActionKind, Option<u32>)> {
    let q = &sap.queue;
    let mut act = None;
    ui.label(egui::RichText::new(txt().sap_q_title).strong())
        .on_hover_text(txt().sap_q_tip);
    let mut places: Vec<u32> = Vec::new();
    places.extend(q.pinned);
    places.extend(q.slots.iter().copied());
    if places.is_empty() && q.lost.is_none() {
        ui.weak(txt().sap_q_empty);
    }
    for ch in &places {
        let Some(r) = rows.iter().find(|r| r.channel == *ch) else {
            continue;
        };
        let tag = q.tag(*ch).unwrap_or_default();
        let on = q.selected == Some(*ch);
        let text = queue_entry_text(&tag, r, sap.scores.iter().find(|s| s.channel == *ch), on);
        let mut t = egui::RichText::new(text).monospace();
        if on {
            t = t.strong().color(theme.ok);
        }
        let resp = ui.selectable_label(on, t);
        if resp.clicked() {
            act = Some((ActionKind::Select, Some(*ch)));
        }
        if q.pinned == Some(*ch) {
            resp.on_hover_text(txt().sap_q_pinned);
        }
    }
    if q.lost.is_some() {
        ui.label(egui::RichText::new(txt().sap_q_lost).color(theme.warn));
    }
    ui.horizontal_wrapped(|ui| {
        // the five buttons of the queue fit one row of the narrow panel (T50.9); when they do not, they wrap by whole buttons
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().button_padding.x = 4.0;
        let pinned_now = q.selected.is_some() && q.selected == q.pinned;
        let has = q.selected.is_some();
        let mut button = |ui: &mut egui::Ui, on: bool, text: &str, key: &str, kind| {
            let b = ui
                .add_enabled(on, egui::Button::new(text))
                .on_hover_text(if keys {
                    format!("{key}  ·  {}", txt().sap_q_tip)
                } else {
                    txt().sap_q_tip.to_string()
                });
            if b.clicked() {
                act = Some((kind, None));
            }
        };
        button(
            ui,
            !places.is_empty(),
            txt().sap_q_next,
            "N",
            ActionKind::Next,
        );
        let pin = if pinned_now {
            txt().sap_q_unpin
        } else {
            txt().sap_q_pin
        };
        button(ui, has, pin, "F", ActionKind::TogglePin);
        button(ui, has, txt().sap_q_skip, "K", ActionKind::Skip);
        button(ui, has, txt().sap_q_listen, "H", ActionKind::Listen);
        button(ui, q.can_back, txt().sap_q_back, "B", ActionKind::Back);
    });
    ui.separator();
    act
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

fn show_row(
    ui: &mut egui::Ui,
    r: &RadarRow,
    score: Option<&Score>,
    tag: Option<String>,
    forecast: Option<&ForecastView>,
    theme: &Theme,
) {
    let mut x = row_texts(r);
    // a measure and its unit are not broken over two lines in the narrow panel
    for t in [&mut x.freq, &mut x.rate, &mut x.level, &mut x.age] {
        *t = t.replace(' ', "\u{a0}");
    }
    let closed = r.closed_for_s.is_some();
    let dim = closed || matches!(r.freshness, Freshness::Old | Freshness::Stopped);
    let base = if dim { theme.text_dim } else { theme.text };
    let mark_color = match (closed, r.freshness) {
        (true, _) => theme.text_faint,
        (_, Freshness::Live) => theme.ok,
        (_, Freshness::Recent) => theme.text,
        _ => theme.text_faint,
    };
    ui.horizontal_wrapped(|ui| {
        if let Some(t) = &tag {
            ui.label(egui::RichText::new(queue_mark(t)).strong().color(theme.ok));
        }
        ui.label(egui::RichText::new(x.mark).color(mark_color))
            .on_hover_text(x.fresh_word);
        ui.label(egui::RichText::new(&x.freq).monospace().color(base));
        let call_color = if dim { theme.text_dim } else { theme.call };
        let call = ui.label(egui::RichText::new(&x.call).strong().color(call_color));
        if r.call.as_ref().is_some_and(|c| c.uncertain) {
            call.on_hover_text(txt().radar_call_unsure);
        }
        ui.label(egui::RichText::new(&x.rate).color(base));
        ui.label(egui::RichText::new(&x.level).color(base))
            .on_hover_text(txt().radar_level_tip);
        ui.label(egui::RichText::new(&x.age).color(theme.text_dim));
    });
    ui.horizontal_wrapped(|ui| {
        match &x.phase {
            Some(p) => {
                let head_color = if p.guess { theme.warn } else { base };
                ui.label(egui::RichText::new(&p.head).strong().color(head_color));
                ui.label(egui::RichText::new(&p.how).color(theme.text_dim));
                ui.label(egui::RichText::new(&p.quote).monospace().color(base));
            }
            None => {
                ui.label(egui::RichText::new(txt().radar_phase_none).color(theme.text_dim));
                if !x.tail.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("„{}”", x.tail))
                            .monospace()
                            .color(base),
                    );
                }
            }
        }
        if let Some(d) = &x.doubt {
            ui.label(egui::RichText::new(d).color(theme.warn));
        }
    });
    // the forecast of the end of a QSO (T50.5): a supposition, named so, drawn from the earlier cycles of this station
    if let Some(f) = forecast {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(forecast_text(f))
                    .italics()
                    .color(theme.warn),
            )
            .on_hover_text(fill(txt().fc_tip, &[&f.cycles.to_string()]));
        });
    }
    // Smart S&P (T50.3): the group and the points, the reasons (a supposition in italics and named so), then what to keep in mind
    if let Some(sx) = score.and_then(sap_texts) {
        ui.horizontal_wrapped(|ui| {
            let gc = match sx.group {
                Group::Window => theme.ok,
                Group::Prepare => theme.warn,
                Group::Watch => theme.text_dim,
            };
            // the points stay with their group word (T50.9)
            ui.label(
                egui::RichText::new(sx.head.replace(' ', "\u{a0}"))
                    .strong()
                    .color(gc),
            )
            .on_hover_text(&sx.parts);
            // the time left of the window (T50.10, P1): a measurement of the gap, a fact about the clock, not a promise
            if let Some(left) = &sx.left {
                ui.label(
                    egui::RichText::new(left.replace(' ', "\u{a0}"))
                        .strong()
                        .color(gc),
                );
            }
            if !sx.reasons.is_empty() {
                ui.label(
                    egui::RichText::new(format!("{}:", txt().sap_why)).color(theme.text_faint),
                );
            }
            for (text, fact) in &sx.reasons {
                let mut t = egui::RichText::new(text).color(base);
                if !fact {
                    t = t.italics();
                    ui.label(t).on_hover_text(txt().radar_guess);
                } else {
                    ui.label(t);
                }
            }
            if !sx.caveats.is_empty() {
                ui.label(
                    egui::RichText::new(format!("{}:", txt().sap_care)).color(theme.text_faint),
                );
            }
            for c in &sx.caveats {
                ui.label(egui::RichText::new(c).color(theme.text_dim));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_lang::radar::{Doubt, RadarPhase};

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
            last_read_s: Some(10.0),
            age_s: Some(12.7),
            freshness: Freshness::Recent,
            closed_for_s: None,
            wpm: Some(24.4),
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
        assert_eq!(summary_text(0, true), txt().stations_none);
        // T57.1, D7: nothing is received: not "waiting for a signal"
        assert_eq!(summary_text(0, false), txt().radar_idle);
        assert_ne!(txt().radar_idle, txt().stations_none);
        assert!(summary_text(3, true).contains('3') && summary_text(3, false).contains('3'));
        assert_eq!(call_text(None), "—");
    }

    #[test]
    fn a_score_is_worded_with_group_points_reasons_and_notes() {
        let mut r = row();
        r.phase.as_mut().unwrap().ongoing = false;
        r.age_s = Some(2.0);
        let sap = cw_lang::sap::score_row(&r, &Profile::default());
        let x = sap_texts(&sap).expect("a scored row");
        assert!(x.head.starts_with(txt().sap_group_window), "{}", x.head);
        assert!(x.head.contains(&sap.points.unwrap().to_string()));
        assert!(!x.reasons.is_empty() && x.reasons.iter().all(|(_, fact)| *fact));
        assert!(x.parts.contains(txt().sap_note) && x.parts.contains('×'));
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
                    ui, &rows, &view, &fc, true, collapsed, false, false, false, true, None, &theme,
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
                    false,
                    true,
                    None,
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
                        false,
                        true,
                        limit,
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
    fn t5011_the_trimmed_card_draws_the_queue_only_and_the_keys_belong_to_the_contest() {
        use crate::workspace::Workspace;
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let theme = Theme::dark();
        let rows = vec![row()];
        for collapsed in [false, true] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
                let o = show_radar(
                    ui,
                    &rows,
                    &view,
                    &[],
                    true,
                    collapsed,
                    true,
                    false,
                    true,
                    true,
                    None,
                    &theme,
                );
                assert_eq!(o.act, None, "no click, no action");
                assert_eq!(o.settings_open, None);
                assert_eq!(o.profile, None);
                assert_eq!(o.forecast, None);
            });
            out.textures_delta.clear();
        }
        assert!(crate::run::sap_keys_area(Workspace::Contest));
        assert!(!crate::run::sap_keys_area(Workspace::Dx));
        assert!(!crate::run::sap_keys_area(Workspace::Ragchew));
        // the Radar itself runs in both areas, so the trimmed card has its queue and the bar its line
        assert!(crate::run::radar_area(Workspace::Dx));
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
            "the head keeps its points"
        );
        let entry = queue_entry_text("1", &r, Some(&sap), true);
        assert!(
            entry.starts_with("\u{25b6}[1]")
                && entry.ends_with(&fill(txt().sap_window_left, &["6"])),
            "{entry}"
        );
        // a CQ that goes on is not a window: no time
        r.phase.as_mut().unwrap().ongoing = true;
        let s2 = cw_lang::sap::score_row(&r, &Profile::default());
        assert_eq!(sap_texts(&s2).unwrap().left, None);
        assert!(!queue_entry_text("2", &r, Some(&s2), false)
            .contains(&fill(txt().sap_window_left, &["6"])));
    }

    #[test]
    fn t5010_p5_the_next_line_names_the_first_place_of_the_queue_with_its_points_and_time() {
        let mut r = row();
        r.age_s = Some(2.0);
        r.freshness = Freshness::Live;
        r.phase.as_mut().unwrap().ongoing = false;
        let rows = vec![r];
        let view = cw_lang::sap::SapBoard::new().update(10.0, 0, &rows);
        let line = next_line(&rows, &view).expect("a proposal");
        let lead = txt().bar_next.split("{}").next().unwrap_or_default();
        assert!(line.starts_with(&format!("{lead}[1]")), "{line}");
        assert!(line.contains("612") && line.contains("DL1ABC"), "{line}");
        assert!(
            line.contains(&fill(txt().sap_window_left, &["6"])),
            "{line}"
        );
        assert!(!line.contains('\u{25b6}'), "the bar does not mark a choice");
        assert_eq!(next_line(&[], &view), None, "an empty queue says nothing");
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
