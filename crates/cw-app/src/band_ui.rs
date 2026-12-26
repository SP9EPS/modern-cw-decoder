//! The mode "Band" in the window (T44.11, M44): starting and stopping it, the strip (centre, bands, state), the picture of the whole
//! stream with the signals marked and the radio frequency in kHz on its axis, the table of signals with their text, and listening
//! to a signal by a click. The thread and the table are in `band.rs`; the settings and the opening of the receiver in `sdr.rs`.

use crate::app::CwApp;
use crate::band::{BandRun, TrackEntry, TrackState, KEEP_ROWS};
use crate::sdr;
use crate::sdr_ui::{failure_text, link_text, read_dial};
use crate::strings::{fill, s as txt};
use cw_iq::live::WaterRow;
use cw_iq::spectrum::USABLE_FRACTION;
use std::collections::VecDeque;

/// How far from a signal a click still picks it for the table (Hz).
const PICK_HZ: f64 = 250.0;

/// The picture of the stream: the rows the thread made, newest last, on the axis of one centre frequency.
#[derive(Default)]
pub struct BandPicture {
    rows: VecDeque<Vec<f32>>,
    /// The centre frequency the rows are on.
    pub center_hz: Option<f64>,
    /// The lowest baseband frequency (the middle of the first column) and the width of a column, Hz.
    pub geometry: (f64, f64),
    /// The smoothed noise floor and peak of the newest rows, dB.
    levels: Option<(f32, f32)>,
    /// How many rows came (the picture changed when it does).
    pub version: u64,
}

impl BandPicture {
    /// Takes a row; a row on another centre frequency (or of another width) starts the picture again.
    pub fn push(&mut self, row: WaterRow, geometry: (f64, f64)) {
        let other = self.center_hz != row.center_hz
            || self.rows.front().is_some_and(|r| r.len() != row.db.len());
        if other {
            self.rows.clear();
            self.levels = None;
        }
        self.center_hz = row.center_hz;
        self.geometry = geometry;
        let (floor, peak) = crate::waterfall::row_levels(&row.db);
        // the scale follows slowly: a signal keying on and off does not make the picture flicker
        self.levels = Some(match self.levels {
            None => (floor, peak),
            Some((f, p)) => (f + (floor - f) * 0.05, p + (peak - p) * 0.05),
        });
        self.rows.push_back(row.db);
        while self.rows.len() > KEEP_ROWS {
            self.rows.pop_front();
        }
        self.version += 1;
    }

    /// How many rows the picture has.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The columns that are shown: the usable part of the band, `[from, to)`; the rest is the edge of the filter of the receiver.
    pub fn usable_columns(&self) -> (usize, usize) {
        let n = self.rows.front().map_or(0, Vec::len);
        let cut = ((0.5 - USABLE_FRACTION) * n as f64).round() as usize;
        (cut.min(n / 2), n - cut.min(n / 2))
    }

    /// The baseband frequency of the middle of a column, Hz.
    pub fn bb_of_column(&self, col: f64) -> f64 {
        self.geometry.0 + col * self.geometry.1
    }

    /// The picture as `(width, height, RGBA)`, the newest row at the top, the usable columns only; `range_db` and `style` as the
    /// waterfall of the audio has them.
    pub fn rgba(
        &self,
        range_db: f32,
        style: &crate::waterfall_look::Style,
    ) -> (usize, usize, Vec<u8>) {
        let (c0, c1) = self.usable_columns();
        let w = c1 - c0;
        let h = KEEP_ROWS;
        let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
        let mut out = Vec::with_capacity(w * h * 4);
        let (floor, peak) = self.levels.unwrap_or((0.0, 0.0));
        let (lo, span) = crate::waterfall::scale_of_active(floor, peak, floor, range_db, true);
        for r in 0..h {
            match self
                .rows
                .len()
                .checked_sub(1 + r)
                .and_then(|i| self.rows.get(i))
            {
                Some(row) => {
                    for &d in &row[c0..c1] {
                        let c = style.lut
                            [crate::waterfall::level_index(crate::waterfall::unit_of(d, lo, span))];
                        out.extend_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                }
                None => {
                    for _ in 0..w {
                        out.extend_from_slice(&ground);
                    }
                }
            }
        }
        (w, h, out)
    }
}

/// What the window keeps for the band mode.
#[derive(Default)]
pub struct BandUi {
    /// The picture of the stream.
    pub picture: BandPicture,
    /// The table of signals at the last look.
    pub tracks: Vec<TrackEntry>,
    /// The track picked in the table (kept by number).
    pub selected: Option<u32>,
    /// The baseband frequency listened to, as the thread reported it.
    pub listening: Option<f64>,
    /// Counters read at the last look: signals found, seconds of the stream.
    pub found: u64,
    /// See [`BandUi::found`].
    pub time_s: f64,
    /// The link, overload and the lost frames at the last look.
    pub link: Option<cw_sdr::LinkState>,
    /// See [`BandUi::link`].
    pub overload: bool,
    /// See [`BandUi::link`].
    pub lost: u64,
    /// The centre frequency of the receiver now, Hz.
    pub center_hz: f64,
    /// Why there is no sound.
    pub sound_error: Option<String>,
    /// The text of the centre field while it is edited.
    pub centre_edit: Option<String>,
    /// What is wrong with the typed centre.
    pub centre_note: Option<String>,
    /// The sample rate of the stream.
    pub rate: u32,
    /// The texture of the picture.
    texture: Option<egui::TextureHandle>,
    /// The version of the picture the texture shows.
    texture_version: u64,
    /// The volume of the sound, 0 to 1.
    pub volume: f32,
    /// The decoders were started with the second opinion.
    pub second: bool,
}

impl CwApp {
    /// Opens the receiver of the settings and starts the band mode. A failure is the banner; nothing is left running.
    pub(crate) fn start_band(&mut self) {
        self.start_band_with(true);
    }

