//! The waterfall panel (T15.11, T39.2): the image, the tuning by mouse and wheel, the axis, the level meter of the top bar.
//! Two directions (T39.2): vertical (time runs down, frequency across: the usual one) and horizontal (time runs to the
//! right, the newest at the right edge; frequency runs down, the lowest at the top; each station's callsign stands at the
//! right edge at the height of its tone, as in CW Skimmer). The arithmetic is in `waterfall.rs`.

use crate::app::CwApp;
use crate::settings::ModeChoice;
use crate::strings::{fill, s as txt};
use crate::waterfall::{
    axis_ticks_in, card_label, click_freq_in_range, hover_freq, hz_to_span_frac,
    outside_tune_range, place_labels, place_top_labels, segments_for, span_fracs,
    span_to_image_frac, time_ticks, wheel_to_freq_by, Style, TopLabel, TopLabelSpans, ROWS,
};
use crate::waterfall_look::{look_of, Kind};

/// The horizontal span a label takes on the top edge of the vertical view at `x`, as `wf_label` draws it (its side rule and
/// its backing), points (S-1).
fn top_label_span(x: f32, left: bool, w: f32, rect: egui::Rect) -> (f32, f32) {
    let left = left && x - LABEL_GAP - w >= rect.left() || x + LABEL_GAP + w > rect.right();
    let at = if left {
        x - LABEL_GAP - w
    } else {
        x + LABEL_GAP
    };
    (at - 2.0, at + w + 2.0)
}

/// The note for a tuning that lies outside the picture of the span (`None` when it is inside): an arrow towards it and the
/// frequency. In the vertical view the arrow points right or left, in the horizontal view (frequency runs down) down or up.
pub(crate) fn off_view_text(span: &str, hz: f64, horizontal: bool) -> Option<String> {
    let v = hz_to_span_frac(span, hz);
    if (0.0..=1.0).contains(&v) {
        return None;
    }
    let arrow = match (horizontal, v > 1.0) {
        (false, true) => "→",
        (false, false) => "←",
        (true, true) => "↓",
        (true, false) => "↑",
    };
    Some(format!("{arrow} {hz:.0} Hz"))
}

/// Distance of the label of a marker from its line, points.
pub(crate) const LABEL_GAP: f32 = 5.0;
/// The width of the label strip of the horizontal view in characters (T39.39): a callsign with its `CQ` fits.
pub(crate) const LABEL_CHARS: usize = 14;

/// The width of the label strip at the right edge of the horizontal view (T39.39): fixed while the labels are on (`char_w` is
/// the width of `LABEL_CHARS` characters, at most 40% of the picture), so the picture does not change width when a label
/// appears or goes; none while they are off.
pub(crate) fn label_strip_width(labels_on: bool, char_w: f32, whole_w: f32) -> f32 {
    if labels_on {
        (char_w + 2.0 * LABEL_GAP).min(whole_w * 0.4)
    } else {
        0.0
    }
}

/// Height of the strip with the frequency axis under the image (vertical view), points.
const AXIS_H: f32 = 18.0;
/// Width of the strip with the frequency axis at the left of the horizontal view, points.
const AXIS_W: f32 = 52.0;
/// Height of the bar under the picture (T39.25): the quick choice of the span and the button of the settings panel. It is
/// outside the picture, so neither covers the signal, the labels or the axis, in any view.
pub(crate) const BAR_H: f32 = 26.0;
/// The swing of a ridge line in the horizontal view, in rows (the vertical view swings by 3.2 rows; T39.26).
const RIDGE_SWING_H: f32 = 0.6;
/// The smallest bar that holds the buttons (their height is 22 points).
const BAR_MIN_H: f32 = 22.0;
/// Smallest distance between two callsign labels of the horizontal view, points (one line of the 12-point font).
const LABEL_ROW_H: f32 = 17.0;
/// Length of the short tone mark at each edge of the horizontal picture, points: the keying in the middle stays visible (T39.12).
const TONE_MARK_LEN: f32 = 10.0;
/// Size of the edge flash of the vertical view, points: across the picture and along it (UX38-2).
const FLASH_V: egui::Vec2 = egui::vec2(16.0, 6.0);
/// Distance of the vertical flash from the top of the picture, points: below the row of the labels (the tone's label is at the
/// top, and the flash must not cover its first digit, UX38b-2).
const FLASH_V_TOP: f32 = LABEL_ROW_H + 3.0;
/// Size of the edge flash of the horizontal view, points: along the picture and across it (UX38-2).
const FLASH_H: egui::Vec2 = egui::vec2(6.0, 16.0);
/// The level from which a station's edge flash shows (T39.22).
const FLASH_LEVEL: f32 = 0.3;
/// Dash and gap of the dashed line of the RTTY space tone in the horizontal view, points.
const DASH_LEN: f32 = 4.0;

/// The width of the settings panel of the waterfall when it opens (T39.28).
const WF_PANEL_W: f32 = 320.0;
/// The smallest height of the settings panel of the waterfall; below it the panel is moved up, not made smaller (T39.28).
const WF_PANEL_MIN_H: f32 = 160.0;
/// The gap between the settings panel and the edges of the window (T39.28).
const WF_PANEL_EDGE: f32 = 4.0;

/// The id of the settings window of one opening (T39.28): see `CwApp::wf_panel_epoch`.
pub(crate) fn wf_panel_id(epoch: u32) -> egui::Id {
    egui::Id::unique(("wf-settings-panel", epoch))
}

/// The split of a waterfall panel `h` points high into the picture and the strip of the frequency axis under it (vertical
/// view). The axis keeps its strip when the panel has room for it; the picture takes what is left. Their sum is always
/// `h`, so the panel never has to grow to hold its parts (T39.1).
pub fn picture_and_axis(h: f32) -> (f32, f32) {
    let h = h.max(0.0);
    let axis = AXIS_H.min(h);
    (h - axis, axis)
}

/// The split of a waterfall panel `h` points high into the picture and the bar under it (T39.25). The bar is the whole of
/// its height when the panel is very short, and never more than `BAR_H`.
pub fn picture_and_bar(h: f32) -> (f32, f32) {
    let h = h.max(0.0);
    let bar = BAR_H.min(h);
    (h - bar, bar)
}

/// A tone of the picture in the horizontal view: its colour, its text at the right edge (`None`: a line only) and whether it
/// is the thin line of the RTTY space tone.
struct Marker {
    hz: f64,
    colour: egui::Color32,
    label: Option<String>,
    plain: bool,
    /// The label is a callsign or an RTTY tone (T39.32): such labels are placed first; a frequency label only where it fits at its tone.
    call: bool,
}

impl CwApp {
    /// What a click at `hz` means with the confirmed tracks seen in the picture (T39.67): a track within 30 Hz takes the
    /// click; the "station out of reach" case exists only in the one-signal view, the only one with a capture range.
    pub(crate) fn click_target(&self, hz: f64) -> cw_engine::waterfall::ClickTarget {
        // with no capture range (many signals) the station is never "out of reach": `d > inf` is false
        let capture = if self.mode == ModeChoice::Single {
            self.extra.capture_hz
        } else {
            f64::INFINITY
        };
        self.state.tracks.resolve(hz, capture)
    }

    /// The words under the cursor (T39.67): for a station that lies beyond the capture range, where it is; for a click that a track
    /// takes, where the click goes (`1170 → 1150 Hz`).
    pub(crate) fn far_station_note(&self, hz: f64) -> Option<String> {
        match self.click_target(hz) {
            cw_engine::waterfall::ClickTarget::Far { station_hz, .. } => Some(
                txt()
                    .wf_station_far
                    .replace("{}", &format!("{station_hz:.0}")),
            ),
            cw_engine::waterfall::ClickTarget::Snapped(to) if (to - hz).abs() >= 2.5 => Some(fill(
                txt().wf_snap_to,
                &[&format!("{hz:.0}"), &format!("{to:.0}")],
            )),
            _ => None,
        }
    }

    /// An action of the queue "Next Best Station" (T50.4) for the station with the key (`epoch`, `channel`); `channel: None` is the current
    /// choice. A key that is out of date does nothing. "Listen" tunes the sound of this program to the station (as a click on the waterfall
    /// does); no command goes to a radio, the log or the network, whatever the action.
    pub(crate) fn sap_act(
        &mut self,
        kind: cw_lang::sap::ActionKind,
        channel: Option<u32>,
        epoch: u32,
    ) {
        let now = self.state.stream_time_s;
        let out = self.state.sap.act(
            cw_lang::sap::Action {
                kind,
                epoch,
                channel,
            },
            now,
        );
        if let cw_lang::sap::Outcome::Listen(ch) = out {
            let rows = self.state.radar.rows(now, self.worker.is_some());
            if let Some(r) = rows.iter().find(|r| r.channel == ch) {
                self.listen_to(r.freq_hz.round());
            }
        }
    }

    /// Switches to the one-signal view tuned to `hz` (a click in the waterfall while many signals
    /// are decoded, or the menu entry "listen here").
    pub(crate) fn listen_to(&mut self, hz: f64) {
        if self.extra.rtty_enabled {
            // as in MMTTY: the click puts the mark tone there (the AFC pulls in from it)
            self.set_rtty_mark(hz);
            return;
        }
        if outside_tune_range(hz) {
            // outside 200-3500 Hz (the menu on the dimmed part): the tuning stays, the status bar says so (T39.61)
            self.note_cw_out_of_range();
            return;
        }
        if self.mode != ModeChoice::Single {
            self.mode = ModeChoice::Single;
            // text of earlier signals does not belong to the other view
            self.state.channels.retain(|c| !c.closed);
        }
        self.freq_hz = hz;
        self.clear_cw_note();
        self.pending_mode_send = true;
    }

