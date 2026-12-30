//! "A place for CQ" (FUNC4.3): the panel with the quiet places of the band, or with how long nothing is heard where the radio stands, and
//! the tuning to a place by a key. The list is that of [`cw_lang::cqplace`]; it is fed by the threads of the mode "Band" and of the SDR in the
//! background. Nothing here says that a place is free: only that nothing is heard there.

use crate::app::CwApp;
use crate::rig::{khz_text, TuneKind, TunePlan, TuneRefusal, STATION_DRIFT_HZ, TARGET_SHOWN};
use crate::strings::{fill, s as txt};
use cw_lang::bandplan::{cq_ranges, segment_at, Use};
use cw_lang::cqplace::{Here, Neighbour, QuietPlace, QuietPlaces, MIN_LISTENED_S};
use cw_rig::RigMode;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Places in the list.
const PLACES: usize = 3;
/// Width of the panel, points.
const PANEL_PT: f32 = 340.0;
/// A receiver that gives no rows for this long has no list.
const STALE: Duration = Duration::from_secs(5);
/// Half of the window a mark on the picture shows, Hz.
pub const MARK_HALF_HZ: f64 = cw_lang::cqplace::WINDOW_HZ;
/// A mark is at least this wide, points.
pub const MARK_MIN_PT: f32 = 12.0;

/// What the window keeps for the panel.
#[derive(Default)]
pub(crate) struct CqUi {
    /// The panel is open.
    pub open: bool,
    /// The last frame drew it.
    pub drawn: bool,
    /// The newest averages and when their last row came.
    quiet: Option<crate::ears::Quiet>,
    /// The places of the panel, at the frequencies the receiver measures.
    list: Vec<QuietPlace>,
    /// The chosen place (as in `list`), and since when it is that one; no time when the operator chose it.
    sel: Option<(f64, Option<Instant>)>,
    /// The correction the frequencies on the screen have, ppm.
    ppm: f64,
    /// The radio went to a place: its display, Hz.
    pub tuned_hz: Option<f64>,
    /// The operator asked for the other places after that.
    more: bool,
    /// The button of the tuning was clicked: the place it named and when. The next frame does what the key does.
    pub clicked: Option<(f64, Instant)>,
    /// The last frame drew the way back in the panel.
    pub back_shown: bool,
    /// Where the radio was when the listening to its frequency began, Hz.
    here_hz: Option<f64>,
    /// The bottom of the waterfall, points.
    pub top: f32,
    /// The top of the status bar, points.
    pub bottom: f32,
    /// The controls of the panel whose Enter and arrows are the keys of the panel, and the button of the bar.
    own: Vec<egui::Id>,
    /// The button of the bar.
    pub button: Option<egui::Id>,
    /// The chosen row takes the focus: an arrow moved it there.
    focus_row: bool,
    /// The last frame had the focus in the panel.
    focused: bool,
}

impl CqUi {
    /// The chosen place, as the receiver measures it, Hz.
    #[cfg(test)]
    pub(crate) fn sel_hz(&self) -> Option<f64> {
        self.sel.map(|s| s.0)
    }

    /// Whether the last frame had the focus in the panel.
    #[cfg(test)]
    pub(crate) fn focused_in(&self) -> bool {
        self.focused
    }
}

/// What the panel shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CqView {
    /// Nothing is received live.
    NotLive,
    /// Listened to the band for so many seconds, which is too short.
    Early(f64),
    /// The places.
    List,
    /// No place is quiet in this range, Hz.
    Crowd(f64, f64),
    /// The receiver hears no CW segment, only this, Hz.
    NoSegment(f64, f64),
    /// The radio went to a place.
    Tuned(f64),
    /// No wide reception: only the frequency of the radio.
    Here(Option<Here>),
}

/// `45 s`, `6 min`.
pub(crate) fn span_text(seconds: f64) -> String {
    if seconds < 60.0 {
        format!("{:.0} s", seconds.max(0.0).floor())
    } else {
        format!("{:.0} min", (seconds / 60.0).floor())
    }
}