    /// [`CwApp::start_band`]; `realtime` = false lets the Demo run as fast as it is read (the tests).
    pub(crate) fn start_band_with(&mut self, realtime: bool) {
        self.error_closed = None;
        self.iq_offer = None;
        let Some(model_dir) = self.model_path(crate::settings::DecoderChoice::NeuralSmall) else {
            self.ui_error = Some(txt().iq_run_no_model.to_string());
            return;
        };
        let model = match cw_iq::trackdec::load_model(&model_dir) {
            Ok(m) => m,
            Err(e) => {
                self.ui_error = Some(e.to_string());
                return;
            }
        };
        let (rx, name, _rate) =
            match sdr::open_band(&self.extra.sdr, self.exe_dir.as_deref(), realtime) {
                Ok(x) => x,
                Err(e) => {
                    self.ui_error = Some(failure_text(&e));
                    return;
                }
            };
        let device = self.extra.listen_device.clone();
        let context = self
            .extra
            .context_config_band(self.exe_dir.as_deref(), &self.cwd);
        let second = context.is_some();
        match BandRun::start(
            rx,
            name,
            model,
            self.extra.sdr.max_tracks,
            self.extra.sdr.rtty,
            device,
            context,
        ) {
            Ok(run) => {
                self.wide_detach();
                self.input_name = if run.name.is_empty() {
                    txt().sdr_demo.to_string()
                } else {
                    run.name.clone()
                };
                self.band_ui = BandUi {
                    volume: 0.5,
                    second,
                    ..BandUi::default()
                };
                run.volume(0.5);
                self.band = Some(run);
                self.sdr_ui.refused = None;
                self.ui_error = None;
            }
            Err(e) => self.ui_error = Some(e),
        }
    }

    /// Ends the band mode (the thread, the receiver and the helper with it).
    pub(crate) fn stop_band(&mut self) {
        self.band = None;
        self.band_ui.listening = None;
    }