    /// The span of the picture that is drawn: the one of the setting, widened in RTTY when it
    /// would hide a tone (the tones and the centre are always in view).
    pub(crate) fn shown_span(&self) -> &'static str {
        let chosen = crate::waterfall::SPAN_NAMES
            .into_iter()
            .find(|n| *n == self.extra.wf_span)
            .unwrap_or("full");
        let rtty = &self.extra.rtty;
        let tones = self.extra.rtty_enabled.then_some((
            rtty.center_hz - 0.5 * rtty.shift_hz,
            rtty.center_hz + 0.5 * rtty.shift_hz,
        ));
        crate::waterfall::span_for_tones(chosen, tones)
    }

    /// Whether the picture runs horizontally (the setting `wf_orient`, T39.2).
    pub(crate) fn wf_horizontal(&self) -> bool {
        self.extra.wf_orient == "horizontal"
    }

    /// The callsign label of each channel whose callsign is known (T39.2), from the cards per channel. Those cards exist
    /// only where they are drawn (the multi mode with the switch on), so the labels are there too, as on the page.
    pub(crate) fn channel_call_labels(&self) -> Vec<(u32, String)> {
        // the Learn area names no callsign on the waterfall: it would give the answer away before the text is revealed (T49.19, as on the page)
        if self.extra.workspace_kind() == crate::workspace::Workspace::Learn {
            return Vec::new();
        }
        if !self.per_channel_wanted() {
            // the single mode (T39.36): one channel follows the best signal, so it is the main track; its label is the call of the
            // exchange card (the one bank of this mode), at its tone
            if self.mode == ModeChoice::Single && !self.extra.rtty_enabled {
                let areas = self.state.exch.areas(self.zone_table());
                let label = card_label(areas.run.call.as_deref(), areas.caller.call.as_deref());
                return self
                    .state
                    .channels
                    .iter()
                    .filter(|c| !c.closed)
                    .filter_map(|c| label.clone().map(|l| (c.id, l)))
                    .collect();
            }
            return Vec::new();
        }
        let cards = self.state.exch.channel_cards(self.zone_table());
        cards
            .iter()
            .filter_map(|card| {
                card_label(
                    card.areas.run.call.as_deref(),
                    card.areas.caller.call.as_deref(),
                )
                .map(|label| (card.channel, label))
            })
            .collect()
    }

    /// The look of the picture as the settings give it (T39.22).
    pub(crate) fn wf_style(&self) -> Style {
        Style::of(&self.extra.wf_look, self.extra.wf_fade_pct)
    }

    /// How far the rows have slid towards the next one, `0..=1` (smooth scrolling, T39.22): the time since the last row over
    /// the time between rows. Zero when the scrolling is stepped or nothing is being read.
    pub(crate) fn scroll_frac(&self, ui: &egui::Ui) -> f32 {
        if !self.extra.wf_smooth_scroll || self.worker.is_none() || self.wf_row_at <= 0.0 {
            return 0.0;
        }
        let now = ui.input(|i| i.time);
        (((now - self.wf_row_at) / self.wf_row_gap.max(0.01)) as f32).clamp(0.0, 1.0)
    }

    /// The texture of the picture: made again when the rows, the level settings, the look, the smoothing, the glow or the
    /// direction changed. A ridge look draws lines instead and needs no texture (T39.22).
    fn refresh_waterfall_texture(&mut self, ui: &mut egui::Ui) {
        let version = self.state.waterfall.version();
        if version != self.texture_version {
            // the time between two rows is measured: the smooth scrolling follows the rate of the engine
            let now = ui.input(|i| i.time);
            if self.wf_row_at > 0.0 {
                let gap = (now - self.wf_row_at).clamp(0.01, 1.0);
                self.wf_row_gap = if self.wf_row_gap > 0.0 {
                    self.wf_row_gap + 0.2 * (gap - self.wf_row_gap)
                } else {
                    gap
                };
            }
            self.wf_row_at = now;
        }
        let amber = self.theme.wf_amber;
        // the level settings: Auto and the contrast (an offset under Auto); a change draws the rows again
        let levels = (self.extra.wf_auto, self.extra.wf_range_db.to_bits());
        let horizontal = self.wf_horizontal();
        let look_same = self.texture_style.0 == self.extra.wf_look
            && self.texture_style.1 == self.extra.wf_fade_pct;
        let smooth = self.extra.wf_smooth_image;
        let glow = self.extra.wf_bloom;
        if self.texture.is_none()
            || self.texture_version != version
            || self.texture_amber != amber.is_some()
            || self.texture_levels != levels
            || self.texture_horizontal != horizontal
            || !look_same
            || self.texture_smooth != smooth
            || self.texture_bloom != glow
        {
            self.texture_amber = amber.is_some();
            self.texture_levels = levels;
            self.texture_horizontal = horizontal;
            self.texture_style = (self.extra.wf_look.clone(), self.extra.wf_fade_pct);
            self.texture_smooth = smooth;
            self.texture_bloom = glow;
            self.texture_version = version;
            let style = self.wf_style();
            if style.kind == Kind::Ridge {
                self.bloom_tex = None;
                return;
            }
            let (w, h, rgba) = if horizontal {
                self.state.waterfall.rgba_horizontal(
                    self.extra.wf_range_db,
                    self.extra.wf_auto,
                    &style,
                )
            } else {
                self.state
                    .waterfall
                    .rgba(self.extra.wf_range_db, self.extra.wf_auto, &style)
            };
            let options = if smooth {
                egui::TextureOptions::LINEAR
            } else {
                egui::TextureOptions::NEAREST
            };
            // the glow of the picture (not on the light look, as the mockup): the same picture, blurred and lifted
            if glow && !style.light {
                let halo = crate::waterfall::bloom_rgba(w, h, &rgba);
                let image = crate::waterfall::color_image(w, h, &halo, amber);
                match &mut self.bloom_tex {
                    Some(b) => b.set(image, options),
                    None => {
                        self.bloom_tex =
                            Some(ui.ctx().load_texture("waterfall-glow", image, options));
                    }
                }
            } else {
                self.bloom_tex = None;
            }
            let image = crate::waterfall::color_image(w, h, &rgba, amber);
            match &mut self.texture {
                Some(t) => t.set(image, options),
                None => {
                    self.texture = Some(ui.ctx().load_texture("waterfall", image, options));
                }
            }
        }
    }

    /// The colours of a label on the picture: its text and the backing under it. The light look (Papier) has dark ink
    /// on a light backing; the others have `ink` on a dark one (T39.22).
    pub(crate) fn label_colours(&self, ink: egui::Color32) -> (egui::Color32, egui::Color32) {
        if look_of(&self.extra.wf_look).light {
            (
                egui::Color32::from_rgb(0x12, 0x23, 0x4a),
                egui::Color32::from_white_alpha(224),
            )
        } else {
            (ink, egui::Color32::from_black_alpha(150))
        }
    }

    /// The picture itself: the texture (or the ridge lines), crop `uv`, the brightness of the setting, the glow over it.
    /// `frac` slides the rows (smooth scrolling); the picture is clipped to `rect`.
    fn paint_picture(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        uv: egui::Rect,
        horizontal: bool,
        frac: f32,
        style: &Style,
    ) {
        let clipped = painter.with_clip_rect(rect);
        if style.kind == Kind::Ridge {
            self.draw_ridges(&clipped, rect, uv, horizontal, frac, style);
            return;
        }
        let Some(t) = &self.texture else {
            return;
        };
        let level: u32 = self.extra.wf_brightness_pct.min(100);
        let tint = self.theme.wf_tint;
        let scale = |c: u8| (u32::from(c) * level / 100) as u8;
        let col = egui::Color32::from_rgb(scale(tint.r()), scale(tint.g()), scale(tint.b()));
        // one row (or column) of the picture is the step of the sliding
        let cell = if horizontal {
            rect.width()
        } else {
            rect.height()
        } / crate::waterfall::ROWS as f32;
        let shift = if horizontal {
            egui::vec2(-frac * cell, 0.0)
        } else {
            egui::vec2(0.0, frac * cell)
        };
        let at = rect.translate(shift);
        clipped.image(t.id(), at, uv, col);
        if let Some(g) = &self.bloom_tex {
            clipped.image(g.id(), at, uv, egui::Color32::from_white_alpha(90));
        }
    }

    /// The ridge look (T39.22, the mockup's "Grzbiety"): every row is a profile line that rises with the level, the newest
    /// at the top (vertical) or at the right edge (horizontal); each row covers the ones behind it with the ground colour.
    fn draw_ridges(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        uv: egui::Rect,
        horizontal: bool,
        frac: f32,
        style: &Style,
    ) {
        const RIDGE_ROWS: usize = 46;
        const POINTS: usize = 120;
        // the mockup's canvas is 270 units high: the row step and the padding are in those units
        let step = 1.0 / (RIDGE_ROWS as f32 - 4.0);
        // the horizontal view: the rows are the columns of time, so a profile that swings by 3.2 rows made dense zigzags over
        // the whole picture; the swing is smaller there (T39.26, B5)
        let amp = step * if horizontal { RIDGE_SWING_H } else { 3.2 };
        let pad = 2.0 / 270.0;
        let (from, to) = if horizontal {
            (uv.min.y, uv.max.y)
        } else {
            (uv.min.x, uv.max.x)
        };
        let (range, auto) = (self.extra.wf_range_db, self.extra.wf_auto);
        // (along the frequency, across the rows) in `0..=1` to a point of the rectangle
        let at = |along: f32, across: f32| {
            if horizontal {
                egui::pos2(
                    rect.left() + (1.0 - across) * rect.width(),
                    rect.top() + along * rect.height(),
                )
            } else {
                egui::pos2(
                    rect.left() + along * rect.width(),
                    rect.top() + across * rect.height(),
                )
            }
        };
        let ground = egui::Color32::from_rgb(style.bg[0], style.bg[1], style.bg[2]);
        let line = self
            .theme
            .wf_amber
            .unwrap_or(egui::Color32::from_rgb(95, 170, 205));
        for a in 0..RIDGE_ROWS {
            let base = (a as f32 + frac) * step;
            let units = self
                .state
                .waterfall
                .units_row(a, range, auto, POINTS, from, to);
            let mut top = Vec::with_capacity(POINTS);
            for (i, &v) in units.iter().enumerate() {
                let along = i as f32 / (POINTS - 1) as f32;
                top.push((along, base - v.powf(1.1) * amp, v));
            }
            let fd = 1.0 - style.fade * (a as f32 / RIDGE_ROWS as f32).min(1.0);
            // the ground under the profile: a strip of triangles from the line down to the row's base
            let mut mesh = egui::Mesh::default();
            for &(along, y, _) in &top {
                mesh.colored_vertex(at(along, y), ground);
                mesh.colored_vertex(at(along, base + pad), ground);
            }
            for i in 0..(POINTS as u32 - 1) {
                let (a0, b0) = (2 * i, 2 * i + 1);
                let (a1, b1) = (2 * i + 2, 2 * i + 3);
                mesh.add_triangle(a0, b0, a1);
                mesh.add_triangle(b0, b1, a1);
            }
            painter.add(egui::Shape::mesh(mesh));
            let alpha = |k: f32| (255.0 * k).round().clamp(0.0, 255.0) as u8;
            let points: Vec<egui::Pos2> = top.iter().map(|&(x, y, _)| at(x, y)).collect();
            painter.add(egui::Shape::line(
                points.clone(),
                egui::Stroke::new(
                    1.2,
                    egui::Color32::from_rgba_unmultiplied(
                        line.r(),
                        line.g(),
                        line.b(),
                        alpha(0.55 * fd),
                    ),
                ),
            ));
            // the loud parts are drawn in the colour of their level, as the mockup
            for i in 1..POINTS {
                let vv = top[i].2.max(top[i - 1].2);
                if vv <= 0.4 {
                    continue;
                }
                let c = style.lut[crate::waterfall::level_index(vv)];
                painter.line_segment(
                    [points[i - 1], points[i]],
                    egui::Stroke::new(
                        1.8,
                        egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], alpha(fd)),
                    ),
                );
            }
        }
    }

    /// The scanlines and the vignette of the two CRT looks, over the picture (T39.22; the mockup's `overlay`).
    pub(crate) fn paint_crt(&self, painter: &egui::Painter, rect: egui::Rect) {
        let clipped = painter.with_clip_rect(rect);
        let mut y = rect.top();
        while y < rect.bottom() {
            clipped.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(rect.left(), y),
                    egui::vec2(rect.width(), 1.0),
                ),
                0.0,
                egui::Color32::from_black_alpha(51),
            );
            y += 3.0;
        }
        // the vignette: the edges darken towards the picture's middle (a frame of a gradient, not a radial one)
        let inner = rect.shrink2(egui::vec2(rect.width() * 0.18, rect.height() * 0.18));
        let outer = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        let inside = [
            inner.left_top(),
            inner.right_top(),
            inner.right_bottom(),
            inner.left_bottom(),
        ];
        let dark = egui::Color32::from_black_alpha(140);
        let clear = egui::Color32::TRANSPARENT;
        let mut mesh = egui::Mesh::default();
        for k in 0..4 {
            mesh.colored_vertex(outer[k], dark);
            mesh.colored_vertex(inside[k], clear);
        }
        for k in 0..4u32 {
            let (o0, i0) = (2 * k, 2 * k + 1);
            let (o1, i1) = (2 * ((k + 1) % 4), 2 * ((k + 1) % 4) + 1);
            mesh.add_triangle(o0, i0, o1);
            mesh.add_triangle(i0, i1, o1);
        }
        clipped.add(egui::Shape::mesh(mesh));
    }

    /// The flash at the edge of the picture where a station keys (T39.22, UX38-2, D-1): the tone's level in the newest decoder
    /// row (`level_now`) is read, so the flash blinks with the keying at any speed of the picture. A station that is loud
    /// (`FLASH_LEVEL` and more) flashes as a block of `FLASH_V` / `FLASH_H` points in the waterfall label colour (white, amber
    /// at night), outlined in the ground colour of the look so that it stands off the signal. It is drawn after the markers
    /// and their labels, so nothing covers it.
    fn paint_edge_flashes(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        horizontal: bool,
        span: &str,
    ) {
        let style = self.wf_style();
        let (range, auto) = (self.extra.wf_range_db, self.extra.wf_auto);
        let mut tones: Vec<f64> = if self.extra.rtty_enabled {
            vec![self.extra.rtty.mark_hz()]
        } else {
            self.state
                .channels
                .iter()
                .filter(|c| !c.closed)
                .map(|c| c.freq_hz)
                .collect()
        };
        // T38.18: the tuned station of the single mode flashes too, also before the decoder has opened a channel for it
        if !self.extra.rtty_enabled && self.mode == ModeChoice::Single {
            let target = if self.worker.is_some() {
                self.sent_freq_hz
            } else {
                self.freq_hz
            };
            if !tones.iter().any(|t| (t - target).abs() < 5.0) {
                tones.push(target);
            }
        }
        let clipped = painter.with_clip_rect(rect);
        let bg = egui::Color32::from_rgb(style.bg[0], style.bg[1], style.bg[2]);
        let (ink, outline) =
            flash_colours(look_of(&self.extra.wf_look).light, self.theme.wf_label, bg);
        for hz in tones {
            let view = hz_to_span_frac(span, hz).clamp(0.0, 1.0);
            let full = span_to_image_frac(span, view).clamp(0.0, 1.0);
            let col =
                ((full * crate::waterfall::COLS as f32) as usize).min(crate::waterfall::COLS - 1);
            if self.state.waterfall.level_now(col, range, auto) < FLASH_LEVEL {
                continue;
            }
            let (size, centre) = if horizontal {
                let y = rect.top() + view * rect.height();
                (FLASH_H, egui::pos2(rect.right() - 2.0 - FLASH_H.x / 2.0, y))
            } else {
                let x = rect.left() + view * rect.width();
                (
                    FLASH_V,
                    egui::pos2(x, rect.top() + FLASH_V_TOP + FLASH_V.y / 2.0),
                )
            };
            let block = egui::Rect::from_center_size(centre, size);
            clipped.rect(
                block,
                1.0,
                ink,
                egui::Stroke::new(1.0, outline),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// Dims the part of the picture outside the tuning range of the CW tone field (above 3500 Hz, below 200 Hz): a click
    /// there tunes nothing (T39.61). Not in RTTY, whose tones have their own range.
    fn paint_range_dim(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        horizontal: bool,
        span: &str,
    ) {
        if self.extra.rtty_enabled {
            return;
        }
        let dim = egui::Color32::from_black_alpha(110);
        let at = |hz: f64| hz_to_span_frac(span, hz).clamp(0.0, 1.0);
        let (lo, hi) = (
            at(cw_engine::waterfall::TUNE_MIN_HZ),
            at(cw_engine::waterfall::TUNE_MAX_HZ),
        );
        let part = |from: f32, to: f32| {
            if horizontal {
                egui::Rect::from_min_max(
                    egui::pos2(rect.left(), rect.top() + from * rect.height()),
                    egui::pos2(rect.right(), rect.top() + to * rect.height()),
                )
            } else {
                egui::Rect::from_min_max(
                    egui::pos2(rect.left() + from * rect.width(), rect.top()),
                    egui::pos2(rect.left() + to * rect.width(), rect.bottom()),
                )
            }
        };
        if lo > 0.0 {
            painter.rect_filled(part(0.0, lo), 0.0, dim);
        }
        if hi < 1.0 {
            painter.rect_filled(part(hi, 1.0), 0.0, dim);
        }
    }

    /// In the one-signal view, when the tuning lies outside the picture (the narrow views), a note at the edge it is beyond:
    /// an arrow and the frequency, `-> 2500 Hz` (the picture is not switched; T39.61).
    fn paint_off_view_tuning(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        horizontal: bool,
        span: &str,
    ) {
        if self.extra.rtty_enabled || self.mode != ModeChoice::Single {
            return;
        }
        let target = if self.worker.is_some() {
            self.sent_freq_hz
        } else {
            self.freq_hz
        };
        let Some(text) = off_view_text(span, target, horizontal) else {
            return;
        };
        let beyond_end = hz_to_span_frac(span, target) > 1.0;
        let (pos, align) = match (horizontal, beyond_end) {
            (false, true) => (
                egui::pos2(rect.right() - 3.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
            ),
            (false, false) => (
                egui::pos2(rect.left() + 3.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
            ),
            (true, true) => (
                // away from the axis labels (not "1000 -> 2500") and above the time scale at the bottom edge
                egui::pos2(rect.left() + 30.0, rect.bottom() - 28.0),
                egui::Align2::LEFT_BOTTOM,
            ),
            (true, false) => (
                egui::pos2(rect.left() + 30.0, rect.top() + 3.0),
                egui::Align2::LEFT_TOP,
            ),
        };
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), ink);
        let at = align.anchor_size(pos, galley.size());
        painter.rect_filled(at.expand(2.0), 2.0, backing);
        painter.galley(at.min, galley, ink);
    }

    /// A label of a line at `x` on a dark backing, `LABEL_GAP` from the line, at the top of the picture: to the left of
    /// the line when `left` (or when it would run out of the picture on the right), else to the right. The text colour
    /// is the waterfall label colour of the palette (white, amber at night), never the text colour of the window.
    fn wf_label(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        x: f32,
        left: bool,
        label: &str,
        colour: egui::Color32,
    ) {
        let (ink, backing) = self.label_colours(colour);
        let galley = painter.layout_no_wrap(label.to_string(), egui::FontId::monospace(12.0), ink);
        let w = galley.size().x;
        let left = left && x - LABEL_GAP - w >= rect.left() || x + LABEL_GAP + w > rect.right();
        let at = if left {
            egui::pos2(x - LABEL_GAP - w, rect.top() + 2.0)
        } else {
            egui::pos2(x + LABEL_GAP, rect.top() + 2.0)
        };
        painter.rect_filled(
            egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(2.0, 0.0)),
            2.0,
            backing,
        );
        painter.galley(at, galley, ink);
    }

    /// The speed by `d` steps, from the keys + and - (T38.16): the setting changes at once, and the picture shows the new
    /// speed for a moment.
    /// Whether the + and - keys change the speed now (T38.16): the waterfall is on the screen, which is the full layout only (the
    /// compact bar draws no picture), and no settings window is open. The page asks the same (`wf.offsetParent`).
    pub(crate) fn wf_speed_key_applies(&self) -> bool {
        !self.settings_open && self.window_mode == crate::compact::WindowMode::Full
    }

    pub(crate) fn step_wf_speed(&mut self, d: i32, now: f64) {
        let v = (self.extra.wf_speed_now() as i32 + d).clamp(
            crate::waterfall::SPEED_MIN as i32,
            crate::waterfall::SPEED_MAX as i32,
        ) as u32;
        self.change(crate::settings_ui::Setting::WfSpeed(v));
        self.wf_note = Some((format!("{v} {}", txt().wf_speed_unit), now + 1.5));
    }

    /// The speed as a short note at the top left of the picture, while it is shown after a key (T38.16).
    fn paint_wf_note(&self, painter: &egui::Painter, rect: egui::Rect, ctx: &egui::Context) {
        let Some((text, until)) = &self.wf_note else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if now >= *until {
            return;
        }
        ctx.request_repaint();
        let fg = self.theme.wf_label;
        let galley = painter.layout_no_wrap(text.clone(), egui::FontId::proportional(13.0), fg);
        let at = rect.left_top() + egui::vec2(6.0, 6.0);
        let r = egui::Rect::from_min_size(at, galley.size() + egui::vec2(10.0, 4.0));
        painter.rect_filled(r, 3.0, egui::Color32::from_black_alpha(140));
        painter.galley(r.min + egui::vec2(5.0, 2.0), galley, fg);
    }

    /// Draws the waterfall and handles the mouse on it.
    pub(crate) fn waterfall_panel(&mut self, ui: &mut egui::Ui) {
        // an open IQ recording has no audio to show: its wide-band view stands here (T43.3c); the panel of its data is a window
        // over it (and fills the place when the view cannot be made, T43.2)
        self.wide_sync();
        if self.wide_view_shown() {
            self.wide_panel(ui);
            return;
        }
        if self.iq_panel_shown() {
            self.iq_panel(ui);
            return;
        }
        self.refresh_waterfall_texture(ui);
        if self.extra.wf_smooth_scroll && self.worker.is_some() {
            // the rows slide between the engine's steps: a frame each time (only with the smooth scrolling)
            ui.ctx().request_repaint();
        }
        let avail = ui.available_size();
        // one allocation for the whole panel: the picture, the axis strip and the bar are its parts, so the panel never has to
        // hold more than it was given (the cause of the flicker of a short window, T39.1)
        let (all, resp) = ui.allocate_exact_size(
            egui::vec2(avail.x.max(50.0), avail.y.max(0.0)),
            egui::Sense::click_and_drag(),
        );
        let (pic_h, bar_h) = picture_and_bar(all.height());
        let whole = egui::Rect::from_min_size(all.min, egui::vec2(all.width(), pic_h));
        let bar = egui::Rect::from_min_size(
            egui::pos2(all.left(), all.top() + pic_h),
            egui::vec2(all.width(), bar_h),
        );
        if self.wf_horizontal() {
            self.draw_horizontal(ui, whole, &resp);
        } else {
            self.draw_vertical(ui, whole, &resp);
        }
        self.span_quick(ui, bar);
        self.wf_panel_button(ui, bar);
        // the settings panel opens under the bottom left corner of the waterfall (T39.26)
        self.wf_anchor = all.left_bottom();
    }

    /// The button that opens and closes the settings panel of the waterfall (T39.23), at the right end of the bar under the
    /// picture (T39.25). Its text is its name for the screen reader, its tooltip says what the panel holds; the panel's state
    /// is the setting `wf_panel_open`.
    pub(crate) fn wf_panel_button(&mut self, ui: &mut egui::Ui, bar: egui::Rect) {
        if bar.width() < 200.0 || bar.height() < BAR_MIN_H {
            return;
        }
        // the width follows the name: a wide name ("ウォーターフォール") that wrapped made the button two lines high, and the overflow grew the
        // whole panel of the waterfall to about 350 points (T56.8); the name is never wrapped either
        let font = egui::TextStyle::Button.resolve(ui.style());
        let text_w = ui
            .painter()
            .layout_no_wrap(
                txt().wf_panel_button.to_string(),
                font,
                egui::Color32::WHITE,
            )
            .size()
            .x
            + 2.0 * ui.spacing().button_padding.x
            + 2.0;
        let width = text_w.max(92.0).min(bar.width() * 0.4);
        let rect = egui::Rect::from_min_size(
            egui::pos2(bar.right() - width - 4.0, bar.top() + 2.0),
            egui::vec2(width, 22.0),
        );
        self.wf_panel_button_rect = rect;
        let open = self.extra.wf_panel_open;
        let resp = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                // the bar is 26 points: a button of the 28 points of the calm look would stand out of it and the panel would grow
                // by the difference on every frame (T51.8)
                ui.spacing_mut().interact_size.y = 22.0;
                // a framed button (also when it is shut: a frameless text would read as a label on the bar)
                ui.add(
                    egui::Button::new(txt().wf_panel_button)
                        .truncate()
                        .selected(open),
                )
                .on_hover_text(txt().wf_panel_tip)
            })
            .inner;
        if resp.clicked() {
            self.change(crate::settings_ui::Setting::WfPanelOpen(!open));
        }
    }

    /// The settings panel of the waterfall (T39.23): every setting of the waterfall, bound to the same settings as the
    /// Appearance tab, in a window beside the picture. The window does not block the rest of the program (it has no backdrop).
    /// T39.28: it opens at the right edge of the window, under the button of the picture, and is dragged by its title bar; it
    /// may cover the waterfall and the button. The place is not remembered: each opening starts at the right edge again. It
    /// stays on the screen. Its cross closes it, Esc does too while the keyboard focus is inside it, and the button of the
    /// picture closes it while that is visible.
    pub(crate) fn wf_settings_window(&mut self, ctx: &egui::Context) {
        if !self.extra.wf_panel_open {
            self.wf_panel_forget();
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect();
        // Esc closes the panel when the focus was inside it on the frame before (T39.29): egui takes the focus away at the
        // start of the frame in which Esc is pressed, so the focus is read from the end of the last frame
        let had_focus = self.wf_panel_focus_in;
        let mut focus_in = false;
        // where the window is now (a drag moves it, the next frame keeps the place); the window is shown on the screen
        let at = self
            .wf_panel_pos
            .unwrap_or_else(|| self.wf_dock_pos(screen));
        // its height is what the window has below it, and the body scrolls inside
        let room = (screen.bottom() - at.y - WF_PANEL_EDGE).max(WF_PANEL_MIN_H);
        let win = egui::Window::new(txt().wf_panel_title)
            .id(wf_panel_id(self.wf_panel_epoch))
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            // the place is the top right corner, so the window keeps its right edge whatever width its content asks for;
            // the place it was dragged to; the cross of the title bar closes it (no button of its own: one close control)
            .pivot(egui::Align2::RIGHT_TOP)
            .current_pos(at)
            .default_size([WF_PANEL_W, 360.0_f32.min(room)])
            .max_height(room)
            .show(ctx, |ui| {
                // the bar is always drawn: the last row is cut when the window is short, and the bar says it scrolls (T39.34; the thin
                // style, because the default floating bar of egui is transparent at rest, U17)
                ui.spacing_mut().scroll = crate::theme::bar_at_rest_style();
                let scroll = egui::ScrollArea::vertical()
                    .id_salt("wf-settings-body")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.wf_settings(ui));
                // the last row fades while there is more below, so a half row reads as "continues" (U16)
                crate::theme::paint_scroll_fade(ui, &scroll, self.theme.bg_panel);
                // the focus is inside when the widget that has it is drawn in the window's own layer (a widget of the
                // waterfall under the window is not in it)
                focus_in = ctx
                    .memory(|m| m.focused())
                    .and_then(|id| ctx.read_response(id))
                    .is_some_and(|r| r.layer_id == ui.layer_id());
                had_focus && ui.input(|i| i.key_pressed(egui::Key::Escape))
            });
        let rect_corner = win.as_ref().map(|r| r.response.rect.right_top());
        self.wf_panel_layer = win.as_ref().map(|r| r.response.layer_id);
        let closed = win.and_then(|r| r.inner).unwrap_or(false);
        if !open || closed {
            self.wf_panel_forget();
            self.change(crate::settings_ui::Setting::WfPanelOpen(false));
        } else {
            self.wf_panel_focus_in = focus_in;
            self.wf_panel_pos = rect_corner.or(self.wf_panel_pos);
        }
    }

    /// Forgets the place of the settings panel when it shuts (T39.28). The next opening gets a new window id: egui keeps the
    /// place of the window in its memory and would put the old place back on top of the one given (the window restores it
    /// before the drag is read), so each opening starts from the right edge.
    fn wf_panel_forget(&mut self) {
        self.wf_panel_focus_in = false;
        self.wf_panel_layer = None;
        if self.wf_panel_pos.take().is_some() {
            self.wf_panel_epoch = self.wf_panel_epoch.wrapping_add(1);
        }
    }

    /// Where the settings panel opens (T39.28): its top right corner at the right edge of the window and its top under the
    /// button of the picture; under the waterfall's bottom when the button is not drawn (the bar is too narrow).
    fn wf_dock_pos(&self, screen: egui::Rect) -> egui::Pos2 {
        let top = if self.wf_panel_button_rect.is_positive() {
            self.wf_panel_button_rect.bottom()
        } else {
            self.wf_anchor.y
        };
        let left = (screen.right() - WF_PANEL_EDGE).max(screen.left() + WF_PANEL_EDGE);
        let top = (top + WF_PANEL_EDGE).clamp(
            screen.top() + WF_PANEL_EDGE,
            (screen.bottom() - WF_PANEL_MIN_H - WF_PANEL_EDGE).max(screen.top() + WF_PANEL_EDGE),
        );
        egui::pos2(left, top)
    }

    /// The quick choice of the span (T39.12): the three spans of the settings, at the left end of the bar under the picture
    /// (T39.25). The same setting as the Appearance tab (`wf_span`), so the two always agree.
    fn span_quick(&mut self, ui: &mut egui::Ui, bar: egui::Rect) {
        if bar.width() < 200.0 || bar.height() < BAR_MIN_H {
            return;
        }
        let rect = egui::Rect::from_min_size(
            egui::pos2(bar.left() + 4.0, bar.top() + 2.0),
            egui::vec2((bar.width() * 0.6).min(260.0), 22.0),
        );
        // RTTY has no CW in its span: the same settings, neutral names (T39.34)
        let (wide, narrow) = if self.extra.rtty_enabled {
            (txt().wf_span_wide_any, txt().wf_span_narrow_any)
        } else {
            (txt().wf_span_wide, txt().wf_span_cw)
        };
        let items = [
            ("full", txt().wf_span_full.into()),
            ("wide", wide.into()),
            ("cw", narrow.into()),
        ];
        let now = items
            .iter()
            .map(|(v, _)| *v)
            .find(|v| *v == self.extra.wf_span);
        let picked = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().interact_size.y = 22.0; // see `wf_panel_button` (T51.8)
                    crate::group::pick(ui, &items, now)
                },
            )
            .inner;
        if let Some(v) = picked {
            self.change(crate::settings_ui::Setting::WfSpan(v.into()));
        }
    }

    /// The vertical view: time runs down, frequency across, the frequency axis under the picture.
    fn draw_vertical(&mut self, ui: &mut egui::Ui, whole: egui::Rect, resp: &egui::Response) {
        let (pic_h, _) = picture_and_axis(whole.height());
        let rect = egui::Rect::from_min_size(whole.min, egui::vec2(whole.width(), pic_h));
        let painter = ui.painter_at(whole);
        // the span (setting): only the picture is cropped; the rows are the same
        let span = self.shown_span();
        let style = self.wf_style();
        let (a, b) = span_fracs(span);
        let uv = egui::Rect::from_min_max(egui::pos2(a, 0.0), egui::pos2(b, 1.0));
        // the brightness of the setting dims the picture only (the night)
        let frac = self.scroll_frac(ui);
        self.paint_picture(&painter, rect, uv, false, frac, &style);
        if style.crt {
            self.paint_crt(&painter, rect);
        }
        self.paint_wf_note(&painter, rect, ui.ctx());
        self.paint_range_dim(&painter, rect, false, span);
        let x_of = |hz: f64| rect.left() + hz_to_span_frac(span, hz) * rect.width();
        let single = self.mode == ModeChoice::Single;
        let reverse = self.extra.rtty.reverse;
        // the label of a tone stands on the outer side of the pair, so that the other tone's line does not cross it
        // (NOR: the mark is the lower tone and its label goes left; REV: right)
        let mark_left = !reverse;
        if self.extra.rtty_enabled {
            // the thin line at the space tone, with a short label on its outer side; the mark tone is drawn below
            let x = x_of(self.extra.rtty.space_hz());
            painter.vline(
                x,
                rect.y_range(),
                egui::Stroke::new(1.0, self.theme.wf_label),
            );
            self.wf_label(&painter, rect, x, !mark_left, "S", self.theme.wf_label);
        } else if single {
            // the target the engine really uses while it runs, the field value otherwise
            let target = if self.worker.is_some() {
                self.sent_freq_hz
            } else {
                self.freq_hz
            };
            let band = egui::Rect::from_min_max(
                egui::pos2(x_of(target - self.extra.capture_hz), rect.top()),
                egui::pos2(x_of(target + self.extra.capture_hz), rect.bottom()),
            );
            painter.rect_filled(band, 0.0, egui::Color32::from_white_alpha(30));
        }
        // the markers with a label: the channels (CW), the mark tone (RTTY: it is the one tuned, the centre is internal)
        // the markers with a label: the channels (CW), the mark tone (RTTY: it is the one tuned, the centre is internal);
        // a label has its full text and, for a channel, its short form: the frequency alone (S-1)
        let mut markers: Vec<(f64, egui::Color32, Option<String>, Option<String>)> = Vec::new();
        if self.extra.rtty_enabled {
            let mark = self.extra.rtty.mark_hz();
            markers.push((
                mark,
                self.theme.error,
                Some(format!("M {mark:.0} Hz")),
                None,
            ));
        } else {
            for c in self.state.channels.iter().filter(|c| !c.closed) {
                // the channel that sent the alarm is drawn in the alarm colour for a while (T15.9)
                let colour = if self.state.alert.channel_marked(c.id, self.ui_time_s) {
                    self.theme.mycall_fg
                } else {
                    self.theme.error
                };
                let queue = self.state.sap.queue().view().tag(c.id);
                let colour = if queue.is_some() {
                    self.theme.ok
                } else {
                    colour
                };
                let mark = queue
                    .map(|t| format!("{} ", crate::radar_ui::queue_mark(&t)))
                    .unwrap_or_default();
                let freq = format!("{mark}{:.0} Hz", c.freq_hz);
                let label = match c.wpm.map(|w| format!("{w:.0}")) {
                    Some(w) => format!(
                        "{mark}{}",
                        fill(txt().channel_label, &[&format!("{:.0}", c.freq_hz), &w])
                    ),
                    None => freq.clone(),
                };
                // the labels of the channels are a setting (T39.22); the RTTY mark is always labelled
                let (full, short) = if self.extra.wf_labels {
                    (Some(label), Some(freq))
                } else {
                    (None, None)
                };
                markers.push((c.freq_hz, colour, full, short));
            }
        }
        // the lines first, then the labels that fit along the top edge (S-1): a label that touches one placed before it takes
        // its short form, else it is left out and counted in "+N" at the right end
        let font = egui::FontId::monospace(12.0);
        let mut items: Vec<(f32, bool, String, Option<String>)> = Vec::new();
        for (hz, colour, label, short) in markers {
            let x = x_of(hz);
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.5, colour),
            );
            if let Some(label) = label {
                let left = self.extra.rtty_enabled && mark_left;
                items.push((x, left, label, short));
            }
        }
        let width = |text: &str| {
            painter
                .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        };
        let spans: Vec<TopLabelSpans> = items
            .iter()
            .map(|(x, left, full, short)| {
                (
                    top_label_span(*x, *left, width(full), rect),
                    short
                        .as_ref()
                        .map(|s| top_label_span(*x, *left, width(s), rect)),
                )
            })
            .collect();
        let mut hidden = 0;
        for ((x, left, full, short), placed) in items.iter().zip(place_top_labels(&spans, 4.0)) {
            match (placed, short) {
                (TopLabel::Full, _) => {
                    self.wf_label(&painter, rect, *x, *left, full, self.theme.wf_label)
                }
                (TopLabel::Short, Some(s)) => {
                    self.wf_label(&painter, rect, *x, *left, s, self.theme.wf_label)
                }
                _ => hidden += 1,
            }
        }
        if hidden > 0 {
            self.wf_label(
                &painter,
                rect,
                rect.right() - LABEL_GAP,
                true,
                &format!("+{hidden}"),
                self.theme.wf_label,
            );
        }

        if self.extra.wf_edge_flash {
            self.paint_edge_flashes(&painter, rect, false, span);
        }
        self.paint_off_view_tuning(&painter, rect, false, span);
        // the position as a fraction of the whole picture (the arithmetic of the tuning)
        let frac_at =
            |x: f32| span_to_image_frac(span, ((x - rect.left()) / rect.width()).clamp(0.0, 1.0));
        // the cursor: a thin line and its frequency
        if let Some(pos) = resp.hover_pos().filter(|p| rect.contains(*p)) {
            let hz = hover_freq(frac_at(pos.x));
            let right_half = pos.x > rect.center().x;
            let (anchor, align) = if right_half {
                (pos.x - 5.0, egui::Align2::RIGHT_BOTTOM)
            } else {
                (pos.x + 5.0, egui::Align2::LEFT_BOTTOM)
            };
            let mut text = format!("{hz:.0} Hz");
            let mut colour = self.theme.wf_label;
            let cursor_stroke = egui::Stroke::new(1.0, self.theme.wf_label.gamma_multiply(0.5));
            if self.extra.rtty_enabled {
                // the pair as a click here would put it: thin lines at both tones, red when a tone would fall out of band
                let mark = hz.round();
                let shift = self.extra.rtty.shift_hz;
                let space = if reverse { mark - shift } else { mark + shift };
                let fits = self.extra.rtty.with_mark(mark).is_some();
                // two lines of 2 points (a thin one is lost on the noise), red when a tone would fall out of band;
                // a tone that lies outside the picture is shown by an arrow at the edge it is beyond (L5-U4)
                let stroke = if fits {
                    egui::Stroke::new(2.0, self.theme.wf_label.gamma_multiply(0.85))
                } else {
                    egui::Stroke::new(2.0, self.theme.error)
                };
                for tone in [mark, space] {
                    let x = x_of(tone);
                    if x >= rect.left() && x <= rect.right() {
                        painter.vline(x, rect.y_range(), stroke);
                    } else {
                        let (edge, align, arrow) = if x < rect.left() {
                            (rect.left() + 2.0, egui::Align2::LEFT_CENTER, "◀")
                        } else {
                            (rect.right() - 2.0, egui::Align2::RIGHT_CENTER, "▶")
                        };
                        painter.text(
                            egui::pos2(edge, rect.center().y),
                            align,
                            arrow,
                            egui::FontId::monospace(12.0),
                            stroke.color,
                        );
                    }
                }
                text = format!("M {mark:.0} Hz");
                if !fits {
                    text = format!("{text} - {}", txt().tone_out_of_band);
                    colour = self.theme.error;
                }
            } else {
                painter.line_segment(
                    [
                        egui::pos2(pos.x, rect.top()),
                        egui::pos2(pos.x, rect.bottom()),
                    ],
                    cursor_stroke,
                );
                // the dimmed part: a click there tunes nothing (T39.61)
                if outside_tune_range(((hz / 5.0).round() * 5.0).max(0.0)) {
                    text = format!("{text} - {}", txt().wf_out_of_range);
                } else if let Some(far) = self.far_station_note(hz) {
                    text = format!("{text} - {far}");
                }
            }
            painter.text(
                egui::pos2(anchor, rect.bottom() - 3.0),
                align,
                text,
                egui::FontId::monospace(12.0),
                colour,
            );
        }
        // the frequency axis
        let axis_top = rect.bottom();
        let ticks = axis_ticks_in(span);
        let n = ticks.len();
        for (i, (hz, label)) in ticks.into_iter().enumerate() {
            let label = self.rig_axis_label(hz, label);
            let x = x_of(hz);
            ui.painter().line_segment(
                [egui::pos2(x, axis_top), egui::pos2(x, axis_top + 4.0)],
                egui::Stroke::new(1.0, self.theme.text_dim),
            );
            // the first label starts at its tick, the last one ends at it
            let align = if i == 0 {
                egui::Align2::LEFT_TOP
            } else if i + 1 == n {
                egui::Align2::RIGHT_TOP
            } else {
                egui::Align2::CENTER_TOP
            };
            ui.painter().text(
                egui::pos2(x, axis_top + 5.0),
                align,
                label,
                egui::FontId::proportional(11.0),
                self.theme.text_dim,
            );
        }
        self.magnify_picture(&painter, resp, self.magnify_geo(rect, false, span));
        if single {
            self.wf_interact(ui, resp, true, rect, |p| frac_at(p.x));
        } else {
            resp.clone().on_hover_text(txt().click_listen_tip);
            self.wf_interact(ui, resp, false, rect, |p| frac_at(p.x));
        }
    }

    /// The meaning of the picture for "Magic selection" (T50.7): where it is, which way it runs and the time it holds.
    fn magnify_geo(
        &self,
        pic: egui::Rect,
        horizontal: bool,
        span: &'static str,
    ) -> crate::magnify::Geo {
        crate::magnify::Geo {
            pic,
            horizontal,
            span,
            head_s: self
                .monitor
                .as_ref()
                .map_or(self.state.stream_time_s, |m| m.view().head_s),
            span_s: ROWS as f64 * self.state.waterfall.column_s(),
        }
    }

    /// The horizontal view (T39.2): time runs to the right (the newest at the right edge of the picture), frequency runs
    /// down. The frequency axis is at the left; each open channel has its line at its tone and, at the right edge, its
    /// callsign (`CQ <call>` when it runs, else the caller's) when that is known.
    fn draw_horizontal(&mut self, ui: &mut egui::Ui, whole: egui::Rect, resp: &egui::Response) {
        let span = self.shown_span();
        let single = self.mode == ModeChoice::Single;
        let rtty = self.extra.rtty_enabled;
        let painter = ui.painter_at(whole);
        let markers = self.horizontal_markers();
        // the strip of the labels at the right edge has a fixed width while the labels are on (T39.39): the picture keeps its
        // width when a label appears or goes; the width is that of `LABEL_CHARS` characters of the label font
        let font = egui::FontId::monospace(12.0);
        let labels_on = self.extra.wf_labels || self.extra.rtty_enabled;
        let char_w = ui
            .painter()
            .layout_no_wrap("0".repeat(LABEL_CHARS), font.clone(), egui::Color32::WHITE)
            .size()
            .x;
        let label_w = label_strip_width(labels_on, char_w, whole.width());
        let pic = egui::Rect::from_min_max(
            egui::pos2(whole.left() + AXIS_W, whole.top()),
            egui::pos2(whole.right() - label_w, whole.bottom()),
        );
        // the height of a frequency in the picture: the same linear map as the vertical view, along the height
        let y_of = |hz: f64| pic.top() + hz_to_span_frac(span, hz) * pic.height();
        // the texture is the picture turned: its rows are the frequencies (lowest at the top), so the same crop applies
        let style = self.wf_style();
        let (a, b) = span_fracs(span);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, a), egui::pos2(1.0, b));
        let frac = self.scroll_frac(ui);
        self.paint_picture(&painter, pic, uv, true, frac, &style);
        if style.crt {
            self.paint_crt(&painter, pic);
        }
        self.paint_wf_note(&painter, pic, ui.ctx());
        self.paint_range_dim(&painter, pic, true, span);
        if single && !rtty && pic.height() > 0.0 {
            // the target the engine uses while it runs, as in the vertical view
            let target = if self.worker.is_some() {
                self.sent_freq_hz
            } else {
                self.freq_hz
            };
            let band = egui::Rect::from_min_max(
                egui::pos2(pic.left(), y_of(target - self.extra.capture_hz)),
                egui::pos2(pic.right(), y_of(target + self.extra.capture_hz)),
            );
            painter.rect_filled(band, 0.0, egui::Color32::from_white_alpha(30));
        }
        // the tones: a short mark at each edge of the picture (T39.12), so that the keying across the middle stays
        // visible; the RTTY space tone is a thin dashed line across (it is not a signal of its own)
        for m in &markers {
            let y = y_of(m.hz);
            if m.plain {
                let path = [egui::pos2(pic.left(), y), egui::pos2(pic.right(), y)];
                let stroke = egui::Stroke::new(1.0, self.theme.wf_label);
                painter.extend(egui::Shape::dashed_line(&path, stroke, DASH_LEN, DASH_LEN));
                continue;
            }
            let stroke = egui::Stroke::new(2.0, m.colour);
            painter.line_segment(
                [
                    egui::pos2(pic.left(), y),
                    egui::pos2(pic.left() + TONE_MARK_LEN, y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(pic.right() - TONE_MARK_LEN, y),
                    egui::pos2(pic.right(), y),
                ],
                stroke,
            );
        }
        // the labels at the right edge, on a dark backing, each beside its own tone (T39.32). The callsigns are placed
        // first, each within half a label's height of its tone; a frequency label is shown only where it fits at its own
        // tone. The labels that do not fit are left out and counted in "+N" in a free place of the strip.
        let labelled: Vec<usize> = (0..markers.len())
            .filter(|&i| markers[i].label.is_some())
            .collect();
        let calls: Vec<usize> = labelled
            .iter()
            .copied()
            .filter(|&i| markers[i].call)
            .collect();
        let call_y = place_labels(
            &calls
                .iter()
                .map(|&i| y_of(markers[i].hz))
                .collect::<Vec<f32>>(),
            LABEL_ROW_H,
        );
        let mut shown: Vec<(usize, f32)> = Vec::new();
        for (&i, y) in calls.iter().zip(call_y) {
            if let Some(y) = y {
                shown.push((i, y));
            }
        }
        for &i in labelled.iter().filter(|&&i| !markers[i].call) {
            let y = y_of(markers[i].hz);
            if shown
                .iter()
                .all(|(_, s)| (s - y).abs() >= LABEL_ROW_H - 1e-3)
            {
                shown.push((i, y));
            }
        }
        let left_out = labelled.len() - shown.len();
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        for &(i, y) in &shown {
            let Some(text) = &markers[i].label else {
                continue;
            };
            let galley = painter.layout_no_wrap(text.clone(), font.clone(), ink);
            let at = egui::pos2(pic.right() + LABEL_GAP, y - galley.size().y / 2.0);
            painter.rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(2.0, 0.0)),
                2.0,
                backing,
            );
            painter.galley(at, galley, ink);
        }
        if left_out > 0 {
            // the counter goes to the lowest row of the strip that no label takes
            let text = format!("+{left_out}");
            let galley = painter.layout_no_wrap(text, font.clone(), ink);
            let free = (0..)
                .map(|k| pic.bottom() - LABEL_ROW_H / 2.0 - k as f32 * LABEL_ROW_H)
                .take_while(|&y| y >= pic.top())
                .find(|&y| {
                    shown
                        .iter()
                        .all(|(_, s)| (s - y).abs() >= LABEL_ROW_H - 1e-3)
                });
            if let Some(y) = free {
                let at = egui::pos2(pic.right() + LABEL_GAP, y - galley.size().y / 2.0);
                painter.rect_filled(
                    egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(2.0, 0.0)),
                    2.0,
                    backing,
                );
                painter.galley(at, galley, ink);
            }
        }
        self.paint_time_scale(&painter, pic);
        if self.extra.wf_edge_flash {
            self.paint_edge_flashes(&painter, pic, true, span);
        }
        self.paint_off_view_tuning(&painter, pic, true, span);
        // the position as a fraction of the whole picture (the arithmetic of the tuning)
        let frac_of = |p: egui::Pos2| {
            let view = if pic.height() > 0.0 {
                ((p.y - pic.top()) / pic.height()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            span_to_image_frac(span, view)
        };
        // the cursor: a thin line across the picture and its frequency at the left inside it
        if let Some(pos) = resp.hover_pos().filter(|p| pic.contains(*p)) {
            let hz = hover_freq(frac_of(pos));
            painter.line_segment(
                [
                    egui::pos2(pic.left(), pos.y),
                    egui::pos2(pic.right(), pos.y),
                ],
                egui::Stroke::new(1.0, self.theme.wf_label.gamma_multiply(0.5)),
            );
            let text = if rtty {
                format!("M {:.0} Hz", hz.round())
            } else if outside_tune_range((hz / 5.0).round() * 5.0) {
                // the dimmed part: a click there tunes nothing (T39.61)
                format!("{hz:.0} Hz - {}", txt().wf_out_of_range)
            } else if let Some(far) = self.far_station_note(hz) {
                format!("{hz:.0} Hz - {far}")
            } else {
                format!("{hz:.0} Hz")
            };
            // above the time scale at the bottom edge, not on its labels
            painter.text(
                egui::pos2(pic.left() + 4.0, (pos.y - 3.0).min(pic.bottom() - 24.0)),
                egui::Align2::LEFT_BOTTOM,
                text,
                font,
                self.theme.wf_label,
            );
        }
        // the frequency axis at the left: a tick, and a label where there is room for it
        let mut last_y = f32::NEG_INFINITY;
        for (hz, label) in axis_ticks_in(span) {
            let label = self.rig_axis_label(hz, label);
            let y = y_of(hz);
            ui.painter().line_segment(
                [egui::pos2(pic.left() - 4.0, y), egui::pos2(pic.left(), y)],
                egui::Stroke::new(1.0, self.theme.text_dim),
            );
            if y - last_y < 11.0 {
                continue;
            }
            last_y = y;
            ui.painter().text(
                egui::pos2(pic.left() - 6.0, y),
                egui::Align2::RIGHT_CENTER,
                label,
                egui::FontId::proportional(11.0),
                self.theme.text_dim,
            );
        }
        self.magnify_picture(&painter, resp, self.magnify_geo(pic, true, span));
        if single {
            self.wf_interact(ui, resp, true, pic, frac_of);
        } else {
            resp.clone().on_hover_text(txt().click_listen_tip);
            self.wf_interact(ui, resp, false, pic, frac_of);
        }
    }

    /// The time scale of the horizontal view (T39.16): a tick at the bottom edge every step seconds back from the newest
    /// column, with its number of seconds. The step is the finest that keeps the labels apart (UX38-3, `time_step_s`).
    /// A tick whose text would run past the left edge of the picture is left out.
    fn paint_time_scale(&self, painter: &egui::Painter, pic: egui::Rect) {
        let font = egui::FontId::monospace(11.0);
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        let column_s = self.state.waterfall.column_s();
        let step = crate::waterfall::time_step_s(ROWS, column_s, pic.width(), |secs| {
            painter
                .layout_no_wrap(format!("-{secs} s"), font.clone(), ink)
                .size()
                .x
        });
        for (secs, frac) in time_ticks(ROWS, column_s, step) {
            let x = pic.right() - frac * pic.width();
            let galley = painter.layout_no_wrap(format!("-{secs} s"), font.clone(), ink);
            let at = egui::pos2(
                x - 4.0 - galley.size().x,
                pic.bottom() - 6.0 - galley.size().y,
            );
            if at.x < pic.left() {
                continue;
            }
            painter.line_segment(
                [
                    egui::pos2(x, pic.bottom() - 6.0),
                    egui::pos2(x, pic.bottom()),
                ],
                egui::Stroke::new(1.0, ink),
            );
            painter.rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(2.0, 0.0)),
                2.0,
                backing,
            );
            painter.galley(at, galley, ink);
        }
    }

    /// The tones of the horizontal view: the RTTY pair (mark with its text, space as a thin line) or every open channel,
    /// with its callsign when it is known.
    fn horizontal_markers(&self) -> Vec<Marker> {
        if self.extra.rtty_enabled {
            let mark = self.extra.rtty.mark_hz();
            return vec![
                Marker {
                    hz: mark,
                    colour: self.theme.error,
                    label: Some(format!("M {mark:.0} Hz")),
                    plain: false,
                    call: true,
                },
                Marker {
                    hz: self.extra.rtty.space_hz(),
                    colour: self.theme.wf_label,
                    label: Some("S".to_string()),
                    plain: true,
                    call: true,
                },
            ];
        }
        // the callsigns at the right edge are a setting (T39.22)
        let calls = if self.extra.wf_labels {
            self.channel_call_labels()
        } else {
            Vec::new()
        };
        self.state
            .channels
            .iter()
            .filter(|c| !c.closed)
            .map(|c| {
                // the channel that sent the alarm is drawn in the alarm colour for a while (T15.9)
                let colour = if self.state.alert.channel_marked(c.id, self.ui_time_s) {
                    self.theme.mycall_fg
                } else {
                    self.theme.error
                };
                // a channel without a known callsign is labelled with its frequency, so that every track has a label (T39.32)
                let call = calls
                    .iter()
                    .find(|(ch, _)| *ch == c.id)
                    .map(|(_, l)| l.clone());
                let is_call = call.is_some();
                let queue = self.state.sap.queue().view().tag(c.id);
                let colour = if queue.is_some() {
                    self.theme.ok
                } else {
                    colour
                };
                let mark = queue
                    .map(|t| format!("{} ", crate::radar_ui::queue_mark(&t)))
                    .unwrap_or_default();
                let label = self.extra.wf_labels.then(|| {
                    format!(
                        "{mark}{}",
                        call.unwrap_or_else(|| format!("{:.0} Hz", c.freq_hz))
                    )
                });
                Marker {
                    hz: c.freq_hz,
                    colour,
                    label,
                    plain: false,
                    call: is_call,
                }
            })
            .collect()
    }

    /// The mouse on the picture, whatever its direction: a click tunes (or puts the RTTY mark), the wheel moves the tuning
    /// one step, the right button opens the menu. `picture` is where a pointer counts; `frac_of` gives the position as a
    /// fraction of the whole picture.
    fn wf_interact(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        single: bool,
        picture: egui::Rect,
        frac_of: impl Fn(egui::Pos2) -> f32,
    ) {
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos().filter(|p| picture.contains(*p)) {
                let frac = frac_of(pos);
                if self.extra.rtty_enabled {
                    // the mark tone to 1 Hz, as on the page
                    self.listen_to(hover_freq(frac).round());
                } else if click_freq_in_range(frac).is_some() {
                    // a confirmed track near the click takes it (T39.67)
                    self.listen_to(self.click_target(hover_freq(frac)).tune_hz());
                } else {
                    // the dimmed part of the picture: the tuning stays and the status bar says so (T39.61)
                    self.note_cw_out_of_range();
                }
            }
        }
        if resp.hovered() && single {
            // one wheel event is one notch: one step, whatever its size
            let notches: Vec<(f32, bool)> = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel {
                            delta, modifiers, ..
                        } => {
                            let d = if delta.y != 0.0 { delta.y } else { delta.x };
                            (d != 0.0).then_some((d, modifiers.shift))
                        }
                        _ => None,
                    })
                    .collect()
            });
            for (d, shift) in notches {
                let step = self.extra.tune_step_hz * if shift { 5.0 } else { 1.0 };
                if self.extra.rtty_enabled {
                    self.set_rtty_center(self.extra.rtty.center_hz + f64::from(d.signum()) * step);
                    continue;
                }
                self.freq_hz = wheel_to_freq_by(self.freq_hz, d, step);
                self.clear_cw_note();
                self.pending_mode_send = true;
            }
        }
        if resp.secondary_clicked() {
            if let Some(pos) = resp.interact_pointer_pos().filter(|p| picture.contains(*p)) {
                self.menu_freq = Some(hover_freq(frac_of(pos)));
            }
        }
        let menu_hz = self.menu_freq.unwrap_or(self.freq_hz);
        let mut listen = false;
        let mut copy = false;
        let mut tune_radio = false;
        let mut tune_sdr = false;
        let mut magnify = false;
        let sdr_source = self.sdr.is_some() && self.extra.sdr.mode == crate::sdr::MODE_RECEIVER;
        let sdr_follows = self.sdr_follows();
        let radio_source = matches!(self.extra.rig_source.as_str(), "rigctld" | "flrig");
        resp.context_menu(|ui| {
            if ui.button(txt().menu_listen).clicked() {
                listen = true;
                ui.close();
            }
            if ui.button(txt().menu_copy_freq).clicked() {
                copy = true;
                ui.close();
            }
            // "Magic selection" (T50.7): the same as the Z key
            if ui.button(txt().mg_title).clicked() {
                magnify = true;
                ui.close();
            }
            // with an SDR receiving the click moves the dial of the receiver itself
            if sdr_source && sdr_follows && !self.extra.rtty_enabled {
                // the SDR is the panadapter of the radio: the click tunes the radio, the dial follows
                let r = ui.add_enabled(
                    self.extra.rig_tune,
                    egui::Button::new(txt().menu_tune_radio),
                );
                if r.on_disabled_hover_text(txt().rig_refuse_off).clicked() {
                    tune_radio = true;
                    ui.close();
                }
            } else if sdr_source && !self.extra.rtty_enabled {
                if ui.button(txt().menu_tune_sdr).clicked() {
                    tune_sdr = true;
                    ui.close();
                }
            } else if radio_source && !self.extra.rtty_enabled {
                let r = ui.add_enabled(
                    self.extra.rig_tune,
                    egui::Button::new(txt().menu_tune_radio),
                );
                if r.on_disabled_hover_text(txt().rig_refuse_off).clicked() {
                    tune_radio = true;
                    ui.close();
                }
            }
        });
        if magnify {
            self.magnify_toggle();
        }
        if tune_radio {
            self.rig_tune_here(menu_hz.round());
        }
        if tune_sdr {
            self.sdr_tune_here(menu_hz.round());
        }
        if listen {
            self.listen_to((menu_hz / 5.0).round() * 5.0);
        }
        if copy {
            ui.ctx().copy_text(format!("{menu_hz:.0}"));
        }
    }

    /// Whether the input is overloaded now (a signal is being read and the overload light is still on).
    pub(crate) fn overload_now(&self) -> bool {
        overload_active(
            self.worker.is_some(),
            self.state.stream_time_s,
            self.state.overload_until_s,
        ) || self.sdr.as_ref().is_some_and(|r| r.status.overload)
    }

    /// The level meter of the top bar: four segments, the value, and the overload warning.
    pub(crate) fn level_meter(&self, ui: &mut egui::Ui) {
        let running = self.worker.is_some() && self.state.stream_time_s > 0.0;
        let peak = if running {
            self.state.input_peak_dbfs
        } else {
            -120.0
        };
        self.draw_level_meter(ui, running, peak, self.overload_now());
    }

    /// The word of an overload hanging under the place the meter has (or had, when the bar dropped the meter to make room): in
    /// the colour of the error, on a backing, taking no room in the bar (RU-9).
    pub(crate) fn paint_overload_word(&self, ui: &egui::Ui, left_top: egui::Pos2) {
        let galley = ui.painter().layout_no_wrap(
            txt().overload.to_string(),
            egui::TextStyle::Small.resolve(ui.style()),
            self.theme.error,
        );
        let at = egui::pos2(left_top.x, left_top.y + 4.0);
        let boxed = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(6.0, 1.0));
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("level-overload-word"),
        ));
        painter.rect(
            boxed,
            3.0,
            self.theme.bg_panel,
            egui::Stroke::new(1.0, self.theme.error),
            egui::StrokeKind::Inside,
        );
        painter.galley(at, galley, self.theme.error);
    }

    /// The meter for a level: `running` (a signal is being read), the peak in dBFS and the overload state. Every state has the
    /// same width.
    pub(crate) fn draw_level_meter(&self, ui: &mut egui::Ui, running: bool, peak: f32, over: bool) {
        let lit = segments_for(peak);
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(crate::topbar::LEVEL_BAR_WIDTH, 14.0),
            egui::Sense::hover(),
        );
        let seg_w = 9.0;
        for i in 0..4usize {
            let r = egui::Rect::from_min_size(
                egui::pos2(rect.left() + i as f32 * (seg_w + 2.0), rect.top()),
                egui::vec2(seg_w, rect.height()),
            );
            let on = i < lit;
            let colour = if over {
                self.theme.error
            } else if !on {
                self.theme.bg_widget
            } else if i == 3 {
                self.theme.warn
            } else if self.theme.wf_amber.is_some() {
                // the night: no green light, the lit segments are amber like the rest (the page does the same)
                self.theme.text
            } else {
                self.theme.ok
            };
            ui.painter().rect_filled(r, 2.0, colour);
        }
        // the live value is in the tooltip: a window too narrow for the number beside the meter has no other place for it (RU-17)
        let live = if over {
            txt().overload.to_string()
        } else if running && peak > -100.0 {
            format!("{peak:.0} dBFS")
        } else {
            "-- dBFS".to_string()
        };
        resp.on_hover_text(format!("{} ({live})", txt().meter_tip));
        if !crate::topbar::level_text_shown(ui.ctx().content_rect().width()) {
            // narrower window: the meter only (as the page); the word of an overload hangs under it and takes no room in the bar
            if over {
                self.paint_overload_word(ui, rect.left_bottom());
            }
            return;
        }
        // the text has a box of the width of its widest form, so the bar does not change width with the level (L8-b4)
        let slot = self.level_text_slot(ui);
        ui.allocate_ui_with_layout(
            egui::vec2(slot, 14.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(slot);
                if over {
                    ui.label(
                        egui::RichText::new(txt().overload)
                            .small()
                            .strong()
                            .color(self.theme.error),
                    );
                } else {
                    let text = if running && peak > -100.0 {
                        format!("{peak:.0} dBFS")
                    } else {
                        "-- dBFS".to_string()
                    };
                    ui.label(
                        egui::RichText::new(text)
                            .small()
                            .monospace()
                            .color(self.theme.text_dim),
                    );
                }
            },
        );
    }
}