/// `700 Hz`, `2.5 kHz`: no finer than the spectrum tells.
pub(crate) fn distance_text(hz: f64) -> String {
    let hz = (hz.abs() / 50.0).round() * 50.0;
    if hz < 1000.0 {
        format!("{hz:.0} Hz")
    } else {
        let khz = format!("{:.1}", hz / 1000.0);
        format!("{} kHz", crate::iq_file::local(&khz))
    }
}

/// Where the nearest signal is; `rf` says that the sign of its distance is that of the radio frequency.
pub(crate) fn near_text(n: Option<Neighbour>, rf: bool) -> String {
    let Some(n) = n else {
        return txt().cq_no_near.into();
    };
    let t = match (rf, n.offset_hz < 0.0) {
        (false, _) => txt().cq_beside,
        (true, false) => txt().cq_up,
        (true, true) => txt().cq_down,
    };
    let word = if n.strong() {
        txt().cq_strong
    } else {
        txt().cq_weak
    };
    fill(t, &[&distance_text(n.offset_hz), word])
}

/// `m:ss`.
fn clock_text(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// `14000–14070`.
fn range_text(lo: f64, hi: f64) -> [String; 2] {
    [lo, hi].map(|f| format!("{:.0}", f / 1000.0))
}

/// Which way the radio frequency goes when the tone rises; `None` when the mode does not tell.
fn tone_sign(mode: RigMode) -> Option<f64> {
    match mode {
        RigMode::Cw | RigMode::Usb => Some(1.0),
        RigMode::CwR | RigMode::Lsb => Some(-1.0),
        RigMode::Other => None,
    }
}

impl CwApp {
    /// Whether this area has the panel: nobody calls CQ in the Learn area.
    pub(crate) fn cq_area(&self) -> bool {
        self.extra.workspace_kind() != crate::workspace::Workspace::Learn
    }

    /// `Q` and the button of the bar.
    pub(crate) fn cq_toggle(&mut self) {
        self.cq.open = !self.cq.open && self.cq_area();
        self.cq.sel = None;
        self.cq.list.clear();
        self.cq.quiet = None;
        self.cq.clicked = None;
        self.cq.more = true;
    }

    /// The radio is at a place now: the panel says so.
    pub(crate) fn cq_arrived(&mut self, hz: f64) {
        self.cq.tuned_hz = Some(hz);
        self.cq.more = false;
    }

    /// What the receiver hears where the radio stands, once it listened long enough to tell.
    fn cq_at_radio(&self) -> Option<Here> {
        let (q, _) = self.cq.quiet.as_ref()?;
        let rf = self.cq_radio_rf()?;
        let here = q.at(rf * (1.0 + self.ears_ppm().unwrap_or(0.0) * 1e-6))?;
        (q.listened_s() >= MIN_LISTENED_S).then_some(here)
    }

    /// The frequency on the air of one that the receiver measures ([`CwApp::ears_ppm`]).
    fn cq_true_hz(&self, hz: f64) -> f64 {
        hz / (1.0 + self.ears_ppm().unwrap_or(0.0) * 1e-6)
    }

    /// The radio frequency the radio listens to, Hz.
    fn cq_radio_rf(&self) -> Option<f64> {
        let r = self.radio_reading().filter(|r| !r.stale())?;
        let conv = self.radio_convention();
        cw_rig::audio_to_rf(&r.state, conv.pitch_hz, &conv).ok()
    }

    /// The tone the operator listens to, Hz.
    fn cq_tone_hz(&self) -> f64 {
        if self.extra.rtty_enabled {
            self.extra.rtty.center_hz
        } else if self.rig_reading().is_some() {
            self.rig_convention().pitch_hz
        } else if self.mode == crate::settings::ModeChoice::Single {
            self.freq_hz
        } else {
            self.extra.rig_pitch_hz
        }
    }

    /// Whether the receivers hear the own transmission, and whether the radio moved: in every form of the window, and while it is hidden.
    pub(crate) fn cq_listen_step(&mut self) {
        let reading = self
            .rig_reading()
            .filter(|r| !r.stale() && r.state.ptt != Some(true));
        if let Some(run) = &self.band {
            let ptt = self
                .radio_reading()
                .filter(|r| !r.stale() && !r.typed)
                .and_then(|r| r.state.ptt);
            run.sending(ptt == Some(true));
        }
        if let Some(run) = &self.ears.run {
            run.sending(self.state.tx.transmitting());
        }
        if let Some(f) = reading.map(|r| r.state.freq_hz) {
            if self
                .cq
                .here_hz
                .is_none_or(|h| (h - f).abs() > STATION_DRIFT_HZ)
            {
                self.cq.here_hz = Some(f);
                self.state.cq_here.reset();
            }
        }
    }

    /// Once per frame of the whole window: whether the radio is still at the place it was sent to, and the new list.
    pub(crate) fn cq_step(&mut self) {
        // the reading can be one poll behind the outcome of the tuning
        let settled = self.rig_pending.is_none()
            && self
                .rig_asked
                .is_none_or(|t| t.elapsed() > crate::rig::TUNE_SPACING);
        let at = self.radio_reading().filter(|r| !r.stale());
        if let (true, Some(to), Some(r)) = (settled, self.cq.tuned_hz, at) {
            if r.state.ptt != Some(true) && (r.state.freq_hz - to).abs() > STATION_DRIFT_HZ {
                self.cq.tuned_hz = None;
            }
        }
        if !self.cq.open {
            return;
        }
        if !self.cq_area() {
            self.cq.open = false;
            return;
        }
        let new = if let Some(run) = &self.band {
            run.with_view(|v| v.quiet.clone()).flatten()
        } else {
            self.ears.view.quiet.clone()
        };
        match new.filter(|q| q.1.elapsed() <= STALE) {
            Some(q) => {
                let old = self.cq.quiet.as_ref();
                if old.is_none_or(|o| !Arc::ptr_eq(&o.0, &q.0)) {
                    self.cq_take(&q.0);
                }
                self.cq.quiet = Some(q);
            }
            None => {
                self.cq.quiet = None;
                self.cq.list.clear();
            }
        }
        // the choice goes with the frequency, not with the number of the row
        let there = |hz: f64| self.cq.list.iter().any(|p| (p.freq_hz - hz).abs() < 1.0);
        if !self.cq.sel.is_some_and(|s| there(s.0)) {
            let first = self.cq.list.first().map(|p| p.freq_hz);
            // the first choice of a new list was nobody's before
            self.cq.sel = first.map(|f| (f, Some(Instant::now())));
        }
        // another clock of the receiver changes the number on the button like another place does
        let ppm = self.ears_ppm().unwrap_or(0.0);
        if let Some(s) = &mut self.cq.sel {
            if (ppm - self.cq.ppm).abs() * 1e-6 * s.0 >= 50.0 {
                s.1 = Some(Instant::now());
                self.cq.ppm = ppm;
            }
        }
    }

    fn cq_take(&mut self, q: &QuietPlaces) {
        let (lo, hi) = q.range_hz();
        let ppm = 1.0 + self.ears_ppm().unwrap_or(0.0) * 1e-6;
        let ranges: Vec<(f64, f64)> = cq_ranges(lo / ppm, hi / ppm, &[])
            .into_iter()
            .map(|r| (r.0 * ppm, r.1 * ppm))
            .collect();
        let around = self.cq_radio_rf().map_or(0.5 * (lo + hi), |f| f * ppm);
        self.cq.list = q.refresh(&self.cq.list, &ranges, around, PLACES);
    }

    /// What the panel shows now.
    pub(crate) fn cq_view(&self) -> CqView {
        if let Some(hz) = self.cq.tuned_hz.filter(|_| !self.cq.more) {
            return CqView::Tuned(hz);
        }
        if self.band.is_none() && self.ears.run.is_none() && self.cq.quiet.is_none() {
            let rx = self.rx_inputs();
            if self.worker.is_none() || rx.file {
                return CqView::NotLive;
            }
            return CqView::Here(self.state.cq_here.at(self.cq_tone_hz()));
        }
        let Some((q, _)) = &self.cq.quiet else {
            return CqView::Early(0.0);
        };
        let (lo, hi) = q.range_hz();
        let ranges = cq_ranges(self.cq_true_hz(lo), self.cq_true_hz(hi), &[]);
        match (ranges.first(), ranges.last()) {
            _ if q.listened_s() < MIN_LISTENED_S => CqView::Early(q.listened_s()),
            _ if !self.cq.list.is_empty() => CqView::List,
            (Some(a), Some(b)) => CqView::Crowd(a.0, b.1),
            _ => CqView::NoSegment(lo, hi),
        }
    }

    /// The marks of the picture of the mode "Band": the frequency as the receiver measures it, whether it is the chosen one, and the
    /// words. Only while the panel shows the list.
    pub(crate) fn cq_marks(&self) -> Vec<(f64, bool, String)> {
        if !self.cq.open || self.cq_view() != CqView::List {
            return Vec::new();
        }
        self.cq
            .list
            .iter()
            .map(|p| {
                let on = self.cq.sel.is_some_and(|s| (s.0 - p.freq_hz).abs() < 1.0);
                let quiet = self.cq_quiet_text(p.quiet_s);
                let words = format!("{}, {quiet}", self.cq_khz(p.freq_hz));
                (p.freq_hz, on, words)
            })
            .collect()
    }

    /// The frequency of a place as text, `≈` while the clock of the receiver is not checked.
    fn cq_khz(&self, hz: f64) -> String {
        let khz = khz_text(self.cq_true_hz(hz));
        if self.ears_ppm().is_none() {
            format!("\u{2248}{khz}")
        } else {
            khz
        }
    }

    /// How long a place is quiet; at least so long when nothing was heard there since the listening began.
    fn cq_quiet_text(&self, quiet_s: f64) -> String {
        let all = self.cq.quiet.as_ref().map_or(0.0, |q| q.0.listened_s());
        let text = if quiet_s >= all - 0.5 {
            txt().cq_quiet_least
        } else {
            txt().cq_quiet
        };
        fill(text, &[&span_text(quiet_s)])
    }

    /// The operator chooses a place (its frequency as the receiver measures it).
    pub(crate) fn cq_select(&mut self, hz: f64) {
        self.cq.sel = Some((hz, None));
    }

    /// A place that is chosen on the card is brought into the zoomed picture of the band, the whole of it, as a station by a click in the table.
    fn cq_bring(&mut self, hz: f64) {
        if let (true, Some(center)) = (self.band_shown(), self.band_ui.picture.center_hz) {
            self.band_ui.show_place(hz - center, MARK_HALF_HZ);
        }
    }

    /// The keys of the panel that was on the screen; `true` when `Enter` asks for the tuning. The events that are used up are taken out of the
    /// input: a button with the focus would take `Enter` for its own click.
    pub(crate) fn cq_keys(&mut self, ctx: &egui::Context, esc: bool) -> bool {
        use egui::{Event, Key};
        if esc {
            // one Esc does one thing
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        Event::Key {
                            key: Key::Escape,
                            ..
                        }
                    )
                });
            });
            self.cq_close(ctx);
            return false;
        }
        let focus = ctx.memory(|m| m.focused());
        let own = focus.is_none_or(|f| self.cq.own.contains(&f) || self.cq.button == Some(f));
        if own {
            // a key that is held after the tuning would press the button of the bar again and again
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(e, Event::Key { key: Key::Enter, repeat: true, modifiers, .. } if modifiers.is_none())
                });
            });
        }
        let view = self.cq_view();
        if own && matches!(view, CqView::Tuned(_)) {
            // the other places
            self.cq.more = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
        }
        if !own || view != CqView::List {
            return false;
        }
        let mut taken = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                Event::Key {
                    key: key @ (Key::ArrowUp | Key::ArrowDown | Key::Enter),
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } if modifiers.is_none() => {
                    taken.push((*key, *repeat));
                    false
                }
                _ => true,
            });
        });
        let mut go = false;
        for (key, repeat) in taken {
            if key == Key::Enter {
                go |= !repeat;
                continue;
            }
            let n = self.cq.list.len();
            let here = self.cq.sel.and_then(|s| {
                let same = |p: &QuietPlace| (p.freq_hz - s.0).abs() < 1.0;
                self.cq.list.iter().position(same)
            });
            let step = if key == Key::ArrowDown { 1 } else { n - 1 };
            if let Some(p) = here.and_then(|h| self.cq.list.get((h + step) % n)) {
                self.cq.sel = Some((p.freq_hz, None));
                self.cq.focus_row = focus.is_some();
                self.cq_bring(p.freq_hz);
            }
        }
        go
    }

    /// Closes the panel; a focus that was in it goes back to the button of the bar.
    fn cq_close(&mut self, ctx: &egui::Context) {
        // Esc has taken the focus away before this frame began
        let inside = std::mem::take(&mut self.cq.focused);
        if let (true, Some(b)) = (inside, self.cq.button) {
            ctx.memory_mut(|m| m.request_focus(b));
        }
        if self.cq.open {
            self.cq_toggle();
        }
    }

    /// Whether the button of the tuning was clicked, just now and for the place that is still the chosen one.
    pub(crate) fn cq_click_due(&mut self) -> bool {
        let Some((hz, at)) = self.cq.clicked.take() else {
            return false;
        };
        if at.elapsed() < TARGET_SHOWN && self.cq.sel.is_some_and(|s| (s.0 - hz).abs() < 1.0) {
            return true;
        }
        self.rig_note = Some((TuneRefusal::PlaceChanged.text().into(), Instant::now()));
        false
    }

    /// `Enter` in the panel: the radio goes to the chosen place. Only the key gets here, and the button is the key; one press is at most one
    /// command. `shown` says whether the last frame drew the panel.
    pub(crate) fn rig_tune_place(&mut self, shown: bool) {
        if self.rig_pending.is_some() {
            return;
        }
        let plan = self.plan_place(shown);
        self.start_tune(plan, TuneKind::Place);
    }

    fn plan_place(&self, shown: bool) -> Result<TunePlan, TuneRefusal> {
        let r = crate::rig::ready(
            self.extra.rig_tune,
            self.rig_connected(),
            self.radio_reading(),
        )?;
        if self
            .rig_asked
            .is_some_and(|t| t.elapsed() < crate::rig::TUNE_SPACING)
        {
            return Err(TuneRefusal::TooSoon);
        }
        let (hz, since) = self
            .cq
            .sel
            .filter(|_| shown)
            .ok_or(TuneRefusal::PlaceChanged)?;
        if since.is_some_and(|t| t.elapsed() < TARGET_SHOWN) {
            return Err(TuneRefusal::PlaceChanged);
        }
        let rf = self.cq_true_hz(hz);
        // the list has only such places; the rule stands here too, because here is where the radio is sent
        if segment_at(rf).is_none_or(|s| s.usage != Use::Cw) {
            return Err(TuneRefusal::PlaceSegment);
        }
        let plan = crate::rig::plan_station(&r.state, rf, &self.radio_convention(), false);
        let mut plan = plan.map_err(|e| match e {
            TuneRefusal::OtherBand => TuneRefusal::PlaceBand,
            e => e,
        })?;
        if self.sdr_receiving() || self.band.is_some() {
            // the tones are the SDR's: they move with its dial, not with the radio
            plan.shift_audio_hz = 0.0;
        }
        Ok(plan)
    }

    /// The button of the bar, or `CQ` in a narrow window.
    pub(crate) fn cq_button(&mut self, ui: &mut egui::Ui) {
        let whole = ui.ctx().content_rect().width() >= crate::bardata::CQ_WORD_MIN;
        let text = if whole { txt().cq_title } else { "CQ" };
        let r = ui
            .add(egui::Button::selectable(self.cq.open, text).frame_when_inactive(true))
            .on_hover_text(txt().cq_tip);
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, self.cq.open, txt().cq_title)
        });
        crate::topbar::report(ui, "cq", r.rect);
        self.cq.button = Some(r.id);
        if r.clicked() {
            self.cq_toggle();
        }
    }

    /// The panel, under the waterfall and over the cards on the right.
    pub(crate) fn cq_panel(&mut self, ctx: &egui::Context) {
        if !self.cq.open {
            return;
        }
        let screen = ctx.content_rect();
        let width = PANEL_PT.min(screen.width() - 24.0);
        let at = egui::pos2(screen.right() - width - 14.0, self.cq.top + 8.0);
        let mut room = screen;
        if self.cq.bottom > 0.0 {
            room.max.y = self.cq.bottom - 4.0;
        }
        let focus_row = std::mem::take(&mut self.cq.focus_row);
        let mut out = Out::default();
        let mut own = Vec::new();
        egui::Area::new(egui::Id::unique("cq-panel"))
            .order(egui::Order::Middle)
            .fixed_pos(at)
            .constrain_to(room)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(width - 26.0);
                        self.cq_body(ui, focus_row, &mut out, &mut own);
                    });
            });
        self.cq.own = own;
        self.cq.focused = out.focus;
        self.cq.drawn = true;
        self.cq.back_shown = out.back_shown;
        // the clocks of the panel go on
        ctx.request_repaint_after(Duration::from_millis(500));
        if let Some(hz) = out.select {
            self.cq_select(hz);
            self.cq_bring(hz);
        }
        if out.go {
            self.cq.clicked = self.cq.sel.map(|s| (s.0, Instant::now()));
            ctx.request_repaint();
        }
        if out.back {
            self.home_clicked = self.home.map(|h| (h.hz, Instant::now()));
            ctx.request_repaint();
        }
        if out.more {
            self.cq.more = true;
        }
        if out.close {
            self.cq_close(ctx);
        }
    }

    fn cq_body(&self, ui: &mut egui::Ui, focus_row: bool, out: &mut Out, own: &mut Vec<egui::Id>) {
        let (dim, warn, ok) = (self.theme.text_dim, self.theme.warn, self.theme.ok);
        let small = |ui: &mut egui::Ui, text: &str, colour: egui::Color32| {
            ui.add(egui::Label::new(egui::RichText::new(text).small().color(colour)).wrap());
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(txt().cq_title).size(crate::theme::CARD_HEADING_PT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let x = ui.button("\u{2715}").on_hover_text(txt().settings_close);
                out.close = x.clicked();
                out.focus |= x.has_focus();
            });
        });
        ui.add_space(4.0);
        match self.cq_view() {
            CqView::NotLive => {
                ui.add(egui::Label::new(txt().cq_live).wrap());
            }
            CqView::Early(s) => {
                let of = [clock_text(s), clock_text(MIN_LISTENED_S)];
                ui.label(fill(txt().cq_early, &[&of[0], &of[1]]));
                small(ui, txt().cq_early_why, dim);
                let part = (s / MIN_LISTENED_S) as f32;
                ui.add(egui::ProgressBar::new(part).desired_height(4.0));
                self.cq_ears_note(ui);
            }
            CqView::Crowd(lo, hi) => {
                ui.add(egui::Label::new(txt().cq_crowd).wrap());
                let [lo, hi] = range_text(lo, hi);
                small(ui, &fill(txt().cq_crowd_why, &[&lo, &hi]), dim);
            }
            CqView::NoSegment(lo, hi) => {
                let [lo, hi] = range_text(lo, hi);
                let text = fill(txt().cq_no_segment, &[&lo, &hi]);
                ui.add(egui::Label::new(text).wrap());
            }
            CqView::Here(here) => {
                let radio = self.rig_reading().filter(|r| !r.stale());
                let khz = radio.map_or(String::new(), |r| {
                    format!(" ({} kHz)", khz_text(r.state.freq_hz))
                });
                let here = here.filter(|_| !self.state.tx.transmitting());
                let text = match here {
                    _ if self.state.tx.transmitting() => txt().cq_here_tx.to_string(),
                    None => fill(txt().cq_here_none, &[&khz]),
                    Some(h) if h.busy => fill(txt().cq_here_busy, &[&khz]),
                    Some(h) if h.quiet_s < MIN_LISTENED_S => {
                        fill(txt().cq_here_early, &[&khz, &span_text(h.quiet_s)])
                    }
                    Some(h) => fill(txt().cq_here, &[&khz, &span_text(h.quiet_s)]),
                };
                ui.add(egui::Label::new(text).wrap());
                // a typed frequency has no sideband; the dial of an SDR has one
                let sign = radio
                    .filter(|r| !r.typed || self.sdr_receiving())
                    .and_then(|r| tone_sign(r.state.mode));
                let near = here.and_then(|h| h.neighbour).map(|n| Neighbour {
                    offset_hz: n.offset_hz * sign.unwrap_or(1.0),
                    ..n
                });
                // the filter of an SDR is not the one the operator sets on a radio
                let filter = !self.sdr_receiving();
                if here.is_some() {
                    let text = if near.is_none() && filter {
                        txt().cq_here_no_near.to_string()
                    } else {
                        near_text(near, sign.is_some())
                    };
                    small(ui, &text, dim);
                }
                if filter {
                    small(ui, txt().cq_filter, dim);
                }
                ui.add_space(4.0);
                if self.extra.rtty_enabled {
                    // nobody asks QRL? in RTTY, and the list has the CW segments only
                    small(ui, txt().cq_ask_rtty, dim);
                } else {
                    small(ui, txt().cq_ask, dim);
                    small(ui, txt().cq_here_sdr, dim);
                }
                self.cq_ears_note(ui);
            }
            CqView::Tuned(hz) => {
                let line = format!("QRG {} kHz", khz_text(hz));
                ui.horizontal_wrapped(|ui| {
                    ui.label(line);
                    ui.colored_label(ok, format!("\u{2713} {}", txt().cq_tuned));
                });
                // the receiver goes on listening there
                if let Some(h) = self.cq_at_radio() {
                    if h.busy {
                        let text = egui::RichText::new(txt().cq_tuned_busy).color(warn);
                        ui.add(egui::Label::new(text).wrap());
                    } else {
                        small(ui, &self.cq_quiet_text(h.quiet_s), dim);
                    }
                    small(ui, &near_text(h.neighbour, true), dim);
                }
                ui.add(egui::Label::new(txt().cq_tuned_ask).wrap());
                ui.add_space(6.0);
                self.cq_back_button(ui, out);
                let r = self.cq_wide_button(ui, txt().cq_more, "\u{2193}");
                out.more = r.clicked();
                out.focus |= r.has_focus();
            }
            CqView::List => {
                for (i, p) in self.cq.list.iter().enumerate() {
                    let on = self.cq.sel.is_some_and(|s| (s.0 - p.freq_hz).abs() < 1.0);
                    let r = self.cq_row(ui, i, p, on);
                    if on {
                        own.push(r.id);
                        if focus_row {
                            r.request_focus();
                        }
                    }
                    out.focus |= r.has_focus();
                    if r.clicked() {
                        out.select = Some(p.freq_hz);
                    }
                }
                if let Some((hz, _)) = self.cq.sel.filter(|_| self.rig_connected()) {
                    ui.add_space(4.0);
                    let text = fill(txt().next_tune, &[&format!("{} kHz", self.cq_khz(hz))]);
                    let r = self.cq_wide_button(ui, &text, "Enter");
                    own.push(r.id);
                    out.focus |= r.has_focus();
                    out.go = r.clicked();
                }
                ui.add_space(4.0);
                small(ui, txt().cq_ask, dim);
                if self.ears_ppm().is_none() {
                    small(ui, txt().cq_unsure, dim);
                }
            }
        }
        // the way back stays while the other places are looked at
        if self.cq.more && self.cq.tuned_hz.is_some() {
            self.cq_back_button(ui, out);
        }
        // the answer to the key stands where the operator looks
        if let Some((note, tone)) = self.rig_note_text() {
            if self.rig_pending.is_some() || tone == crate::rig::NoteTone::Warn {
                let colour = if self.rig_pending.is_some() {
                    dim
                } else {
                    warn
                };
                ui.add_space(4.0);
                small(ui, &note, colour);
            }
        }
    }

    fn cq_back_button(&self, ui: &mut egui::Ui, out: &mut Out) {
        let Some(khz) = self.way_back_khz() else {
            return;
        };
        out.back_shown = true;
        let text = fill(txt().cq_back, &[&format!("{khz} kHz")]);
        let r = self.cq_wide_button(ui, &text, crate::home::HOME_KEY);
        out.back = r.clicked();
        out.focus |= r.has_focus();
    }

    /// Why the SDR in the background does not listen, when it should.
    fn cq_ears_note(&self, ui: &mut egui::Ui) {
        let lost = self.band.is_none() && self.ears_lost();
        let state = self.ears_state().filter(|_| lost);
        if let Some(s) = state {
            let text = format!("{}: {}", txt().ears_title, s.text);
            let text = egui::RichText::new(text).small().color(self.theme.warn);
            ui.add(egui::Label::new(text).wrap());
        }
    }

    fn cq_wide_button(&self, ui: &mut egui::Ui, text: &str, key: &str) -> egui::Response {
        let mut b = egui::Button::new(text).min_size(egui::vec2(ui.available_width(), 28.0));
        if !key.is_empty() {
            b = b.shortcut_text(egui::RichText::new(key).monospace());
        }
        ui.add(b)
    }

    /// One place: its number, frequency, how long it is quiet, and the nearest signal.
    fn cq_row(&self, ui: &mut egui::Ui, i: usize, p: &QuietPlace, on: bool) -> egui::Response {
        let (dim, call) = (self.theme.text_dim, self.theme.call);
        let khz = self.cq_khz(p.freq_hz);
        let quiet = self.cq_quiet_text(p.quiet_s);
        let near = near_text(p.neighbour, true);
        let line = |text: egui::RichText| egui::Label::new(text).selectable(false).wrap();
        let mut frame = egui::Frame::new()
            .corner_radius(crate::theme::WIDGET_RADIUS)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .stroke(egui::Stroke::new(1.0, egui::Color32::TRANSPARENT));
        if on {
            frame = frame
                .fill(ui.visuals().widgets.inactive.weak_bg_fill)
                .stroke(egui::Stroke::new(1.0, call));
        }
        let body = frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let n = egui::RichText::new(format!("{}", i + 1)).monospace();
                ui.add(line(n.color(dim)));
                ui.add(line(
                    egui::RichText::new(&khz).monospace().size(16.0).strong(),
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(line(egui::RichText::new(&quiet).small()));
                });
            });
            ui.add(line(egui::RichText::new(&near).small().color(dim)));
        });
        // one stop of the Tab key for the list: the arrows choose in it
        let sense = if on {
            egui::Sense::click()
        } else {
            egui::Sense::CLICK
        };
        let id = egui::Id::unique(("cq-row", i));
        let r = ui.interact(body.response.rect, id, sense);
        if r.hovered() && !on {
            let edge = egui::Stroke::new(1.0, dim);
            let radius = crate::theme::WIDGET_RADIUS;
            ui.painter()
                .rect_stroke(r.rect, radius, edge, egui::StrokeKind::Inside);
        }
        if r.has_focus() {
            let edge = ui.visuals().selection.stroke;
            let radius = crate::theme::WIDGET_RADIUS;
            ui.painter()
                .rect_stroke(r.rect, radius, edge, egui::StrokeKind::Outside);
            let filter = egui::EventFilter {
                vertical_arrows: true,
                ..egui::EventFilter::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, filter));
        }
        let words = format!("{}. {khz}, {quiet}. {near}", i + 1);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &words));
        r
    }
}