    /// Once per frame: takes what the thread has made into the window's own state and asks for the next frame.
    pub(crate) fn band_tick(&mut self, ctx: &egui::Context) {
        let Some(run) = self.band.as_ref() else {
            return;
        };
        let ui = &mut self.band_ui;
        let mut error = None;
        let mut answers = Vec::new();
        run.with_view(|v| {
            let geometry = v.geometry;
            while let Some(row) = v.rows.pop_front() {
                ui.picture.push(row, geometry);
            }
            ui.tracks = v.tracks.clone();
            ui.found = v.found;
            ui.time_s = v.time_s;
            ui.link = v.link;
            ui.overload = v.overload;
            ui.lost = v.counters.lost_frames + v.counters.ring_drops;
            ui.center_hz = v.settings.as_ref().map_or(0.0, |s| s.center_hz);
            ui.rate = v.rate;
            ui.listening = v.listening;
            ui.sound_error = v.sound_error.clone();
            error = v.error.clone();
            if v.decoder_failed.is_some() {
                self.state.decoder_failed.clone_from(&v.decoder_failed);
            }
            if let (false, Some(s)) = (v.answers.is_empty(), &v.settings) {
                answers.push((s.clone(), std::mem::take(&mut v.answers)));
            }
        });
        for (settings, list) in answers {
            for mut a in list {
                // the centre of the window goes back unless another one was asked for since
                if let (cw_sdr::Command::Retune(hz), Err(_)) = (a.command.clone(), &a.result) {
                    crate::sdr_ui::name_frequency(&mut a, hz);
                    if self.extra.sdr.dial_hz == hz {
                        self.extra.sdr.dial_hz = settings.center_hz;
                    }
                }
                self.sdr_answer(&a, &settings);
            }
        }
        if let Some(e) = error {
            self.ui_error = Some(e);
        }
        self.feed_band_spots();
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    /// Moves the centre of the band (the strip, the band buttons, the field).
    pub(crate) fn band_set_centre(&mut self, hz: f64) {
        self.extra.sdr.dial_hz = hz;
        if let Some(run) = &self.band {
            run.retune(hz);
        }
        self.band_ui.centre_edit = None;
        self.band_ui.centre_note = None;
    }

    /// The strip under the top bar: the centre and the bands, the state of the receiver, what is found and what is listened to.
    pub(crate) fn band_strip(&mut self, ui: &mut egui::Ui) {
        let comma = crate::strings::lang().decimal_comma();
        let mut set: Option<f64> = None;
        let mut stop_listen = false;
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label(txt().band_centre);
            let mut text = self
                .band_ui
                .centre_edit
                .clone()
                .unwrap_or_else(|| sdr::dial_text(self.extra.sdr.dial_hz, comma));
            let field = ui
                .add(egui::TextEdit::singleline(&mut text).desired_width(90.0))
                .on_hover_text(txt().band_centre_tip);
            if field.has_focus() || field.changed() {
                self.band_ui.centre_edit = Some(text.clone());
            }
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                match read_dial(&text) {
                    Ok(hz) => set = Some(hz),
                    Err(note) => self.band_ui.centre_note = Some(note),
                }
            } else if field.lost_focus() {
                self.band_ui.centre_edit = None;
            }
            for (band, dial) in sdr::BANDS {
                // the stream is wider than the CW segment: its centre is above the dial, where the segment is in its lower half
                if ui.small_button(band).clicked() {
                    set = Some(dial + sdr::BAND_CENTRE_ABOVE_DIAL_HZ);
                }
            }
            if let Some(n) = &self.band_ui.centre_note {
                ui.colored_label(self.theme.warn, n);
            }
            ui.separator();
            // the name of the Demo in the language of now: the band can start before the language is set (`--band`)
            let device = self.band.as_ref().map(|run| run.name.clone());
            let who = device
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| txt().sdr_demo.to_string());
            let link = self.band_ui.link.unwrap_or(cw_sdr::LinkState::Connecting);
            let colour = crate::sdr_ui::status_colour(&self.theme, link);
            ui.colored_label(
                colour,
                fill(
                    txt().sdr_status,
                    &[
                        &who,
                        &format!("{}", self.band_ui.rate / 1000),
                        link_text(link),
                    ],
                ),
            );
            if self.band_ui.overload {
                ui.colored_label(self.theme.error, txt().overload)
                    .on_hover_text(txt().sdr_overload_tip);
            }
            if self.band_ui.lost > 0 {
                ui.colored_label(
                    self.theme.warn,
                    fill(txt().sdr_lost, &[&self.band_ui.lost.to_string()]),
                );
            }
            ui.separator();
            let decoding = self
                .band_ui
                .tracks
                .iter()
                .filter(|t| t.state == TrackState::Decoding)
                .count();
            ui.label(fill(
                txt().band_status,
                &[&self.band_ui.found.to_string(), &decoding.to_string()],
            ));
            ui.separator();
            match self.band_ui.listening {
                Some(bb) => {
                    let rf = self.band_ui.center_hz + bb;
                    ui.label(fill(txt().band_listening, &[&sdr::dial_text(rf, comma)]));
                    if ui.button(txt().band_listen_stop).clicked() {
                        stop_listen = true;
                    }
                }
                None => {
                    ui.weak(txt().band_click_tip);
                }
            }
            let mut vol = self.band_ui.volume;
            ui.label(txt().band_volume);
            if ui
                .add(egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false))
                .changed()
            {
                self.band_ui.volume = vol;
                if let Some(run) = &self.band {
                    run.volume(vol);
                }
            }
            if let Some(e) = &self.band_ui.sound_error {
                ui.colored_label(self.theme.warn, e);
            }
            // last, so that nothing moves aside for it; a long text of a driver goes on in the next row
            if let Some(n) = &self.sdr_ui.refused {
                let text = egui::RichText::new(n).color(self.theme.warn);
                ui.add(egui::Label::new(text).wrap());
            }
        });
        if let Some(hz) = set {
            self.band_set_centre(hz);
        }
        if stop_listen {
            if let Some(run) = &self.band {
                run.listen_stop();
            }
        }
    }

    /// The whole window of the band mode: the picture over the table of signals.
    pub(crate) fn band_view(&mut self, ui: &mut egui::Ui) {
        let h = ui.available_height();
        let picture_h = (h * 0.5).clamp(120.0, 420.0);
        egui::Panel::top("band-picture")
            .resizable(true)
            .default_size(picture_h)
            .size_range(80.0..=(h * 0.8).max(120.0))
            .show(ui, |ui| self.band_picture_ui(ui));
        egui::CentralPanel::default_margins().show(ui, |ui| self.band_table_ui(ui));
    }

    fn band_picture_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        self.cq.top = rect.bottom();
        let marks = self.cq_marks();
        let mut chosen: Option<f64> = None;
        let axis_h = 18.0;
        let image_rect = egui::Rect::from_min_max(rect.min + egui::vec2(0.0, axis_h), rect.max);
        let style = self.wf_style();
        let range = self.extra.wf_range_db;
        let ui_state = &mut self.band_ui;
        if ui_state.picture.version != ui_state.texture_version || ui_state.texture.is_none() {
            let (w, h, rgba) = ui_state.picture.rgba(range, &style);
            if w > 0 {
                let image = crate::waterfall::color_image(w, h, &rgba, None);
                let options = if self.extra.wf_smooth_image {
                    egui::TextureOptions::LINEAR
                } else {
                    egui::TextureOptions::NEAREST
                };
                ui_state.texture = Some(ui.ctx().load_texture("band-picture", image, options));
                ui_state.texture_version = ui_state.picture.version;
            }
        }
        let response = ui.allocate_rect(rect, egui::Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, self.theme.bg_window);
        let (c0, c1) = ui_state.picture.usable_columns();
        let cols = (c1 - c0) as f64;
        let center = ui_state.picture.center_hz.unwrap_or(ui_state.center_hz);
        if let Some(tex) = &ui_state.texture {
            painter.image(
                tex.id(),
                image_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        if cols > 0.0 {
            let x_of = |bb: f64| -> f32 {
                let col = (bb - ui_state.picture.geometry.0) / ui_state.picture.geometry.1;
                let u = (col - c0 as f64 + 0.5) / cols;
                image_rect.left() + (u as f32) * image_rect.width()
            };
            let bb_at = |x: f32| -> f64 {
                let u = f64::from((x - image_rect.left()) / image_rect.width());
                ui_state.picture.bb_of_column(u * cols + c0 as f64 - 0.5)
            };
            // the axis in kHz of the radio frequency
            let lo_rf = center + bb_at(image_rect.left());
            let hi_rf = center + bb_at(image_rect.right());
            let step = tick_step_hz((hi_rf - lo_rf).abs(), image_rect.width());
            let comma = crate::strings::lang().decimal_comma();
            let mut f = (lo_rf / step).ceil() * step;
            while f <= hi_rf {
                let x = x_of(f - center);
                painter.line_segment(
                    [
                        egui::pos2(x, rect.top() + axis_h - 4.0),
                        egui::pos2(x, rect.top() + axis_h),
                    ],
                    egui::Stroke::new(1.0, self.theme.text_dim),
                );
                painter.text(
                    egui::pos2(x + 2.0, rect.top() + 1.0),
                    egui::Align2::LEFT_TOP,
                    sdr::dial_text(f, comma)
                        .trim_end_matches('0')
                        .trim_end_matches(['.', ','])
                        .to_string(),
                    egui::FontId::monospace(10.0),
                    self.theme.text_dim,
                );
                f += step;
            }
            // the signals: a line at the frequency and the number
            for t in &ui_state.tracks {
                if t.state != TrackState::Decoding {
                    continue;
                }
                let x = x_of(t.bb_hz);
                if x < image_rect.left() || x > image_rect.right() {
                    continue;
                }
                let picked = ui_state.selected == Some(t.id);
                let colour = if picked {
                    self.theme.error
                } else {
                    self.theme.call
                };
                painter.line_segment(
                    [
                        egui::pos2(x, image_rect.top()),
                        egui::pos2(x, image_rect.top() + 14.0),
                    ],
                    egui::Stroke::new(if picked { 3.0 } else { 2.0 }, colour),
                );
            }
            // the places to call CQ (FUNC4.3): a bracket over the window that is quiet, dashed or, for the chosen one, whole
            let mut under: Option<(f64, String)> = None;
            for (i, (rf, on, words)) in marks.into_iter().enumerate() {
                let half = crate::cqplace_ui::MARK_HALF_HZ;
                let (a, b) = (x_of(rf - center - half), x_of(rf - center + half));
                let mid = 0.5 * (a + b);
                if mid < image_rect.left() || mid > image_rect.right() {
                    continue;
                }
                let w = (b - a).max(crate::cqplace_ui::MARK_MIN_PT);
                let area = egui::Rect::from_center_size(
                    egui::pos2(mid, image_rect.center().y),
                    egui::vec2(w, image_rect.height()),
                );
                let green = self.theme.ok;
                painter.rect_filled(
                    area,
                    0.0,
                    green.gamma_multiply(if on { 0.25 } else { 0.15 }),
                );
                let path = [
                    area.left_top(),
                    area.left_bottom() - egui::vec2(0.0, 1.0),
                    area.right_bottom() - egui::vec2(0.0, 1.0),
                    area.right_top(),
                ];
                if on {
                    painter.add(egui::Shape::line(
                        path.to_vec(),
                        egui::Stroke::new(2.0, green),
                    ));
                } else {
                    let line = egui::Stroke::new(1.0, green);
                    painter.extend(egui::Shape::dashed_line(&path, line, 5.0, 4.0));
                }
                let number = painter.layout_no_wrap(
                    format!("{}", i + 1),
                    egui::FontId::monospace(12.0),
                    self.theme.bg_window,
                );
                let at =
                    egui::pos2(mid, area.bottom() - 3.0) - egui::vec2(0.5, 1.0) * number.size();
                let ground =
                    egui::Rect::from_min_size(at, number.size()).expand2(egui::vec2(3.0, 0.0));
                painter.rect_filled(ground, 3.0, green);
                painter.galley(at, number, self.theme.bg_window);
                if response.hover_pos().is_some_and(|p| area.contains(p)) {
                    under = Some((rf, words));
                }
            }
            if let Some(bb) = ui_state.listening {
                let x = x_of(bb);
                painter.line_segment(
                    [
                        egui::pos2(x, image_rect.top()),
                        egui::pos2(x, image_rect.bottom()),
                    ],
                    egui::Stroke::new(1.0, self.theme.ok),
                );
            }
            // a click listens at that frequency; the nearest signal of the table is picked with it
            if let Some(pos) = response.hover_pos().filter(|p| image_rect.contains(*p)) {
                let rf = center + bb_at(pos.x);
                let words = under.as_ref().map(|u| u.1.clone());
                response.clone().on_hover_text(
                    words.unwrap_or_else(|| format!("{} kHz", sdr::dial_text(rf, comma))),
                );
            }
            if response.clicked() && under.is_some() {
                chosen = under.map(|u| u.0);
            } else if response.clicked() {
                if let Some(pos) = response
                    .interact_pointer_pos()
                    .filter(|p| image_rect.contains(*p))
                {
                    let bb = bb_at(pos.x);
                    let near = ui_state
                        .tracks
                        .iter()
                        .filter(|t| t.state == TrackState::Decoding)
                        .min_by(|a, b| (a.bb_hz - bb).abs().total_cmp(&(b.bb_hz - bb).abs()))
                        .filter(|t| (t.bb_hz - bb).abs() <= PICK_HZ)
                        .map(|t| (t.id, t.bb_hz));
                    let at = near.map_or(bb, |(_, f)| f);
                    ui_state.selected = near.map(|(id, _)| id);
                    if let Some(run) = &self.band {
                        run.listen_bb(at);
                    }
                }
            }
        }
        if let Some(hz) = chosen {
            self.cq_select(hz);
        }
    }

    fn band_table_ui(&mut self, ui: &mut egui::Ui) {
        let comma = crate::strings::lang().decimal_comma();
        if self.band_ui.tracks.is_empty() {
            ui.weak(txt().band_empty);
            return;
        }
        let center = self.band_ui.center_hz;
        let tracks = self.band_ui.tracks.clone();
        let mut pick: Option<(u32, f64)> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // the stripes run to the right edge of the panel (U21)
                let right = ui.max_rect().right();
                egui::Grid::new("band-table")
                    .striped(true)
                    .num_columns(5)
                    .show(ui, |ui| {
                        ui.strong(txt().band_col_freq);
                        ui.strong(txt().band_col_snr);
                        ui.strong(txt().band_col_state);
                        crate::textpanel::fill_cell(ui, right, |ui| ui.strong(txt().band_col_text));
                        ui.end_row();
                        for t in &tracks {
                            let rf = t.rf_hz.unwrap_or(center + t.bb_hz);
                            let picked = self.band_ui.selected == Some(t.id);
                            let listened = self
                                .band_ui
                                .listening
                                .is_some_and(|b| (b - t.bb_hz).abs() < 1.0);
                            let label = format!(
                                "{}{}",
                                if listened { "♪ " } else { "" },
                                sdr::dial_text(rf, comma)
                            );
                            if ui.selectable_label(picked, label).clicked() {
                                pick = Some((t.id, t.bb_hz));
                            }
                            ui.label(format!("{:.0}", t.snr_db));
                            ui.label(state_text(t.state));
                            crate::textpanel::fill_cell(ui, right, |ui| {
                                ui.label(t.text.replace('\n', " "))
                            });
                            ui.end_row();
                        }
                    });
            });
        if let Some((id, _)) = pick {
            self.band_ui.selected = Some(id);
            if let Some(run) = &self.band {
                run.listen_track(id);
            }
        }
    }
}