/// Whether the overload light is on: a signal is being read (`running`, the stream has begun) and the stream time `now_s` has not
/// reached the time `until_s` the light stays on until.
pub fn overload_active(running: bool, now_s: f64, until_s: f64) -> bool {
    running && now_s > 0.0 && now_s < until_s
}

/// The colours of an edge flash (CR38-1): the palette label colour with a backing-coloured outline; on a light look (`paper`) the
/// flash takes the dark ink of the labels there and a light outline, so it stays visible on the light ground.
pub(crate) fn flash_colours(
    light: bool,
    label: egui::Color32,
    bg: egui::Color32,
) -> (egui::Color32, egui::Color32) {
    if light {
        (
            egui::Color32::from_rgb(0x12, 0x23, 0x4a),
            egui::Color32::from_white_alpha(224),
        )
    } else {
        (label, bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    /// T39.67: the click snaps to a confirmed track within 30 Hz and a station beyond the capture range is named
    /// (the same rows and capture on the page give the same answers: `tools/web/test-snap.mjs`).
    #[test]
    fn a_click_snaps_to_a_confirmed_track_and_a_far_station_is_named() {
        use cw_engine::waterfall::ClickTarget;
        use cw_engine::EngineEvent;
        let dir = std::env::temp_dir().join(format!("cw-app-snap-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        assert_eq!(app.click_target(703.0), ClickTarget::Plain(705.0));
        let mut row = vec![1e-6f32; 513];
        row[90] = 1e-3; // 703 Hz
        for i in 0..140 {
            app.state.apply(EngineEvent::Spectrum {
                time_s: f64::from(i) * 0.032,
                power: row.clone(),
            });
        }
        app.mode = ModeChoice::Single;
        app.extra.capture_hz = 100.0;
        assert_eq!(app.click_target(725.0), ClickTarget::Snapped(705.0));
        assert_eq!(app.click_target(790.0), ClickTarget::Plain(790.0));
        assert_eq!(
            app.click_target(900.0),
            ClickTarget::Far {
                station_hz: 705.0,
                click_hz: 900.0
            }
        );
        // a click there tunes to the clicked frequency, not to the station
        assert!((app.click_target(900.0).tune_hz() - 900.0).abs() < 1e-9);
        assert!(app
            .far_station_note(900.0)
            .is_some_and(|t| t.contains("705")));
        assert!(app.far_station_note(790.0).is_none());
        // many signals: there is no capture range, so nothing is out of reach
        app.mode = ModeChoice::Multi;
        assert_eq!(app.click_target(900.0), ClickTarget::Plain(900.0));
        assert_eq!(app.click_target(725.0), ClickTarget::Snapped(705.0));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_tuning_outside_the_narrow_views_gets_an_arrow_note_and_none_inside() {
        // the narrow view (300-1200 Hz) and the wide one (200-2000 Hz)
        assert_eq!(
            off_view_text("cw", 2500.0, false).as_deref(),
            Some("→ 2500 Hz")
        );
        assert_eq!(
            off_view_text("cw", 250.0, false).as_deref(),
            Some("← 250 Hz")
        );
        assert_eq!(
            off_view_text("cw", 2500.0, true).as_deref(),
            Some("↓ 2500 Hz")
        );
        assert_eq!(
            off_view_text("cw", 250.0, true).as_deref(),
            Some("↑ 250 Hz")
        );
        assert_eq!(off_view_text("cw", 800.0, false), None);
        assert_eq!(off_view_text("wide", 1900.0, false), None);
        assert_eq!(
            off_view_text("wide", 2100.0, false).as_deref(),
            Some("→ 2100 Hz")
        );
        // the whole band shows every tone of the range
        for hz in [200.0, 600.0, 3500.0] {
            assert_eq!(off_view_text("full", hz, false), None, "{hz}");
        }
    }

    #[test]
    fn a_queue_action_with_an_old_key_or_an_empty_queue_changes_nothing() {
        use cw_lang::sap::ActionKind;
        let mut app = rtty_app("sap-act");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        app.freq_hz = 700.0;
        for kind in [
            ActionKind::Next,
            ActionKind::TogglePin,
            ActionKind::Skip,
            ActionKind::Listen,
            ActionKind::Back,
        ] {
            app.sap_act(kind, Some(3), 77);
            app.sap_act(kind, None, 0);
        }
        // nothing to choose from: the tuning and the view stay, and no pending command for the radio appears
        assert_eq!(app.freq_hz, 700.0);
        assert_eq!(app.mode, ModeChoice::Multi);
        assert!(app.state.sap.queue().view().selected.is_none());
    }

    #[test]
    fn a_click_or_menu_listen_outside_the_range_keeps_the_tuning_and_says_so() {
        let mut app = rtty_app("wf-out-of-range");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        app.freq_hz = 700.0;
        app.listen_to(3600.0);
        assert!((app.freq_hz - 700.0).abs() < 1e-9);
        assert!(
            app.mode == ModeChoice::Multi,
            "a refused click changes nothing"
        );
        let note = app.rtty_note_text().expect("a note");
        assert!(note.contains("700"), "{note}");
        app.listen_to(2500.0);
        assert!((app.freq_hz - 2500.0).abs() < 1e-9);
        assert!(app.mode == ModeChoice::Single);
    }

    #[test]
    fn the_label_strip_keeps_its_width_while_the_labels_are_on_and_is_none_when_off() {
        // the same width for a short and for a long label: the strip is measured from the character count, not the labels
        let a = label_strip_width(true, 90.0, 800.0);
        assert_eq!(a, 90.0 + 2.0 * LABEL_GAP);
        assert_eq!(label_strip_width(false, 90.0, 800.0), 0.0);
        // a narrow picture: the strip keeps to 40% of it
        assert!((label_strip_width(true, 300.0, 400.0) - 160.0).abs() < 1e-3);
    }

    #[test]
    fn the_overload_light_is_on_while_reading_and_until_its_time() {
        assert!(overload_active(true, 10.0, 12.0));
        assert!(!overload_active(true, 12.0, 12.0), "the light has gone out");
        assert!(!overload_active(false, 10.0, 12.0), "nothing is being read");
        assert!(
            !overload_active(true, 0.0, 12.0),
            "the stream has not begun"
        );
    }

    /// A frame is drawn headlessly with a channel marker: the label stands clear of the line (the
    /// gap the page uses) on a backing, and the backing does not cover the line.
    #[test]
    fn the_panel_draws_a_marker_with_its_label_clear_of_the_line() {
        use cw_engine::EngineEvent;
        assert!(
            (LABEL_GAP - 5.0).abs() < 1e-6,
            "as LABEL_GAP of web/waterfall.js"
        );
        let dir = std::env::temp_dir().join(format!("cw-app-wf-label-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.state.apply(EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 800.0,
            time_s: 0.0,
        });
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 300.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
        out.textures_delta.clear();
        let mut line_x = None;
        let mut backing = None;
        for clipped in &out.shapes {
            match &clipped.shape {
                // the marker line: 1.5 points wide, vertical
                egui::Shape::LineSegment { points, stroke }
                    if (stroke.width - 1.5).abs() < 1e-6 && points[0].x == points[1].x =>
                {
                    line_x = Some(points[0].x);
                }
                // the dark backing of the label: black with alpha 150
                egui::Shape::Rect(r) if r.fill == egui::Color32::from_black_alpha(150) => {
                    backing = Some(r.rect);
                }
                _ => {}
            }
        }
        let x = line_x.expect("the marker line of the channel is drawn");
        let rect = backing.expect("the label has a backing");
        // the backing is expanded by 2 points on each side: its text starts LABEL_GAP after the line
        assert!(
            (rect.min.x + 2.0 - (x + LABEL_GAP)).abs() < 0.01,
            "label at {} for a line at {x}",
            rect.min.x
        );
        assert!(rect.min.x > x, "the backing does not cover the line");
    }

    /// The height of the waterfall's top panel after a few frames at the requested height `px`, as the main window
    /// makes it (resizable, 60 to 400 points). A low panel must keep its height: the picture and the axis fit in it.
    fn panel_height_after_frames(app: &mut CwApp, px: f32) -> f32 {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut heights = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 400.0),
                )),
                ..Default::default()
            };
            let mut height = 0.0;
            let mut out = ctx.run_ui(input, |ui| {
                let wf = egui::Panel::top("waterfall-test")
                    .resizable(true)
                    .default_size(px)
                    .size_range(60.0..=400.0)
                    .show(ui, |ui| app.waterfall_panel(ui));
                height = wf.response.rect.height();
            });
            out.textures_delta.clear();
            heights.push(height);
        }
        heights.last().copied().unwrap_or(0.0)
    }

    /// Regression (T56.8): in Japanese the name of the button of the panel ("ウォーターフォール") did not fit the fixed 92 points, wrapped to two
    /// lines, and the overflow made the panel of the waterfall grow to about 350 points. The panel keeps the height it was given in the languages with
    /// the widest names, and the button is as wide as its name.
    #[test]
    fn a_wide_name_of_the_panel_button_does_not_grow_the_waterfall() {
        use crate::strings::{with_lang, Lang};
        let dir = std::env::temp_dir().join(format!("cw-app-wf-wide-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        for lang in [Lang::Ja, Lang::De, Lang::Ru, Lang::Zh, Lang::Ko] {
            with_lang(lang, || {
                let mut app = CwApp::with_settings(
                    crate::settings::Settings::default(),
                    dir.join("settings.json"),
                );
                for px in [100.0_f32, 130.0] {
                    let h = panel_height_after_frames(&mut app, px);
                    assert!(
                        (h - px).abs() < 0.5,
                        "{lang:?}: a panel asked for {px} points is {h} points high"
                    );
                }
                let r = app.wf_panel_button_rect;
                assert!(r.height() <= 22.5 && r.width() >= 92.0, "{lang:?}: {r:?}");
            });
        }
    }

    /// Regression (T39.1): a short waterfall window flickered. The picture was forced to at least 40 points and the
    /// axis strip was allocated on top of it, so the content was taller than the panel that holds it: the panel
    /// grew by the overflow, the layout below moved, and the next frame moved it back. Now the whole panel is one
    /// allocation and the picture is what remains above the axis, so the panel keeps the height it was given.
    #[test]
    fn a_short_waterfall_keeps_its_height_and_does_not_overflow() {
        let dir = std::env::temp_dir().join(format!("cw-app-wf-short-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        for px in [60.0_f32, 64.0, 70.0, 80.0, 110.0] {
            let h = panel_height_after_frames(&mut app, px);
            assert!(
                (h - px).abs() < 0.5,
                "a panel asked for {px} points is {h} points high"
            );
        }
    }

    /// The picture and the axis strip add up to the height of the panel at every height, with the axis whole when
    /// there is room for it.
    #[test]
    fn the_picture_takes_what_the_axis_leaves() {
        for h in [0.0_f32, 1.0, 18.0, 30.0, 60.0, 400.0] {
            let (pic, axis) = picture_and_axis(h);
            assert!((pic + axis - h).abs() < 1e-3, "{pic} + {axis} != {h}");
            assert!(pic >= 0.0 && axis >= 0.0);
            assert!((axis - AXIS_H.min(h)).abs() < 1e-3, "axis {axis} at {h}");
        }
    }

    /// A spectrum row: the noise in every bin, and the bin of `hz` raised by `extra` dB (the decoder's linear power).
    fn spectrum_row(hz: f64, noise_db: f32, extra_db: f32) -> Vec<f32> {
        let mut p = vec![10f32.powf(noise_db / 10.0); 513];
        // the spectrum bins are 7.8125 Hz apart (the engine's picture, `BIN_HZ`)
        let bin = (hz / 7.8125).round() as usize;
        p[bin] = 10f32.powf((noise_db + extra_db) / 10.0);
        p
    }

    /// The edge flashes of the picture: the blocks in the label colour of the palette (UX38-2: white, amber at night).
    fn edge_flash_count(shapes: &[egui::Shape], ink: egui::Color32) -> usize {
        shapes
            .iter()
            .filter(|s| match s {
                egui::Shape::Rect(r) => r.fill == ink,
                _ => false,
            })
            .count()
    }

    #[test]
    fn the_edge_flash_shows_a_keyed_station_when_the_setting_is_on() {
        // T38.18 reproduction: a station at 700 Hz keys (the newest row is loud at its bin) with the setting on
        let dir = std::env::temp_dir().join(format!("cw-app-wf-flash-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.change(crate::settings_ui::Setting::WfEdgeFlash(true));
        app.state.apply(cw_engine::EngineEvent::ChannelOpened {
            channel: 1,
            freq_hz: 700.0,
            time_s: 0.0,
        });
        for _ in 0..40 {
            app.state
                .waterfall
                .push_row(&spectrum_row(700.0, -80.0, 0.0));
        }
        // the key goes down: the tone is 40 dB over the noise in the newest rows
        for _ in 0..5 {
            app.state
                .waterfall
                .push_row(&spectrum_row(700.0, -80.0, 40.0));
        }
        let loud = shapes(&mut app, None);
        assert!(
            edge_flash_count(&loud, app.theme.wf_label) > 0,
            "a loud station on a channel must flash the edge when the setting is on"
        );
    }

    #[test]
    fn the_edge_flash_shows_the_tuned_station_before_its_channel_opens() {
        // T38.18: a station keys on the tuned frequency of the single mode while the decoder has not opened a channel
        let dir =
            std::env::temp_dir().join(format!("cw-app-wf-flash-tuned-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.change(crate::settings_ui::Setting::WfEdgeFlash(true));
        app.mode = ModeChoice::Single;
        app.freq_hz = 700.0;
        for _ in 0..40 {
            app.state
                .waterfall
                .push_row(&spectrum_row(700.0, -80.0, 0.0));
        }
        for _ in 0..5 {
            app.state
                .waterfall
                .push_row(&spectrum_row(700.0, -80.0, 40.0));
        }
        let shown = shapes(&mut app, None);
        assert!(
            edge_flash_count(&shown, app.theme.wf_label) > 0,
            "the tuned tone flashes"
        );
        // with the setting off nothing flashes
        app.change(crate::settings_ui::Setting::WfEdgeFlash(false));
        let off = shapes(&mut app, None);
        assert_eq!(edge_flash_count(&off, app.theme.wf_label), 0);
    }

    /// One frame of the panel (900 x 300 points) with the pointer at `pointer`; returns the shapes.
    fn shapes(app: &mut CwApp, pointer: Option<egui::Pos2>) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 300.0),
            )),
            events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
            ..Default::default()
        };
        let mut run = |input| {
            let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
            out.textures_delta.clear();
            out
        };
        if pointer.is_some() {
            run(egui::RawInput {
                screen_rect: input.screen_rect,
                ..Default::default()
            });
        }
        let out = run(input);
        out.shapes.into_iter().map(|c| c.shape).collect()
    }

    fn rtty_app(name: &str) -> CwApp {
        let dir = std::env::temp_dir().join(format!("cw-app-wf-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.set_rtty(true);
        app
    }

    /// The colour of the text pieces of the frame whose text contains `part`.
    fn text_colours(shapes: &[egui::Shape], part: &str) -> Vec<egui::Color32> {
        let mut out = Vec::new();
        for s in shapes {
            if let egui::Shape::Text(t) = s {
                if t.galley.text().contains(part) {
                    out.push(t.override_text_color.unwrap_or(t.fallback_color));
                }
            }
        }
        out
    }

    #[test]
    fn the_labels_are_white_on_their_dark_backing_in_every_palette_but_the_night() {
        for (choice, expect) in [
            (crate::theme::ThemeChoice::Light, egui::Color32::WHITE),
            (crate::theme::ThemeChoice::Dark, egui::Color32::WHITE),
            (crate::theme::ThemeChoice::Night, Theme::night().wf_label),
        ] {
            let mut app = rtty_app("label-colour");
            app.theme = Theme::resolve(choice, None);
            let sh = shapes(&mut app, None);
            let cols = text_colours(&sh, "M 2125");
            assert_eq!(cols, vec![expect], "{choice:?}");
        }
    }

    #[test]
    fn the_mark_label_stands_on_the_outer_side_and_the_space_line_does_not_cross_it() {
        for reverse in [false, true] {
            let mut app = rtty_app("label-side");
            app.extra.rtty.reverse = reverse;
            let sh = shapes(&mut app, None);
            let mut backings = Vec::new();
            let mut lines = Vec::new();
            for s in &sh {
                match s {
                    egui::Shape::Rect(r) if r.fill == egui::Color32::from_black_alpha(150) => {
                        backings.push(r.rect)
                    }
                    // the full-height lines (the axis ticks are short)
                    egui::Shape::LineSegment { points, .. }
                        if points[0].x == points[1].x
                            && (points[1].y - points[0].y).abs() > 100.0 =>
                    {
                        lines.push(points[0].x)
                    }
                    _ => {}
                }
            }
            // the mark label is the wider one (the other one is "S")
            backings.sort_by(|a, b| b.width().total_cmp(&a.width()));
            let (mark_label, space_label) = (backings[0], backings[1]);
            for x in &lines {
                assert!(
                    *x <= mark_label.min.x || *x >= mark_label.max.x,
                    "a line crosses the mark label (reverse {reverse})"
                );
            }
            let (mark_x, space_x) = (app.extra.rtty.mark_hz(), app.extra.rtty.space_hz());
            let _ = (mark_x, space_x);
            if reverse {
                assert!(
                    mark_label.min.x > space_label.max.x,
                    "REV: the mark is the upper tone, label to the right"
                );
            } else {
                assert!(
                    mark_label.max.x < space_label.min.x,
                    "NOR: the mark is the lower tone, label to the left"
                );
            }
        }
    }

    #[test]
    fn the_cursor_shows_the_pair_a_click_would_set_red_when_it_would_not_fit() {
        let mut app = rtty_app("preview");
        app.extra.rtty.shift_hz = 850.0;
        app.extra.rtty.center_hz = 2210.0;
        let thin = |sh: &[egui::Shape], c: egui::Color32| {
            sh.iter()
                .filter(|s| {
                    matches!(s, egui::Shape::LineSegment { points, stroke }
                    if points[0].x == points[1].x && stroke.color == c)
                })
                .count()
        };
        let base = shapes(&mut app, None);
        let error = app.theme.error;
        let red_before = thin(&base, error);
        // 1500 Hz is in band for the 850 Hz pair: no red line, an extra pair of thin lines
        let sh = shapes(&mut app, Some(egui::pos2(300.0, 100.0)));
        assert_eq!(thin(&sh, error), red_before);
        assert!(!text_colours(&sh, "M ").is_empty());
        // near the top of the band the space tone would pass 3900 Hz: red lines and the note
        let sh = shapes(&mut app, Some(egui::pos2(860.0, 100.0)));
        assert!(
            thin(&sh, error) > red_before,
            "the preview is red out of band"
        );
        assert!(
            !text_colours(&sh, txt().tone_out_of_band).is_empty(),
            "the note is on the label"
        );
    }

    /// T39.2 and T39.12: in the horizontal view a channel's tone is marked at the height of its frequency (the same map as
    /// the vertical view, along the height) with short marks at the edges; the time runs along the width.
    #[test]
    fn the_horizontal_view_draws_each_tone_across_the_picture_at_its_height() {
        let dir = std::env::temp_dir().join(format!("cw-app-wf-horiz-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.extra.wf_orient = "horizontal".into();
        app.state.apply(cw_engine::EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 800.0,
            time_s: 0.0,
        });
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 300.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
        out.textures_delta.clear();
        let mut ys = Vec::new();
        for clipped in &out.shapes {
            if let egui::Shape::LineSegment { points, stroke } = &clipped.shape {
                // a tone mark (T39.12): 2 points wide, horizontal, TONE_MARK_LEN long at an edge of the picture
                if (stroke.width - 2.0).abs() < 1e-6
                    && points[0].y == points[1].y
                    && (points[1].x - points[0].x - TONE_MARK_LEN).abs() < 1e-3
                {
                    ys.push(points[0].y);
                }
            }
        }
        // the picture is the panel without its bar (T39.25)
        let want = (300.0 - BAR_H) * crate::waterfall::hz_to_span_frac("full", 800.0);
        assert!(
            ys.iter().any(|y| (y - want).abs() < 1.0),
            "tone marks at {ys:?}, want about {want}"
        );
    }

    /// One pointer event of a test frame: pressed or released at a place.
    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// T39.23, T39.26 (B1, B3), T39.28: the settings window opens at the right edge of the window, under the button of the
    /// picture; it keeps one height after several frames, bounded by the screen; it is dragged by its title bar; a drag past
    /// the edge stops at the edge; and the next opening starts at the right edge again.
    #[test]
    fn the_settings_window_opens_at_the_right_edge_and_is_dragged_by_its_title() {
        let dir = std::env::temp_dir().join(format!("cw-app-wf-dock-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        app.change(crate::settings_ui::Setting::WfPanelOpen(true));
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1024.0, 600.0));
        // one frame: the waterfall (a top panel of the window, as in the main layout), then the settings window
        // the clock goes on between the frames: the window fades in and out in time, as in the program
        let clock = std::cell::Cell::new(0.0_f64);
        let frame = |app: &mut CwApp, events: Vec<egui::Event>| -> Option<egui::Rect> {
            clock.set(clock.get() + 0.1);
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(clock.get()),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::Panel::top("wf-test")
                    .resizable(true)
                    .default_size(150.0)
                    .size_range(60.0..=400.0)
                    .show(ui, |ui| app.waterfall_panel(ui));
                let c = ui.ctx().clone();
                app.wf_settings_window(&c);
            });
            out.textures_delta.clear();
            ctx.memory(|m| m.area_rect(wf_panel_id(app.wf_panel_epoch)))
        };
        // a drag: the pointer goes to the title bar, moves in steps and lets go
        let drag = |app: &mut CwApp, from: egui::Pos2, to: egui::Pos2| -> Option<egui::Rect> {
            frame(app, vec![egui::Event::PointerMoved(from)]);
            frame(app, vec![press(from, true)]);
            let mut last = None;
            for k in 1..=4 {
                let p = from + (to - from) * (k as f32 / 4.0);
                last = frame(app, vec![egui::Event::PointerMoved(p)]);
            }
            frame(app, vec![press(to, false)]);
            last
        };

        let rects: Vec<Option<egui::Rect>> = (0..10).map(|_| frame(&mut app, vec![])).collect();
        let shown: Vec<egui::Rect> = rects.iter().skip(3).flatten().copied().collect();
        assert!(shown.len() >= 6, "the window is drawn: {rects:?}");
        let first = shown[shown.len() - 1];
        for r in &shown {
            assert!(
                (r.height() - first.height()).abs() < 0.5,
                "the height is stable: {shown:?}"
            );
            assert!(
                (r.top() - first.top()).abs() < 0.5,
                "the window does not move: {shown:?}"
            );
        }
        assert!(first.height() <= 400.0, "the window is bounded: {first:?}");
        assert!(
            screen.contains_rect(first),
            "the window is on the screen: {first:?}"
        );
        assert!(
            (first.right() - (screen.right() - 4.0)).abs() < 1.0,
            "at the right edge of the window: {first:?}"
        );
        let button = app.wf_panel_button_rect;
        assert!(
            button.is_positive(),
            "the button of the picture is drawn: {button:?}"
        );
        assert!(
            first.top() >= button.bottom() - 0.5,
            "it grows from under the button: top {}, button bottom {}",
            first.top(),
            button.bottom()
        );

        // dragged by the title bar, by the offset of the pointer
        let grab = egui::pos2(first.left() + 60.0, first.top() + 10.0);
        let moved = drag(&mut app, grab, grab + egui::vec2(-200.0, -80.0))
            .expect("the window after the drag");
        assert!(
            (moved.left() - first.left() + 200.0).abs() < 1.5
                && (moved.top() - first.top() + 80.0).abs() < 1.5,
            "the title bar moves the window: {first:?} -> {moved:?}"
        );
        // a drag past the corner stops at the edges of the screen
        let grab = egui::pos2(moved.left() + 60.0, moved.top() + 10.0);
        let far = drag(&mut app, grab, egui::pos2(1500.0, 900.0)).expect("the window far away");
        assert!(
            screen.contains_rect(far),
            "a drag past the edge stops at the edge: {far:?}"
        );

        // closed, and opened again: it starts at the right edge under the button
        app.change(crate::settings_ui::Setting::WfPanelOpen(false));
        frame(&mut app, vec![]);
        app.change(crate::settings_ui::Setting::WfPanelOpen(true));
        let again: Vec<egui::Rect> = (0..8).filter_map(|_| frame(&mut app, vec![])).collect();
        let back = again.last().copied().expect("the window is drawn again");
        assert!(
            (back.right() - (screen.right() - 4.0)).abs() < 1.0
                && (back.top() - first.top()).abs() < 0.5,
            "the next opening starts at the right edge again: {back:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// the frame has no backdrop over the screen, and a change made in it is drawn at once (the look of the picture follows).
    #[test]
    fn the_settings_panel_is_not_modal_and_applies_at_once() {
        let dir = std::env::temp_dir().join(format!("cw-app-wf-panel-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024.0, 600.0),
            )),
            ..Default::default()
        };
        app.change(crate::settings_ui::Setting::WfPanelOpen(true));
        // a new window is laid out in the first frame and drawn in the second
        let frame = |app: &mut CwApp| {
            let mut out = ctx.run_ui(input(), |ui| {
                app.waterfall_panel(ui);
                let c = ui.ctx().clone();
                app.wf_settings_window(&c);
            });
            out.textures_delta.clear();
            out
        };
        frame(&mut app);
        let out = frame(&mut app);
        let title = txt().wf_panel_title;
        let shown: Vec<&egui::Shape> = out.shapes.iter().map(|c| &c.shape).collect();
        let has_title = shown
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains(title)));
        assert!(has_title, "the panel's title is drawn");
        let backdrop = shown.iter().any(|s| match s {
            egui::Shape::Rect(r) => r.rect.width() >= 1024.0 && r.rect.height() >= 600.0,
            _ => false,
        });
        assert!(
            !backdrop,
            "no backdrop covers the screen: the rest of the window stays usable"
        );
        // a change in the panel is the setting: the picture is drawn again with the new look at once
        app.change(crate::settings_ui::Setting::WfLook("neon".into()));
        let mut out = ctx.run_ui(input(), |ui| {
            app.waterfall_panel(ui);
            let c = ui.ctx().clone();
            app.wf_settings_window(&c);
        });
        out.textures_delta.clear();
        assert_eq!(
            app.texture_style.0, "neon",
            "the picture follows the change"
        );
        // closed, the panel is not drawn and its state is kept as the setting
        app.change(crate::settings_ui::Setting::WfPanelOpen(false));
        let mut out = ctx.run_ui(input(), |ui| {
            let c = ui.ctx().clone();
            app.wf_settings_window(&c);
        });
        out.textures_delta.clear();
        let gone = !out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(title)));
        assert!(gone, "a closed panel is not drawn");
        assert!(!app.extra.wf_panel_open);
    }

    /// T39.29: Esc closes the panel after the keyboard has moved the focus into it. The focus is moved with real Tab key
    /// events (nothing here calls `request_focus`); the panel is closed by a real Esc event in the next frame.
    #[test]
    fn esc_closes_the_settings_panel_when_the_tab_key_moved_the_focus_into_it() {
        let dir = std::env::temp_dir().join(format!("cw-app-wf-esc-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let key = |key: egui::Key| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let run = |app: &mut CwApp, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1024.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.waterfall_panel(ui);
                    let c = ui.ctx().clone();
                    app.wf_settings_window(&c);
                },
            );
            out.textures_delta.clear();
        };
        app.change(crate::settings_ui::Setting::WfPanelOpen(true));
        // the window is laid out in the first frames
        run(&mut app, vec![]);
        run(&mut app, vec![]);
        let layer = app.wf_panel_layer.expect("the panel is drawn");
        // Tab until the keyboard focus is on a widget inside the panel (the picture's buttons come first)
        let mut inside = false;
        for _ in 0..300 {
            run(&mut app, vec![key(egui::Key::Tab)]);
            inside = ctx
                .memory(|m| m.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|r| r.layer_id == layer);
            if inside {
                break;
            }
        }
        assert!(inside, "Tab reaches a widget of the panel");
        // the frame in which the focus is inside and the next one: Esc is a real key event
        run(&mut app, vec![]);
        assert!(app.extra.wf_panel_open, "the panel is open before Esc");
        run(&mut app, vec![key(egui::Key::Escape)]);
        assert!(
            !app.extra.wf_panel_open,
            "Esc closes the panel while the focus is inside it"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// UX38b-2: the vertical flash does not cover the label of its tone (the label row at the top of the picture, to the right of
    /// the line or to its left): the two rectangles do not meet.
    #[test]
    fn the_vertical_flash_does_not_cover_the_label_of_its_tone() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let x = 200.0;
        let block = egui::Rect::from_center_size(
            egui::pos2(x, rect.top() + FLASH_V_TOP + FLASH_V.y / 2.0),
            FLASH_V,
        );
        // the height of a label as the font lays it out (monospace 12 points, as `wf_label`), not a guess
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |_| {});
        out.textures_delta.clear();
        let text_h = ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                "600 Hz".to_string(),
                egui::FontId::monospace(12.0),
                egui::Color32::WHITE,
            )
            .size()
            .y
        });
        assert!(
            2.0 + text_h < FLASH_V_TOP,
            "the label of 12 points is {text_h} points high: the flash must start below it ({FLASH_V_TOP})"
        );
        // a label of the tone: at the top, LABEL_GAP from the line, as tall as its font lays it out
        for at in [x + LABEL_GAP, x - LABEL_GAP - 80.0] {
            let label = egui::Rect::from_min_size(
                egui::pos2(at, rect.top() + 2.0),
                egui::vec2(80.0, text_h),
            );
            assert!(
                !block.intersects(label),
                "the flash {block:?} covers the label {label:?}"
            );
        }
    }

    /// CR38-1: on the light look (`paper`) the flash is dark with a light outline; on the dark looks it is the label colour
    /// with the backing colour as its outline.
    #[test]
    fn the_edge_flash_stays_visible_on_the_light_look() {
        let label = egui::Color32::from_rgb(0xff, 0xff, 0xff);
        let bg = egui::Color32::from_rgb(0x02, 0x03, 0x0f);
        let (fill, outline) = flash_colours(true, label, bg);
        assert_eq!(fill, egui::Color32::from_rgb(0x12, 0x23, 0x4a));
        assert_eq!(outline, egui::Color32::from_white_alpha(224));
        let (fill, outline) = flash_colours(false, label, bg);
        assert_eq!(fill, label);
        assert_eq!(outline, bg);
    }
}