/// What the operator did in the panel in one frame.
#[derive(Default)]
struct Out {
    select: Option<f64>,
    go: bool,
    back: bool,
    back_shown: bool,
    more: bool,
    close: bool,
    focus: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_to_the_nearest_signal_is_known_only_with_the_mode() {
        assert_eq!(tone_sign(RigMode::Cw), Some(1.0));
        assert_eq!(tone_sign(RigMode::Usb), Some(1.0));
        assert_eq!(tone_sign(RigMode::CwR), Some(-1.0));
        assert_eq!(tone_sign(RigMode::Lsb), Some(-1.0));
        assert_eq!(tone_sign(RigMode::Other), None);
    }

    #[test]
    fn the_words_are_no_finer_than_what_is_known() {
        assert_eq!(span_text(59.9), "59 s");
        assert_eq!(span_text(60.0), "1 min");
        assert_eq!(span_text(400.0), "6 min");
        assert_eq!(distance_text(-703.0), "700 Hz");
        assert_eq!(distance_text(974.0), "950 Hz");
        assert!(["1.0 kHz", "1,0 kHz"].contains(&distance_text(976.0).as_str()));
        let n = |offset_hz, over_floor_db| {
            Some(Neighbour {
                offset_hz,
                over_floor_db,
            })
        };
        let t = txt();
        assert_eq!(
            near_text(n(-800.0, 20.0), true),
            fill(t.cq_down, &["800 Hz", t.cq_strong])
        );
        assert_eq!(
            near_text(n(800.0, 5.0), true),
            fill(t.cq_up, &["800 Hz", t.cq_weak])
        );
        assert_eq!(
            near_text(n(-800.0, 5.0), false),
            fill(t.cq_beside, &["800 Hz", t.cq_weak])
        );
        assert_eq!(near_text(None, true), t.cq_no_near);
    }
}