/// The word for the state of a track.
pub fn state_text(s: TrackState) -> &'static str {
    match s {
        TrackState::Decoding => txt().band_state_decoding,
        TrackState::Ended => txt().band_state_ended,
        TrackState::Skipped => txt().band_state_skipped,
        TrackState::Shed => txt().band_state_shed,
        TrackState::Broken => txt().band_state_broken,
    }
}

/// The distance between the marks of the axis, Hz: 1, 2 or 5 times a power of ten, so that the marks are about 90 pixels apart.
pub fn tick_step_hz(span_hz: f64, width_px: f32) -> f64 {
    let want = span_hz / f64::from(width_px.max(1.0)) * 90.0;
    let mut step = 1.0;
    while step < want {
        for m in [1.0, 2.0, 5.0] {
            if step * m >= want {
                return step * m;
            }
        }
        step *= 10.0;
    }
    step
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn row(center: Option<f64>, n: usize, hot: usize) -> WaterRow {
        let mut db = vec![-90.0f32; n];
        db[hot] = -30.0;
        WaterRow {
            t_s: 0.0,
            center_hz: center,
            db,
        }
    }

    fn band_app(dir: &str) -> CwApp {
        let d = std::env::temp_dir().join(format!("cw-app-band-{}-{dir}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut s = crate::settings::Settings::default();
        s.sdr.use_sdr = true;
        s.sdr.mode = sdr::MODE_BAND.into();
        s.sdr.dial_hz = 7_048_000.0;
        let mut app = CwApp::with_settings(s, d.join("settings.json"));
        app.model = Some(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
        );
        app
    }

    fn frame(app: &mut CwApp, ctx: &egui::Context) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1100.0, 760.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.drain_while_hidden(ui.ctx()); // `App::logic`, before every `ui`
            app.main_layout(ui, app.effective_decoder());
        });
        out.textures_delta.clear();
    }

    /// FUNC7.6: with the window minimized eframe calls only `App::logic`; the band and its readings are taken all the same.
    #[test]
    fn the_band_goes_on_without_the_window_being_drawn() {
        let mut app = band_app("hidden");
        app.start_band_with(false);
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        assert_eq!(
            app.bar_state_now(),
            crate::compact::BarState::Running,
            "the small bar does not say that it is stopped"
        );
        let ctx = egui::Context::default();
        let t0 = std::time::Instant::now();
        while app.band_ui.tracks.is_empty() && t0.elapsed() < std::time::Duration::from_secs(60) {
            app.drain_while_hidden(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(!app.band_ui.tracks.is_empty() && app.band_ui.picture.len() > 0);
        app.stop();
    }

    #[test]
    fn the_band_finds_the_signals_of_the_demo_listens_retunes_and_stops_clean() {
        let mut app = band_app("life");
        app.start_band_with(false);
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        assert!(!crate::sdr_ui::sdr_wanted(&app.extra.sdr));
        let ctx = egui::Context::default();
        let t0 = std::time::Instant::now();
        while app.band_ui.tracks.len() < 6 && t0.elapsed() < std::time::Duration::from_secs(60) {
            frame(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(app.band_ui.tracks.len(), 6, "{:?}", app.band_ui.tracks);
        assert!(app.band_ui.picture.len() > 20);
        // the strongest-first order does not matter; the signals are where the Demo put them, to the resolution of the detector
        let mut rf: Vec<f64> = app
            .band_ui
            .tracks
            .iter()
            .map(|t| t.rf_hz.unwrap())
            .collect();
        rf.sort_by(f64::total_cmp);
        for (got, want) in rf
            .iter()
            .zip([-31_000.0, -17_500.0, -4_000.0, 6_500.0, 14_000.0, 27_000.0])
        {
            assert!((got - (7_048_000.0 + want)).abs() < 60.0, "{rf:?}");
        }
        // listening to a track of the table
        let id = app.band_ui.tracks[0].id;
        app.band.as_ref().unwrap().listen_track(id);
        let t1 = std::time::Instant::now();
        while app.band_ui.listening.is_none() && t1.elapsed() < std::time::Duration::from_secs(10) {
            frame(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(app.band_ui.listening.is_some());
        // a new centre frequency starts the picture on the new axis and ends the listening
        app.band_set_centre(7_060_000.0);
        let t2 = std::time::Instant::now();
        while app.band_ui.picture.center_hz != Some(7_060_000.0)
            && t2.elapsed() < std::time::Duration::from_secs(20)
        {
            frame(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(app.band_ui.picture.center_hz, Some(7_060_000.0));
        assert_eq!(app.extra.sdr.dial_hz, 7_060_000.0);
        app.stop();
        assert!(app.band.is_none() && app.band_ui.listening.is_none());
        assert!(app.ui_error.is_none(), "{:?}", app.ui_error);
    }

    /// T67.19: the stations of the Demo send texts, so the band mode shows what it is for: a list of callsigns.
    #[test]
    fn the_band_reads_the_stations_of_the_demo() {
        let mut app = band_app("texts");
        app.start_band_with(false);
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let ctx = egui::Context::default();
        let calls = ["DL1ABC", "SP9ABC", "EA3XYZ", "OK1XYZ", "OH2XYZ", "LA5ABC/B"];
        let mut read = std::collections::BTreeSet::<&str>::new();
        let t0 = std::time::Instant::now();
        while read.len() < calls.len() && t0.elapsed() < std::time::Duration::from_secs(240) {
            app.drain_while_hidden(&ctx);
            for t in &app.band_ui.tracks {
                read.extend(calls.iter().filter(|c| t.text.contains(**c)));
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(read.len(), calls.len(), "{read:?} {:?}", app.band_ui.tracks);
        app.stop();
    }

    /// The texts of the status bar.
    fn status_texts(app: &CwApp) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(2400.0, 60.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            app.status_bar(ui);
        });
        out.textures_delta.clear();
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        };
        out.shapes.iter().filter_map(text).collect()
    }

    /// T67.19: while the band is received the bars speak of the band: its time, "All", its model, no AFC, the rule of the contest about decoding
    /// every signal and the Assisted tag. What was chosen for one signal (one signal or RTTY, the classic decoder) comes back after it.
    #[test]
    fn the_bars_say_what_the_band_mode_does() {
        use crate::settings::{DecoderChoice, ModeChoice, ProfileChoice};
        use crate::strings::fill;
        let mut app = band_app("bars");
        let entry = cw_lang::contest::ContestEntry {
            mode: cw_lang::contest::ContestMode::Cw,
            id: "one".into(),
            name: "one".into(),
            exchange: cw_lang::ExchangeFormat::RstAny,
            source: "https://x".into(),
            verified: None,
            notes: String::new(),
            decoder_rule: cw_lang::contest::DecoderRule::SingleOk,
            decoder_rule_note: String::new(),
            decoder_rule_source: String::new(),
            decoder_rule_kind: None,
            decoder_rule_date: None,
        };
        app.contest_entries = vec![entry];
        app.switch_workspace(crate::workspace::Workspace::Contest);
        app.extra.profile = ProfileChoice::Contest;
        app.extra.contest_id = "one".into();
        app.decoder_by_mode = [DecoderChoice::Classic; 2];
        app.mode = ModeChoice::Single;
        app.extra.afc = true;
        app.extra.tnc_port = "COM9".into();
        app.extra.context = true;
        app.lm_available = true;
        assert!(
            app.marks_note().is_some(),
            "the marks need the neural decoder"
        );
        let model = std::path::Path::new(cw_iq::trackdec::DEFAULT_MODEL_DIR)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let has = |texts: &[String], t: &str| texts.iter().any(|x| x == t);
        let mode = |name: &str| fill(txt().status_mode, &[name]);
        for rtty in [false, true] {
            app.extra.rtty_enabled = rtty;
            let one = if rtty {
                mode(txt().mode_rtty)
            } else {
                mode(txt().mode_single)
            };
            let check_one_signal = |app: &CwApp| {
                let texts = status_texts(app);
                assert!(has(&texts, &one), "{rtty}: {texts:?}");
                assert_eq!(has(&texts, txt().afc_on), !rtty, "{texts:?}");
                let port = app.tnc_state_now().0;
                assert_eq!(has(&texts, &port), !rtty, "{texts:?}");
                assert_eq!(app.contest_label("one").contains("[CW]"), rtty);
                assert_eq!(app.second_off_reason(), Some(txt().second_opinion_cw));
                assert!(
                    !texts.iter().any(|t| t.contains(&model)),
                    "{rtty}: {texts:?}"
                );
                assert!(app.rule_warning().is_none() && !app.assisted_tag_shown());
                assert!(!app.mode_is_fixed());
            };
            check_one_signal(&app);
            app.start_band_with(false);
            assert!(app.band.is_some(), "{:?}", app.ui_error);
            let ctx = egui::Context::default();
            let t0 = std::time::Instant::now();
            while app.band_ui.time_s < 3.0 && t0.elapsed() < std::time::Duration::from_secs(60) {
                app.drain_while_hidden(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(app.band_ui.time_s >= 3.0, "{}", app.band_ui.time_s);
            let texts = status_texts(&app);
            let time = crate::settings_ui::decimal_text(app.band_ui.time_s, 1);
            assert!(has(&texts, &fill(txt().time, &[&time])), "{texts:?}");
            assert!(has(&texts, &mode(txt().sdr_mode_band)), "{texts:?}");
            assert!(texts.iter().any(|t| t.contains(&model)), "{texts:?}");
            assert!(!has(&texts, txt().afc_on) && !has(&texts, txt().afc_off));
            assert!(!has(&texts, &app.rtty_status()), "{texts:?}");
            let rule = app.rule_warning().expect("every signal is decoded");
            assert!(has(&texts, rule), "{texts:?}");
            assert!(app.assisted_tag_shown() && app.mode_is_fixed());
            // nothing of one signal: the port that gets its text, the marks in it
            assert!(!has(&texts, &app.tnc_state_now().0), "{texts:?}");
            assert!(!has(&texts, app.marks_status_text()), "{texts:?}");
            // the Context tab speaks of the decoder of the band: CW, the neural one, which revises nothing on the way
            assert!(!app.contest_label("one").contains("[CW]"));
            assert_eq!(app.second_off_reason(), None);
            let rolling = app.rolling_off_reason();
            assert_eq!(rolling, Some(txt().context_rolling_band));
            app.stop_band();
            check_one_signal(&app);
        }
    }

    #[test]
    fn a_refused_centre_is_said_and_the_window_shows_the_one_received() {
        let mut app = band_app("refused");
        app.start_band_with(true);
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let ctx = egui::Context::default();
        let centre = app.extra.sdr.dial_hz;
        // the Demo receives up to 30 MHz
        app.band_set_centre(50.0e6);
        let t0 = std::time::Instant::now();
        while app.sdr_ui.refused.is_none() {
            assert!(t0.elapsed() < std::time::Duration::from_secs(20));
            frame(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(app.extra.sdr.dial_hz, centre);
        assert!(app.sdr_ui.refused.as_deref().unwrap().contains("range"));
        app.stop_band();
    }

    #[test]
    fn the_top_bar_button_starts_and_stops_the_band_and_nothing_else_runs() {
        let mut app = band_app("toggle");
        app.toggle_run();
        assert!(app.band.is_some() && app.worker.is_none() && app.sdr.is_none());
        app.toggle_run();
        assert!(app.band.is_none());
    }

    /// T67.7: the band has its own decoder, so the switch of the second opinion works while it runs whatever is chosen for the single signal;
    /// a change of the switch waits for the next start, and the window knows it.
    #[test]
    fn the_band_keeps_the_second_opinion_it_was_started_with() {
        let mut app = band_app("second");
        app.exe_dir = None;
        app.cwd = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        app.lm_available = true;
        app.extra.context = true;
        app.extra.second_opinion = true;
        app.decoder_by_mode = [crate::settings::DecoderChoice::Classic; 2];
        assert!(app.second_off_reason().is_some(), "the classic decoder");
        assert!(!app.band_second_is_old(), "no band runs");
        app.start_band_with(true);
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        assert!(app.band_ui.second, "switched on");
        assert!(app.second_off_reason().is_none());
        app.extra.rtty_enabled = true;
        assert!(app.second_off_reason().is_none());
        assert!(!app.band_second_is_old());
        app.extra.second_opinion = false;
        assert!(app.band_second_is_old());
        app.stop_band();
        assert!(!app.band_second_is_old());
        app.start_band_with(true);
        assert!(!app.band_ui.second && !app.band_second_is_old());
        // the context switched off takes it away too: off is what the band was started with
        app.extra.context = false;
        assert!(!app.band_second_is_old() && app.second_off_reason().is_some());
        app.stop_band();
    }

    #[test]
    fn the_axis_marks_are_one_two_or_five_times_a_power_of_ten() {
        // 90 kHz over 900 px: a mark every 10 kHz or so
        assert_eq!(tick_step_hz(90_000.0, 900.0), 10_000.0);
        assert_eq!(tick_step_hz(90_000.0, 450.0), 20_000.0);
        assert_eq!(tick_step_hz(90_000.0, 300.0), 50_000.0);
        assert_eq!(tick_step_hz(2_000.0, 900.0), 200.0);
    }

    #[test]
    fn a_new_centre_frequency_starts_the_picture_again() {
        let mut p = BandPicture::default();
        for _ in 0..3 {
            p.push(row(Some(7_000_000.0), 256, 40), (-48_000.0, 375.0));
        }
        assert_eq!(p.len(), 3);
        p.push(row(Some(7_010_000.0), 256, 40), (-48_000.0, 375.0));
        assert_eq!(p.len(), 1);
        assert_eq!(p.center_hz, Some(7_010_000.0));
    }

    #[test]
    fn the_picture_shows_the_usable_columns_newest_row_on_top_and_a_signal_bright() {
        let mut p = BandPicture::default();
        p.push(row(Some(7_000_000.0), 256, 100), (-48_000.0, 375.0));
        p.push(row(Some(7_000_000.0), 256, 120), (-48_000.0, 375.0));
        let (c0, c1) = p.usable_columns();
        assert!(c0 > 0 && c1 < 256 && c1 - c0 > 200);
        let style = crate::waterfall_look::Style::default();
        let (w, h, rgba) = p.rgba(45.0, &style);
        assert_eq!((w, h), (c1 - c0, KEEP_ROWS));
        assert_eq!(rgba.len(), w * h * 4);
        // the newest row (top) has its signal at column 120, the older one at 100; the bright pixel differs from the noise
        let px = |r: usize, c: usize| rgba[(r * w + c) * 4..(r * w + c) * 4 + 3].to_vec();
        assert_ne!(px(0, 120 - c0), px(0, 100 - c0));
        assert_ne!(px(1, 100 - c0), px(1, 120 - c0));
        assert_eq!(px(0, 100 - c0), px(1, 120 - c0));
        // rows not yet written have the ground
        assert_eq!(px(10, 5), px(11, 5));
    }

    #[test]
    fn the_column_of_a_frequency_is_where_the_geometry_says() {
        let mut p = BandPicture::default();
        p.push(row(Some(7_000_000.0), 256, 0), (-48_000.0, 375.0));
        assert!((p.bb_of_column(0.0) + 48_000.0).abs() < 1e-9);
        assert!((p.bb_of_column(128.0) - 0.0).abs() < 1e-9);
    }
}
