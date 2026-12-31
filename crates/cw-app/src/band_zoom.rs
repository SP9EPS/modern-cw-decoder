//! Zooming and moving the picture of the band mode (FUNC8.4, SPEC §24): the rows with every bin of the spectrum ([`BinRows`]), the piece of them that a
//! view needs ([`Piece`]) and the view itself. The gestures, the buttons and the arithmetic are those of the ordinary waterfall (`wf_zoom.rs`,
//! `cw_engine::zoom`).

use crate::app::CwApp;
use crate::band::TrackState;
use crate::band::KEEP_ROWS;
use crate::band_ui::{heard_row, BandPicture, BandUi};
use crate::strings::{fill, s as txt};
use crate::waterfall::{level_index, unit_of};
use crate::wf_zoom::{EdgeSign, ViewState, Zoomable};
use cw_engine::zoom::{khz_decimals, khz_fixed, Limits, View};
use cw_iq::live::{BinRow, ROW_MAX_COLUMNS};
use std::collections::VecDeque;

/// The narrowest view of the band, Hz: about 171 bins.
pub const BAND_MIN_HZ: f64 = 1000.0;
/// A view of more bins than this has them pooled, so that its texture has room for a margin within [`ROW_MAX_COLUMNS`].
const SEEN_COLUMNS: f64 = 1792.0;
/// How far from a signal a click still picks it: so many hertz, in a zoomed view so many points, and never less than the last, Hz.
const PICK_HZ: f64 = 250.0;
const PICK_PT: f64 = 24.0;
const PICK_LEAST_HZ: f64 = 30.0;
/// The height of the row of buttons under the picture, points.
pub(crate) const BAR_H: f32 = 26.0;

/// The rows of the picture with every bin, in one block of memory that is taken with the first of them and given back with the whole.
#[derive(Default)]
pub struct BinRows {
    /// `KEEP_ROWS` rows of `bins` levels.
    data: Vec<u8>,
    bins: usize,
    /// The place in `data` of the next row.
    next: usize,
    /// For each row of the picture, the newest last: its place in `data` and what its levels stand for; `None` for a row that came without bins.
    rows: VecDeque<Option<(usize, f32)>>,
}

impl BinRows {
    /// Takes the bins of the newest row of the picture, if it has any.
    pub fn push(&mut self, row: Option<BinRow>) {
        let kept = row.filter(|r| !r.levels.is_empty()).map(|r| {
            let n = r.levels.len();
            if n != self.bins {
                self.rows.iter_mut().for_each(|r| *r = None);
                self.data = vec![0; n * KEEP_ROWS];
                (self.bins, self.next) = (n, 0);
            }
            let at = self.next;
            self.data[at * n..(at + 1) * n].copy_from_slice(&r.levels);
            self.next = (at + 1) % KEEP_ROWS;
            (at, r.top_db)
        });
        self.rows.push_back(kept);
        while self.rows.len() > KEEP_ROWS {
            self.rows.pop_front();
        }
    }

    /// Forgets the rows and keeps the memory: the picture begins anew.
    pub fn clear(&mut self) {
        self.rows.clear();
    }

    /// Bins of a row, 0 without any.
    pub fn bins(&self) -> usize {
        self.bins
    }

    /// The row `age` back from the newest: its levels and the level of the byte 255, dB.
    fn row(&self, age: usize) -> Option<(&[u8], f32)> {
        let i = self.rows.len().checked_sub(1 + age)?;
        let (at, top) = (*self.rows.get(i)?)?;
        Some((self.data.get(at * self.bins..(at + 1) * self.bins)?, top))
    }

    /// Bytes of the kept rows.
    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.data.capacity()
    }
}

/// A piece of the rows that is drawn into a texture: a view and up to a quarter of it more on each side, so that a small move needs nothing new. Its
/// columns stand on a grid that does not depend on the piece, so that the picture does not shimmer when it moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Bins in a column.
    pool: usize,
    /// The first column, counted from the first bin.
    first: usize,
    /// The number of columns.
    cols: usize,
}

impl Piece {
    /// The piece for the bins `from..to` of `bins`.
    fn of((from, to): (f64, f64), bins: usize) -> Piece {
        let mut pool = 1usize;
        while (to - from) / pool as f64 > SEEN_COLUMNS {
            pool *= 2;
        }
        let first = (from.max(0.0) / pool as f64).floor() as usize;
        let end = (to.max(0.0) / pool as f64).ceil() as usize;
        let seen = end.saturating_sub(first);
        let more = (seen / 4).min(ROW_MAX_COLUMNS.saturating_sub(seen) / 2);
        let left = first.saturating_sub(more);
        let right = (end + more).min(bins / pool);
        Piece {
            pool,
            first: left,
            cols: right.saturating_sub(left),
        }
    }

    /// Whether this piece shows the bins `from..to` as finely as one made for them.
    fn serves(self, (from, to): (f64, f64), bins: usize) -> bool {
        let lo = (self.first * self.pool) as f64;
        let hi = ((self.first + self.cols) * self.pool) as f64;
        lo <= from && hi >= to && self.pool <= Piece::of((from, to), bins).pool
    }

    /// The bins `from..to` as parts of the texture.
    fn part(self, (from, to): (f64, f64)) -> (f32, f32) {
        let of =
            |bin: f64| ((bin / self.pool as f64 - self.first as f64) / self.cols as f64) as f32;
        (of(from), of(to))
    }
}

impl BandPicture {
    /// How far a view of the picture may go, baseband Hz: the edges of the columns that are shown; `None` while there is no picture.
    pub fn limits(&self) -> Option<Limits> {
        let (c0, c1) = self.usable_columns();
        let l = Limits {
            lo: self.bb_of_column(c0 as f64 - 0.5),
            hi: self.bb_of_column(c1 as f64 - 0.5),
            least: BAND_MIN_HZ,
        };
        (l.hi > l.lo).then_some(l)
    }

    /// The bins of a row that can be drawn: those of the spectrum, or the columns of the whole picture when no row has any.
    fn grid(&self) -> usize {
        match self.fine.bins() {
            0 => self.columns(),
            n => n,
        }
    }

    /// The bins `from..to` of a view.
    fn bins_of(&self, view: View) -> (f64, f64) {
        let cols = self.columns() as f64;
        let low = self.geometry.0 - 0.5 * self.geometry.1;
        let per_hz = self.grid() as f64 / (cols * self.geometry.1);
        ((view.lo - low) * per_hz, (view.hi - low) * per_hz)
    }

    /// The piece to draw for a view: the one that is `drawn` while it serves.
    pub fn piece(&self, view: View, drawn: Option<Piece>) -> Piece {
        let (at, bins) = (self.bins_of(view), self.grid());
        drawn
            .filter(|p| p.serves(at, bins))
            .unwrap_or_else(|| Piece::of(at, bins))
    }

    /// The part of the texture of `piece` that `view` shows.
    pub fn part(&self, piece: Piece, view: View) -> (f32, f32) {
        piece.part(self.bins_of(view))
    }

    /// The picture of a piece as [`BandPicture::rgba`]: every column is the strongest of its bins, the levels are those of the whole band.
    pub fn rgba_piece(
        &self,
        piece: Piece,
        range_db: f32,
        style: &crate::waterfall_look::Style,
    ) -> (usize, usize, Vec<u8>) {
        let (w, h) = (piece.cols, KEEP_ROWS);
        let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
        let mut out = ground.repeat(w * h);
        let (lo, span) = self.scale(range_db);
        let colour = |db: f32| {
            let c = style.lut[level_index(unit_of(db, lo, span))];
            [c[0], c[1], c[2], 255]
        };
        // the colours of the 256 levels, made anew when a row has another top
        let mut table = (f32::NAN, [ground; 256]);
        let from = piece.first * piece.pool;
        let coarse = (self.grid() / self.columns().max(1)).max(1);
        for (age, line) in out
            .as_chunks_mut::<4>()
            .0
            .chunks_exact_mut(w.max(1))
            .enumerate()
        {
            if let Some((levels, top_db)) = self.fine.row(age) {
                if table.0 != top_db {
                    let scale = BinRow {
                        top_db,
                        levels: Vec::new(),
                    };
                    let colours = std::array::from_fn(|b| colour(scale.db(b as u8)));
                    table = (top_db, colours);
                }
                let levels = levels.get(from..).unwrap_or_default();
                if piece.pool == 1 {
                    for (o, &b) in line.iter_mut().zip(levels) {
                        *o = table.1[usize::from(b)];
                    }
                } else {
                    for (o, bins) in line.iter_mut().zip(levels.chunks(piece.pool)) {
                        let most = bins.iter().fold(0u8, |m, &b| m.max(b));
                        *o = table.1[usize::from(most)];
                    }
                }
            } else if let Some(row) = self.row(age) {
                // (a row that came without bins is stretched from the whole picture)
                for (c, o) in line.iter_mut().enumerate() {
                    if let Some(&db) = row.get((from + c * piece.pool) / coarse) {
                        *o = colour(db);
                    }
                }
            }
        }
        (w, h, out)
    }
}

/// How far from a signal a click still picks it, Hz, where a point of the picture is `hz_per_pt` wide.
pub(crate) fn pick_reach_hz(hz_per_pt: f64) -> f64 {
    (PICK_PT * hz_per_pt).clamp(PICK_LEAST_HZ, PICK_HZ)
}

/// The decimals of the frequencies in kHz that say what a view `width` Hz wide shows.
fn range_decimals(width: f64) -> usize {
    if width < 10_000.0 {
        2
    } else {
        1
    }
}

impl Zoomable for BandUi {
    fn limits(&self) -> Limits {
        // (without a picture nothing can be zoomed: see `band_gestures`)
        self.picture.limits().unwrap_or(Limits {
            lo: 0.0,
            hi: BAND_MIN_HZ,
            least: BAND_MIN_HZ,
        })
    }

    fn seen(&self) -> View {
        self.wf.zoom.unwrap_or_else(|| self.limits().whole())
    }

    fn show(&mut self, view: View) {
        let whole = self.limits().whole();
        self.wf.zoom = (view.width() < whole.width() - 1e-6).then_some(view);
        self.view_center = self.picture.center_hz;
    }

    fn hz_at(&self, frac: f32) -> f64 {
        let view = self.seen();
        view.lo + f64::from(frac) * view.width()
    }

    fn view_state(&mut self) -> &mut ViewState {
        &mut self.wf
    }
}

impl BandUi {
    /// The view keeps its radio frequencies when the receiver has another centre, as long as all of them are still in the stream; else the whole band is seen.
    pub(crate) fn keep_view(&mut self) {
        let Some(limits) = self.picture.limits() else {
            return;
        };
        let by = match (self.view_center, self.picture.center_hz) {
            (Some(was), Some(now)) => was - now,
            _ => 0.0,
        };
        self.view_center = self.picture.center_hz;
        let Some(view) = self.wf.zoom else {
            return;
        };
        let (lo, hi) = (view.lo + by, view.hi + by);
        let there = lo >= limits.lo - 1e-3 && hi <= limits.hi + 1e-3;
        self.wf.zoom = there.then(|| limits.view(lo, hi));
    }

    /// The zoomed view goes with what is heard when that lies outside it: just so far that it is a tenth of the width from the edge.
    pub(crate) fn show_heard(&mut self, bb_hz: f64) {
        if let Some(view) = self.wf.zoom {
            if !(view.lo..=view.hi).contains(&bb_hz) {
                self.wf.zoom = Some(self.limits().follow(view, bb_hz));
            }
        }
    }

    /// [`BandUi::show_heard`] for a place `bb_hz` ± `half`: all of it comes into view. When its middle is in view already, nothing moves.
    pub(crate) fn show_place(&mut self, bb_hz: f64, half: f64) {
        if let Some(view) = self.wf.zoom {
            if !(view.lo..=view.hi).contains(&bb_hz) {
                let l = self.limits();
                self.wf.zoom = Some(l.follow(l.follow(view, bb_hz - half), bb_hz + half));
            }
        }
    }

    /// The state for the next stream or after a Clear: nothing but the zoomed view, which stays when the stream has its frequencies ([`BandUi::keep_view`]).
    pub(crate) fn next(&self) -> BandUi {
        let mut next = BandUi::default();
        next.wf.zoom = self.wf.zoom;
        next.view_center = self.view_center;
        next
    }

    /// The frequency that is heard as the thread reports it. The view follows it unless a click in the picture asked for it.
    pub(crate) fn hears(&mut self, bb_hz: Option<f64>) {
        let was = std::mem::replace(&mut self.listening, bb_hz);
        let Some(bb) = bb_hz else {
            return;
        };
        if self.asked == bb_hz {
            self.asked = None;
        } else if bb_hz != was {
            self.show_heard(bb);
        }
    }

    /// The zoomed view goes with the station of the table that is heard when it drifts by itself, as the ordinary waterfall does
    /// ([`cw_engine::zoom::Follower`]). The listening stays where it was asked for.
    pub(crate) fn go_with_the_station(&mut self, now_s: f64) {
        let row = heard_row(&self.tracks, self.listening, self.selected);
        let mut decoded = self
            .tracks
            .iter()
            .filter(|t| t.state == TrackState::Decoding);
        let heard = decoded.find(|t| Some(t.id) == row).map(|t| (t.id, t.bb_hz));
        let there = self.picture.limits().zip(self.wf.zoom);
        let Some((limits, view)) = there else {
            self.wf.follower.see(false, now_s, heard);
            return;
        };
        let clicked = self
            .wf
            .clicked_hz
            .filter(|_| self.wf.clicked_hz == self.listening);
        self.wf.zoom = Some(self.wf.follower.go(limits, view, now_s, heard, clicked));
    }

    /// One step closer or out with a key or a button.
    pub(crate) fn band_zoom_step(&mut self, closer: i32) {
        if self.picture.limits().is_some() {
            self.step_zoom(closer, self.listening);
        }
    }

    /// The view one step down or up the band with a key.
    pub(crate) fn band_move_step(&mut self, up: i32) {
        if self.picture.limits().is_some() {
            self.step_move(up);
        }
    }

    /// The gestures in the picture `pic`.
    pub(crate) fn band_gestures(&mut self, ui: &egui::Ui, resp: &egui::Response, pic: egui::Rect) {
        if self.picture.limits().is_some() {
            self.gestures(ui, resp, pic, false, false);
        }
    }
}

impl CwApp {
    /// The row under the picture: the whole band, − and +, and in a zoomed view what it shows.
    pub(crate) fn band_zoom_bar(&mut self, ui: &mut egui::Ui, bar: egui::Rect) {
        let state = &mut self.band_ui;
        let there = state.picture.limits();
        let before = state.wf.zoom;
        let zoomed = state.wf.zoom.is_some();
        let row = bar.shrink2(egui::vec2(4.0, 2.0));
        let right = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().interact_size.y = row.height();
                    let whole = egui::Button::new(txt().wf_span_full).selected(!zoomed);
                    if ui.add(whole).clicked() {
                        state.wf.zoom = None;
                    }
                    let width = state.seen().width();
                    let on = [
                        there.is_some() && zoomed,
                        there.is_some() && width > BAND_MIN_HZ + 1e-6,
                    ];
                    if let Some(closer) = state.wf.step_buttons(ui, on) {
                        state.band_zoom_step(closer);
                    }
                    ui.min_rect().right()
                },
            )
            .inner;
        if there.is_none() {
            return;
        }
        if before != state.wf.zoom {
            ui.ctx().request_repaint(); // the picture above is drawn already
        }
        let view = state.seen();
        let zoomed = state.wf.zoom.is_some();
        let center = state.picture.center_hz.unwrap_or(state.center_hz);
        let d = range_decimals(view.width());
        let khz = |hz: f64| crate::iq_file::local(&khz_fixed(hz, d));
        let (lo, hi) = (khz(center + view.lo), khz(center + view.hi));
        let text = fill(txt().band_seen, &[&lo, &hi, &khz(view.width())]);
        let words = if zoomed { &text } else { txt().wf_span_full };
        state.wf.tell_reader(ui, view, zoomed, words);
        if zoomed {
            let short = format!("{lo}–{hi} kHz");
            ViewState::range_text(ui, bar, (right, bar.right()), &text, &short);
        }
    }

    /// The sign at the edge of a zoomed view beyond which the frequency that is heard lies: a click brings the view to it and tunes nothing.
    pub(crate) fn band_edge_sign(&mut self, painter: &egui::Painter, pic: egui::Rect) {
        let state = &mut self.band_ui;
        state.wf.signs.clear();
        let (Some(view), Some(bb)) = (state.wf.zoom, state.listening) else {
            return;
        };
        if (view.lo..=view.hi).contains(&bb) {
            return;
        }
        let khz = band_khz(state.picture.center_hz.unwrap_or(state.center_hz) + bb);
        let below = bb < view.lo;
        let (text, pos, align) = if below {
            let at = egui::pos2(pic.left() + 3.0, pic.center().y);
            (format!("← {khz} kHz"), at, egui::Align2::LEFT_CENTER)
        } else {
            let at = egui::pos2(pic.right() - 3.0, pic.center().y);
            (format!("→ {khz} kHz"), at, egui::Align2::RIGHT_CENTER)
        };
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), ink);
        let at = align.anchor_size(pos, galley.size());
        painter.rect_filled(at.expand(2.0), 2.0, backing);
        painter.galley(at.min, galley, ink);
        self.band_ui.wf.signs.push(EdgeSign {
            rect: at.expand(2.0),
            hz: bb,
            channel: None,
        });
    }

    /// The tooltip and the pointer over the picture `pic`: over the sign at the edge a hand and where a click goes back to; else, at the pointer, the
    /// frequency there, the `words` of a place to call CQ after it or, in the whole band, instead of it, and in the first seconds of the visit how the picture is zoomed and moved.
    pub(crate) fn band_hover(
        &mut self,
        resp: &egui::Response,
        pic: egui::Rect,
        words: Option<String>,
    ) {
        let Some(pos) = resp.hover_pos().filter(|p| pic.contains(*p)) else {
            self.band_ui.wf.tip_since = None;
            return;
        };
        let state = &mut self.band_ui;
        let center = state.picture.center_hz.unwrap_or(state.center_hz);
        let resp = resp.clone();
        if let Some(sign) = state.wf.sign_at(pos) {
            let back = fill(txt().band_back_to, &[&band_khz(center + sign.hz)]);
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text_at_pointer(back);
            return;
        }
        let rf = center + state.hz_at((pos.x - pic.left()) / pic.width().max(1.0));
        let comma = crate::strings::lang().decimal_comma();
        let here = format!("{} kHz", crate::sdr::dial_text(rf, comma));
        // near by a place is wide: a click listens at the pointer too
        let mut text = match words {
            Some(words) if state.wf.zoom.is_some() => format!("{here}\n{words}"),
            Some(words) => words,
            None => here,
        };
        let now = resp.ctx.input(|i| i.time);
        let left = state.wf.tip_left(now);
        if left.is_some() {
            text = format!("{text}\n{}", txt().wf_view_tip);
        }
        let resp = resp.on_hover_text_at_pointer(text);
        if let Some(left) = left {
            state.wf.tip_runs(&resp, now, left);
        }
    }
}

/// A radio frequency as the sign at the edge says it: kHz to 10 Hz.
fn band_khz(hz: f64) -> String {
    crate::iq_file::local(&khz_fixed(hz, 2))
}

/// The label of a tick of the axis at `hz` in a zoomed view whose ticks are `step_hz` apart.
pub(crate) fn tick_text(hz: f64, step_hz: f64) -> String {
    crate::iq_file::local(&khz_fixed(hz, khz_decimals(step_hz)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::band::{TrackEntry, TrackState};
    use crate::settings::Settings;
    use cw_core::rng::Rng;
    use cw_iq::live::WaterRow;
    use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};

    const WINDOW: Vec2 = Vec2::new(1000.0, 344.0);
    /// The height of the axis over the picture.
    const AXIS_H: f32 = 18.0;
    const CENTER: f64 = 7_048_000.0;
    const CTRL: Modifiers = Modifiers::COMMAND;

    /// The picture of the band in a window of its own, driven by events.
    struct Bench {
        app: CwApp,
        ctx: egui::Context,
        time: f64,
        shapes: Vec<egui::epaint::ClippedShape>,
        cursor: egui::CursorIcon,
        size: Vec2,
    }

    fn geometry(rate: f64, cols: usize) -> (f64, f64) {
        let bin = 96_000.0 / 16_384.0;
        let w = rate / cols as f64;
        (-rate / 2.0 + w / 2.0 - bin / 2.0, w)
    }

    /// A view of the band (`View::new` keeps to the sound).
    fn view(lo: f64, hi: f64) -> View {
        View { lo, hi }
    }

    /// A row of a stream of `rate` whose bins are `level`, the columns the strongest of them.
    fn row(rate: f64, center: f64, level: impl Fn(usize) -> f32, with_bins: bool) -> WaterRow {
        let n = (rate / 96_000.0) as usize * 16_384;
        let db: Vec<f32> = (0..n).map(level).collect();
        let top_db = db.iter().copied().fold(f32::MIN, f32::max);
        let byte = |d: f32| (255.5 - (top_db - d) / 0.5).clamp(0.0, 255.0) as u8;
        WaterRow {
            t_s: 0.0,
            center_hz: Some(center),
            db: db
                .chunks(n / 2048)
                .map(|c| c.iter().copied().fold(f32::MIN, f32::max))
                .collect(),
            bins: with_bins.then(|| BinRow {
                top_db,
                levels: db.iter().map(|&d| byte(d)).collect(),
            }),
        }
    }

    /// The bin of a stream of `rate` at a baseband frequency.
    fn bin_at(rate: f64, bb: f64) -> usize {
        ((bb + rate / 2.0) * 16_384.0 / 96_000.0).round() as usize
    }

    fn track(id: u32, bb_hz: f64) -> TrackEntry {
        TrackEntry {
            id,
            bb_hz,
            rf_hz: Some(CENTER + bb_hz),
            snr_db: 20.0,
            t_first: 0.0,
            state: TrackState::Decoding,
            text: "CQ".into(),
            t_text: 1.0,
            word_open: true,
            cut: Vec::new(),
            no_start: Vec::new(),
        }
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let mut b = Bench::empty(name);
            b.rows(96_000.0, CENTER, 3);
            b.frame(vec![]);
            b.frame(vec![]);
            b
        }

        /// The band mode whose last table is on the screen, without a picture.
        fn empty(name: &str) -> Bench {
            let id = std::process::id();
            let dir = cw_testkit::temp_dir().join(format!("cw-app-band-zoom-{name}-{id}"));
            std::fs::remove_dir_all(&dir).ok();
            let mut app = CwApp::with_settings(Settings::default(), dir.join("settings.json"));
            app.band_ui.stopped = true;
            app.band_ui.center_hz = CENTER;
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            Bench {
                app,
                ctx,
                time: 0.0,
                shapes: Vec::new(),
                cursor: Default::default(),
                size: WINDOW,
            }
        }

        /// New rows of noise with a signal at 5 kHz, as `band_tick` takes them.
        fn rows(&mut self, rate: f64, center: f64, n: usize) {
            let hot = bin_at(rate, 5000.0);
            for _ in 0..n {
                let level = |j: usize| if j == hot { -30.0 } else { -90.0 };
                let r = row(rate, center, level, true);
                self.ui().picture.push(r, geometry(rate, 2048));
            }
            self.ui().center_hz = center;
            self.ui().keep_view();
        }

        fn ui(&mut self) -> &mut BandUi {
            &mut self.app.band_ui
        }

        fn view(&self) -> View {
            self.app.band_ui.seen()
        }

        fn run(
            &mut self,
            mut events: Vec<Event>,
            modifiers: Modifiers,
            add: impl FnMut(&mut CwApp, &mut egui::Ui),
        ) {
            let mut add = add;
            self.time += 0.016;
            events.insert(0, Event::ModifiersChanged(modifiers));
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| add(app, ui));
            out.textures_delta.clear();
            self.shapes = out.shapes;
            self.cursor = out.platform_output.cursor_icon;
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.run(events, Modifiers::NONE, CwApp::band_picture_ui);
        }

        /// A key as the window gets it: the shortcuts first, then the picture.
        fn press(&mut self, key: Key, modifiers: Modifiers) {
            let down = Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            };
            for events in [vec![down], vec![]] {
                self.run(events, modifiers, |app, ui| {
                    app.handle_shortcuts(ui.ctx());
                    if app.band_shown() {
                        app.band_picture_ui(ui);
                    }
                });
            }
        }

        fn wheel(&mut self, at: Pos2, delta: Vec2, modifiers: Modifiers) {
            let turn = Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers,
            };
            let events = vec![Event::PointerMoved(at), turn];
            self.run(events, modifiers, CwApp::band_picture_ui);
        }

        fn button(&mut self, at: Pos2, pressed: bool) {
            self.frame(vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }

        fn click(&mut self, at: Pos2) {
            self.button(at, true);
            self.button(at, false);
            self.time += 1.0;
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.button(from, true);
            for k in 1..=8 {
                let at = from + (to - from) * k as f32 / 8.0;
                self.frame(vec![Event::PointerMoved(at)]);
            }
            self.button(to, false);
            self.time += 1.0;
        }

        /// The texts of the last frame that hold `part`, with their places.
        fn texts(&self, part: &str) -> Vec<(String, Rect)> {
            self.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(part) => {
                        Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect()
        }
    }

    /// Z1: the picture of the whole band is the same with and without the bins; after a zoom and back it is too.
    #[test]
    fn the_whole_band_is_drawn_from_the_columns_alone() {
        for rate in [96_000.0, 192_000.0, 384_000.0] {
            let (mut with, mut without) = (BandPicture::default(), BandPicture::default());
            let mut rng = Rng::from_seed(84);
            for _ in 0..12 {
                let n = (rate / 96_000.0) as usize * 16_384;
                let db: Vec<f32> = (0..n)
                    .map(|_| (-90.0 + 6.0 * rng.normal()) as f32)
                    .collect();
                for (pic, bins) in [(&mut with, true), (&mut without, false)] {
                    pic.push(row(rate, CENTER, |j| db[j], bins), geometry(rate, 2048));
                }
            }
            let style = Bench::empty("whole").app.wf_style();
            let near = view(1000.0, 3000.0);
            with.rgba_piece(with.piece(near, None), 40.0, &style);
            let (a, b) = (with.rgba(40.0, &style), without.rgba(40.0, &style));
            assert!(a.0 > 1900 && a == b, "{rate}");
            assert!(with.fine.bins() > 0 && without.fine.bins() == 0);
        }
    }

    /// Z7: right after a zoom every row of the last minute has every bin, and the columns of a wider view have the strongest of theirs.
    #[test]
    fn every_kept_row_has_the_full_detail_right_after_a_zoom() {
        let style = Bench::empty("past").app.wf_style();
        for rate in [96_000.0, 384_000.0] {
            let mut pic = BandPicture::default();
            // more rows than are kept, so that the ring goes round
            let count = KEEP_ROWS + 37;
            // in each row two signals 41 Hz apart, at places that wander
            let at = |k: usize| bin_at(rate, 2000.0) + k % 60;
            for k in 0..count {
                let hot = |j: usize| {
                    if j == at(k) || j == at(k) + 7 {
                        -20.0
                    } else {
                        -110.0
                    }
                };
                pic.push(row(rate, CENTER, hot, true), geometry(rate, 2048));
            }
            for (view, pool) in [
                (view(1500.0, 3500.0), 1usize),
                (view(-10_000.0, 10_000.0), 2),
            ] {
                let piece = pic.piece(view, None);
                assert_eq!(piece.pool, pool);
                let (w, h, rgba) = pic.rgba_piece(piece, 40.0, &style);
                assert_eq!((w, h), (piece.cols, KEEP_ROWS));
                for age in 0..KEEP_ROWS {
                    let line = &rgba[age * w * 4..(age + 1) * w * 4];
                    let bright: Vec<usize> = (0..w)
                        .filter(|c| line[c * 4..c * 4 + 4] != line[..4])
                        .collect();
                    let hot = at(count - 1 - age);
                    let want = [hot, hot + 7].map(|j| j / pool - piece.first);
                    assert_eq!(bright, want, "{rate} {view:?} row {age}");
                }
                // the bin stands where its frequency is
                let (u0, u1) = pic.part(piece, view);
                let col = (at(count - 1) / pool - piece.first) as f64 + 0.5;
                let frac = (col / w as f64 - f64::from(u0)) / f64::from(u1 - u0);
                let hz = view.lo + frac * view.width();
                let is = at(count - 1) as f64 * 96_000.0 / 16_384.0 - rate / 2.0;
                assert!((hz - is).abs() < 5.9 * pool as f64, "{hz} {is}");
            }
        }
    }

    /// A row that waited too long for the window has no bins any more: a zoomed view shows it from its columns, the others in full.
    #[test]
    fn a_row_without_bins_is_shown_from_its_columns() {
        let rate = 96_000.0;
        let style = Bench::empty("stretched").app.wf_style();
        let hot = bin_at(rate, 2000.0) / 8 * 8;
        let level = |j: usize| if j == hot { -20.0 } else { -110.0 };
        let mut pic = BandPicture::default();
        for with in [true, false, true] {
            pic.push(row(rate, CENTER, level, with), geometry(rate, 2048));
        }
        let piece = pic.piece(view(1500.0, 3500.0), None);
        let (w, _, rgba) = pic.rgba_piece(piece, 40.0, &style);
        for (age, wide) in [(0, 1), (1, 8), (2, 1)] {
            let ground = &rgba[age * w * 4..][..4];
            let bright: Vec<usize> = (0..w)
                .filter(|c| &rgba[(age * w + c) * 4..][..4] != ground)
                .collect();
            let from = hot - piece.first;
            assert_eq!(bright, (from..from + wide).collect::<Vec<_>>(), "{age}");
        }
        // a picture without any bins can be zoomed too
        let mut old = BandPicture::default();
        old.push(row(rate, CENTER, level, false), geometry(rate, 2048));
        let piece = old.piece(view(1500.0, 3500.0), None);
        let (w, h, rgba) = old.rgba_piece(piece, 40.0, &style);
        assert!(w > 40 && rgba.len() == w * h * 4);
    }

    /// Z3: the kept rows are one block of 600 rows of a byte a bin; a new stream, Clear and leaving the mode give it back.
    #[test]
    fn the_memory_of_the_bins_is_bounded_and_given_back() {
        let mut b = Bench::empty("memory");
        for (rate, most) in [(384_000.0, 65_536 * 600), (96_000.0, 16_384 * 600)] {
            b.rows(rate, CENTER, 5);
            assert_eq!(b.ui().picture.fine.bytes(), most);
        }
        // a Clear: "Undo" gives everything back, and after its time the memory goes
        let v = view(1000.0, 3000.0);
        b.ui().show(v);
        b.app.clear_text();
        assert_eq!(b.ui().picture.fine.bytes(), 0);
        assert_eq!(b.ui().wf.zoom, Some(v), "for the next stream");
        b.app.drop_old_undo();
        b.app.undo_clear_text();
        assert_eq!(b.ui().picture.fine.bytes(), 16_384 * 600);
        assert_eq!((b.ui().picture.len(), b.ui().wf.zoom), (10, Some(v)));
        b.app.clear_text();
        b.app.clear_undo.as_mut().unwrap().1 -= std::time::Duration::from_secs(11);
        b.app.drop_old_undo();
        assert!(b.app.band_cleared.is_none());
    }

    /// The piece that is drawn serves small moves; its columns stand on one grid; it always fits in a texture.
    #[test]
    fn a_piece_has_room_for_a_move_and_fits_in_a_texture() {
        let mut pic = BandPicture::default();
        pic.push(
            row(384_000.0, CENTER, |_| -90.0, true),
            geometry(384_000.0, 2048),
        );
        let limits = pic.limits().unwrap();
        for width in [
            1000.0, 2000.0, 9000.0, 10_400.0, 40_000.0, 200_000.0, 368_000.0,
        ] {
            let view = limits.around(30_000.0, width);
            let p = pic.piece(view, None);
            assert!(
                p.cols <= ROW_MAX_COLUMNS && p.pool.is_power_of_two(),
                "{p:?}"
            );
            let (u0, u1) = pic.part(p, view);
            assert!(u0 >= 0.0 && u1 <= 1.0 && u1 > u0, "{width}: {u0} {u1}");
            let near = limits.pan(view, 0.02 * width);
            assert_eq!(pic.piece(near, Some(p)), p, "{width}");
            let closer = limits.zoom(view, 0.0, 4.0);
            let new = pic.piece(closer, Some(p));
            assert_eq!(new.pool, Piece::of(pic.bins_of(closer), 65_536).pool);
        }
    }

    /// Z4: at every step of the wheel, of a pinch and of the keys the frequency under the pointer (or of what is heard) stays within a point; the limits hold.
    #[test]
    fn a_zoom_keeps_the_frequency_under_the_pointer() {
        for rate in [96_000.0, 384_000.0] {
            let mut b = Bench::empty("wheel");
            b.rows(rate, CENTER, 2);
            b.frame(vec![]);
            let limits = b.app.band_ui.limits();
            let mut rng = Rng::from_seed(84);
            let (mut free, mut narrowest, mut whole) = (0, 0, 0);
            for i in 0..1500 {
                let x = rng.range(1.0, 999.0) as f32;
                let at = pos2(x, rng.range(20.0, 310.0) as f32);
                let before = b.view();
                let hz = before.lo + f64::from(x) / 1000.0 * before.width();
                // runs of steps in one direction, so that both ends are reached
                let sign = if (i / 40) % 2 == 0 { 1.0 } else { -1.0 };
                let step = sign * rng.range(3.0, 160.0) as f32;
                if i % 3 == 0 {
                    let times = 1.0 + step / 400.0;
                    b.frame(vec![Event::PointerMoved(at), Event::Zoom(times)]);
                } else {
                    b.wheel(at, vec2(0.0, step), CTRL);
                }
                let v = b.view();
                assert!(v.lo >= limits.lo - 1e-6 && v.hi <= limits.hi + 1e-6);
                assert!(v.width() >= BAND_MIN_HZ - 1e-6);
                let at_limit = v.lo <= limits.lo + 1e-6 || v.hi >= limits.hi - 1e-6;
                narrowest += u32::from(v.width() < BAND_MIN_HZ + 1e-6);
                whole += u32::from(b.app.band_ui.wf.zoom.is_none());
                if !at_limit {
                    free += 1;
                    let moved = f64::from(v.frac_of(hz)) * 1000.0 - f64::from(x);
                    assert!(moved.abs() <= 1.0, "{rate} step {i}: {moved} points");
                }
            }
            assert!(
                free > 700 && narrowest > 20 && whole > 20,
                "{free} {narrowest} {whole}"
            );
        }
    }

    /// Z4 and point 8: a drag takes the picture along by as much as the pointer moves, keeps the width, stops at the edges and listens to nothing.
    #[test]
    fn a_drag_moves_the_view_and_listens_to_nothing() {
        let mut b = Bench::new("drag");
        let mut rng = Rng::from_seed(85);
        for i in 0..200 {
            let limits = b.app.band_ui.limits();
            let width = [1000.0, 2000.0, 10_000.0, 40_000.0][i % 4];
            let before = limits.around(rng.range(-40_000.0, 40_000.0), width);
            b.ui().show(before);
            let mut place = || rng.range(30.0, 970.0) as f32;
            let (from, mut to) = (pos2(place(), 100.0), pos2(place(), 150.0));
            to.x += if (to.x - from.x).abs() < 20.0 {
                20.0
            } else {
                0.0
            };
            b.drag(from, to);
            let v = b.view();
            assert!((v.width() - before.width()).abs() < 1e-6);
            let per_pt = before.width() / 1000.0;
            let want = limits.pan(before, f64::from(from.x - to.x) * per_pt);
            assert!(
                (v.lo - want.lo).abs() <= per_pt,
                "{before:?} {v:?} {want:?}"
            );
            assert_eq!((b.ui().asked, b.ui().selected), (None, None));
        }
        // the whole band has nowhere to go
        b.ui().wf.zoom = None;
        b.drag(pos2(300.0, 100.0), pos2(600.0, 100.0));
        assert_eq!((b.ui().wf.zoom, b.ui().asked), (None, None));
    }

    /// Z5: 4 × 1000 clicks at random views. On empty ground what is heard is what is under the pointer to a hertz; a click on a signal picks that signal. No
    /// click moves the view.
    #[test]
    fn a_click_hears_what_is_under_the_pointer() {
        let mut b = Bench::new("clicks");
        let signals = [
            -31_000.0, -17_500.0, -4000.0, 6500.0, 6700.0, 14_000.0, 27_000.0,
        ];
        b.ui().tracks = (1u32..).zip(signals).map(|(i, hz)| track(i, hz)).collect();
        let limits = b.app.band_ui.limits();
        let mut rng = Rng::from_seed(86);
        for width in [limits.whole().width(), 10_000.0, 2000.0, 1000.0] {
            let per_pt = width / 1000.0;
            let reach = pick_reach_hz(per_pt);
            assert!((PICK_LEAST_HZ..=PICK_HZ).contains(&reach));
            let (mut empty, mut on) = (0, 0);
            while empty < 1000 {
                let near = signals[rng.range(0.0, 7.0) as usize];
                let middle = if rng.range(0.0, 1.0) < 0.5 {
                    near + rng.range(-0.5, 0.5) * width
                } else {
                    rng.range(limits.lo, limits.hi)
                };
                let view = limits.around(middle, width);
                b.ui().show(view);
                let x = rng.range(1.0, 999.0) as f32;
                let hz = view.lo + f64::from(x) / 1000.0 * width;
                let (id, away) = (1u32..)
                    .zip(signals)
                    .map(|(i, s)| (i, (s - hz).abs()))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap();
                if (away - reach).abs() < 0.01 * per_pt {
                    continue; // on the very edge
                }
                b.ui().asked = None;
                b.click(pos2(x, 200.0));
                let heard = b.ui().asked.expect("something is heard");
                if away > reach {
                    empty += 1;
                    assert!((heard - hz).abs() < 1.0, "{width}: {heard} {hz}");
                    assert_eq!(b.ui().selected, None);
                } else {
                    on += 1;
                    assert_eq!(b.ui().selected, Some(id), "{width}: {hz}");
                    assert_eq!(heard, signals[id as usize - 1]);
                }
                assert_eq!(b.view(), view);
            }
            // and a click on each of the signals
            for (id, hz) in (1u32..).zip(signals) {
                let view = limits.around(hz + 0.2 * width, width);
                b.ui().show(view);
                b.click(pos2(view.frac_of(hz) * 1000.0, 200.0));
                assert_eq!(b.ui().selected, Some(id), "{width}");
                on += 1;
            }
            println!("Z5: {width:.0} Hz: {empty} on empty ground, {on} on a signal");
        }
    }

    /// The keys change the view of the band, not that of the ordinary waterfall; + and − go about what is heard; the buttons do the same.
    #[test]
    fn the_keys_and_the_buttons_change_the_view() {
        let mut b = Bench::new("keys");
        let ordinary = b.app.wf_view.zoom;
        b.ui().listening = Some(5000.0);
        let whole = b.view();
        let frac = whole.frac_of(5000.0);
        b.press(Key::ArrowUp, CTRL);
        b.press(Key::ArrowUp, CTRL);
        let v = b.view();
        assert!((v.width() - whole.width() / 2.25).abs() < 1.0, "{v:?}");
        assert!((v.frac_of(5000.0) - frac).abs() < 1e-3);
        b.press(Key::ArrowDown, CTRL);
        assert!((b.view().width() - whole.width() / 1.5).abs() < 1.0);
        let lo = b.view().lo;
        b.press(Key::ArrowRight, CTRL);
        assert!(b.view().lo > lo);
        b.press(Key::ArrowLeft, CTRL);
        assert!((b.view().lo - lo).abs() < 1e-6);
        b.press(Key::Home, CTRL);
        assert_eq!(b.ui().wf.zoom, None);
        for _ in 0..20 {
            b.press(Key::ArrowUp, CTRL);
        }
        assert!((b.view().width() - BAND_MIN_HZ).abs() < 1e-6);
        assert_eq!(b.app.wf_view.zoom, ordinary);
        // the buttons under the picture
        let place = |b: &Bench, text: &str| {
            let found = b.texts(text).into_iter().find(|t| t.0 == text);
            found.expect("the button").1.center()
        };
        let narrow = b.view();
        b.click(place(&b, "+"));
        assert_eq!(b.view(), narrow, "+ is out");
        b.click(place(&b, "−"));
        assert!((b.view().width() - 1.5 * BAND_MIN_HZ).abs() < 1e-6);
        b.frame(vec![]);
        b.click(place(&b, "+"));
        assert!((b.view().width() - BAND_MIN_HZ).abs() < 1e-6);
        b.click(place(&b, txt().wf_span_full));
        assert_eq!(b.ui().wf.zoom, None);
        assert_eq!((b.ui().asked, b.ui().selected), (None, None));
        // a picture that is not seen is not changed
        b.press(Key::ArrowUp, CTRL);
        let zoomed = b.ui().wf.zoom;
        assert!(zoomed.is_some());
        b.app
            .set_window_mode(&b.ctx.clone(), crate::compact::WindowMode::Compact);
        b.ui().stopped = false;
        for key in [Key::ArrowUp, Key::ArrowLeft, Key::Home] {
            b.press(key, CTRL);
            b.press(key, CTRL);
        }
        assert_eq!(b.ui().wf.zoom, zoomed);
    }

    /// Without a picture nothing can be zoomed and nothing falls over.
    #[test]
    fn without_a_picture_there_is_nothing_to_zoom() {
        let mut b = Bench::empty("none");
        b.frame(vec![]);
        b.press(Key::ArrowUp, CTRL);
        b.press(Key::ArrowRight, CTRL);
        b.wheel(pos2(500.0, 100.0), vec2(0.0, 100.0), CTRL);
        b.click(pos2(500.0, 100.0));
        b.drag(pos2(500.0, 100.0), pos2(300.0, 100.0));
        assert_eq!((b.ui().wf.zoom, b.ui().asked), (None, None));
        assert!(b.texts("kHz").is_empty());
    }

    /// Point 6: what is heard from elsewhere (the table, a key, a spot) brings the view to a tenth of the width from its edge; a click in the picture and a
    /// station that is seen move nothing; moved away by hand it stays away.
    #[test]
    fn the_view_goes_to_what_is_heard() {
        let mut b = Bench::new("follow");
        let v = view(10_000.0, 12_000.0);
        b.ui().show(v);
        b.ui().hears(Some(10_050.0));
        assert_eq!(b.view(), v);
        b.ui().hears(Some(13_000.0));
        assert_eq!(b.view(), view(11_200.0, 13_200.0));
        b.ui().hears(Some(5000.0));
        assert_eq!(b.view(), view(4800.0, 6800.0));
        b.ui().show(v);
        b.ui().hears(Some(5000.0));
        assert_eq!(b.view(), v, "the same station: it was moved away by hand");
        // a click, and the view is moved on before the thread answers
        b.click(pos2(500.0, 200.0));
        let asked = b.ui().asked.unwrap();
        b.ui().show(view(20_000.0, 22_000.0));
        b.ui().hears(Some(5000.0));
        b.ui().hears(Some(asked));
        assert_eq!(b.view(), view(20_000.0, 22_000.0));
        assert_eq!(b.ui().asked, None);
        b.ui().hears(None);
        assert_eq!(b.view(), view(20_000.0, 22_000.0));
        // a click in the table, also on what is heard already
        b.ui().tracks = vec![track(1, -30_000.0)];
        b.ui().listening = Some(-30_000.0);
        b.run(vec![], Modifiers::NONE, CwApp::band_table_ui);
        b.run(vec![], Modifiers::NONE, CwApp::band_table_ui);
        let at = b.texts("7018")[0].1.center();
        for pressed in [true, false] {
            let button = Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let events = vec![Event::PointerMoved(at), button];
            b.run(events, Modifiers::NONE, CwApp::band_table_ui);
        }
        assert_eq!(b.view(), view(-30_200.0, -28_200.0));
        // the whole band stays the whole band
        b.ui().wf.zoom = None;
        b.ui().hears(Some(30_000.0));
        assert_eq!(b.ui().wf.zoom, None);
    }

    /// The station that is heard drifts by itself: the view goes with it from the last tenth on, after a click at the edge only when it leaves the picture;
    /// what is not heard, a view that was moved away and a new row take nothing along.
    #[test]
    fn the_view_goes_with_a_station_that_drifts() {
        let mut b = Bench::new("drift");
        let to = |b: &mut Bench, hz: f64| {
            b.ui().tracks[0].bb_hz = hz;
            let now = b.time;
            b.ui().go_with_the_station(now);
            b.view()
        };
        b.ui().tracks = vec![track(1, 11_600.0)];
        let v = view(10_000.0, 12_000.0);
        b.ui().show(v);
        assert_eq!(to(&mut b, 11_850.0), v, "nothing is heard");
        to(&mut b, 11_600.0);
        b.ui().hears(Some(11_700.0));
        assert_eq!(to(&mut b, 11_600.0), v);
        assert_eq!(to(&mut b, 11_790.0), v);
        assert_eq!(to(&mut b, 11_850.0), view(10_050.0, 12_050.0));
        assert_eq!(to(&mut b, 11_780.0), view(10_050.0, 12_050.0), "not back");
        assert_eq!(b.ui().listening, Some(11_700.0));
        // moved away by hand
        b.ui().show(view(-20_000.0, -18_000.0));
        assert_eq!(to(&mut b, 11_850.0), view(-20_000.0, -18_000.0));
        // a click on it near the edge
        b.ui().show(v);
        b.click(pos2(v.frac_of(11_850.0) * 1000.0, 200.0));
        let asked = b.ui().asked;
        assert_eq!(asked, Some(11_850.0));
        b.ui().hears(asked);
        assert_eq!(to(&mut b, 11_850.0), v);
        assert_eq!(to(&mut b, 11_700.0), v);
        assert_eq!(to(&mut b, 11_990.0), v);
        assert_eq!(to(&mut b, 12_010.0), view(10_210.0, 12_210.0));
        // the whole band stays the whole band
        b.ui().wf.zoom = None;
        to(&mut b, 11_900.0);
        assert_eq!(b.ui().wf.zoom, None);
    }

    /// While a button is held on the picture and a second after the last movement over it the view does not go with the station; one that left it is
    /// followed at the release or at once.
    #[test]
    fn the_view_waits_for_the_pointer() {
        let v = view(10_000.0, 12_000.0);
        let start = |name: &str, hz: f64| {
            let mut b = Bench::new(name);
            b.ui().tracks = vec![track(1, hz)];
            b.ui().hears(Some(hz));
            b.ui().show(v);
            let now = b.time;
            b.ui().go_with_the_station(now);
            b
        };
        let to = |b: &mut Bench, hz: f64, after: f64| {
            b.ui().tracks[0].bb_hz = hz;
            b.time += after;
            b.frame(vec![]);
            let now = b.time;
            b.ui().go_with_the_station(now);
            b.view()
        };
        let at = pos2(500.0, 200.0);
        // rest
        let mut b = start("rest", 11_700.0);
        b.frame(vec![Event::PointerMoved(at)]);
        assert_eq!(to(&mut b, 11_850.0, 0.5), v);
        assert_eq!(to(&mut b, 11_850.0, 0.6), view(10_050.0, 12_050.0));
        // it leaves the picture during a rest
        let mut b = start("rest-out", 11_900.0);
        b.frame(vec![Event::PointerMoved(at)]);
        assert_eq!(to(&mut b, 12_010.0, 0.1), view(10_210.0, 12_210.0));
        // a wheel is a movement too
        let mut b = start("rest-wheel", 11_790.0);
        b.frame(vec![Event::PointerMoved(at)]);
        b.time += 5.0;
        b.wheel(at, vec2(-10.0, 0.0), Modifiers::NONE);
        let moved = b.view();
        assert!(moved.lo > v.lo && moved.hi < 12_100.0, "{moved:?}");
        let edge = moved.hi - 50.0;
        assert_eq!(to(&mut b, edge, 0.3), moved);
        assert!(to(&mut b, edge, 0.9).hi > moved.hi);
        // held for long, and gone meanwhile
        let mut b = start("held", 11_900.0);
        b.button(at, true);
        assert_eq!(to(&mut b, 11_990.0, 10.0), v);
        assert_eq!(to(&mut b, 12_050.0, 18.0), v);
        b.button(at, false);
        assert_eq!(to(&mut b, 12_050.0, 0.0), view(10_250.0, 12_250.0));
        // moved away while it was held
        let mut b = start("away", 11_700.0);
        b.button(at, true);
        b.frame(vec![Event::PointerMoved(pos2(100.0, 200.0))]);
        b.frame(vec![Event::PointerMoved(pos2(950.0, 200.0))]);
        let away = b.view();
        assert!(away.hi < 11_700.0, "{away:?}");
        assert_eq!(to(&mut b, 11_850.0, 3.0), away);
        b.button(pos2(950.0, 200.0), false);
        assert_eq!(to(&mut b, 11_860.0, 3.0), away);
        assert_eq!(to(&mut b, 11_870.0, 3.0), away);
    }

    /// Stop, Clear and Start: the next stream is seen where the last one was, when it has these frequencies.
    #[test]
    fn the_next_stream_keeps_the_view() {
        let v = view(10_000.0, 12_000.0);
        for (center, rate, want) in [
            (CENTER, 96_000.0, Some(v)),
            (CENTER, 384_000.0, Some(v)),
            (CENTER + 2_000.0, 96_000.0, Some(view(8_000.0, 10_000.0))),
            (CENTER + 7_000_000.0, 96_000.0, None),
        ] {
            let mut b = Bench::new("next");
            b.ui().show(v);
            let mut next = b.ui().next();
            next.stopped = true; // (so that it is on the screen)
            *b.ui() = next;
            for _ in 0..3 {
                b.frame(vec![]); // before the first row
            }
            assert_eq!(b.ui().wf.zoom, Some(v));
            b.rows(rate, center, 2);
            b.frame(vec![]);
            assert_eq!(b.ui().wf.zoom, want, "{center} {rate}");
        }
    }

    /// A click in the picture that picks a signal brings its row in the table in sight, once and only when it is not; the focus stays.
    #[test]
    fn a_click_in_the_picture_shows_the_row_in_the_table() {
        for zoomed in [false, true] {
            let mut b = Bench::new("row");
            b.ui().tracks = (0..60)
                .map(|i| track(i, -30_000.0 + 1000.0 * f64::from(i)))
                .collect();
            let table = |b: &mut Bench| {
                for _ in 0..40 {
                    b.run(vec![], Modifiers::NONE, CwApp::band_table_ui);
                }
            };
            let khz = |id: u32| {
                let comma = crate::strings::lang().decimal_comma();
                let hz = CENTER - 30_000.0 + 1000.0 * f64::from(id);
                crate::sdr::dial_text(hz, comma)
            };
            let seen = |b: &Bench, id: u32| {
                b.texts(&khz(id))
                    .iter()
                    .any(|t| t.1.top() >= 0.0 && t.1.bottom() <= WINDOW.y)
            };
            let click = |b: &mut Bench, id: u32| {
                let hz = -30_000.0 + 1000.0 * f64::from(id);
                if zoomed {
                    b.ui().show(view(hz - 700.0, hz + 1300.0));
                }
                b.frame(vec![]);
                let v = b.view();
                b.click(pos2(v.frac_of(hz) * 1000.0, 200.0));
                assert_eq!(b.ui().selected, Some(id));
            };
            table(&mut b);
            assert!(seen(&b, 2) && !seen(&b, 50));
            let focus = egui::Id::unique("elsewhere");
            b.ctx.memory_mut(|m| m.request_focus(focus));
            click(&mut b, 50);
            assert_eq!(b.ui().row_wanted, Some(50));
            table(&mut b);
            assert!(seen(&b, 50) && !seen(&b, 2) && !seen(&b, 55), "{zoomed}");
            assert_eq!(b.ui().row_wanted, None);
            // one that is seen already moves nothing
            let was = b.texts(&khz(50));
            click(&mut b, 47);
            table(&mut b);
            assert_eq!(b.texts(&khz(50)), was);
            // a signal that has no row
            b.ui().row_wanted = Some(99);
            table(&mut b);
            assert_eq!((b.texts(&khz(50)), b.ui().row_wanted), (was, None));
        }
    }

    /// T44.36: only the rows in sight are drawn, so a picked signal far from them is reached by its number: below the visible part and
    /// above it.
    #[test]
    fn a_picked_row_that_is_not_drawn_is_brought_in_sight() {
        let mut b = Bench::new("row-far");
        let hz = |id: u32| -30_000.0 + 100.0 * f64::from(id);
        b.ui().tracks = (0..512).map(|i| track(i, hz(i))).collect();
        let table = |b: &mut Bench| {
            for _ in 0..80 {
                b.run(vec![], Modifiers::NONE, CwApp::band_table_ui);
            }
        };
        let seen = |b: &Bench, id: u32| {
            let comma = crate::strings::lang().decimal_comma();
            b.texts(&crate::sdr::dial_text(CENTER + hz(id), comma))
                .iter()
                .any(|t| t.1.top() >= 0.0 && t.1.bottom() <= WINDOW.y)
        };
        let click = |b: &mut Bench, id: u32| {
            b.ui().show(view(hz(id) - 700.0, hz(id) + 1300.0));
            b.frame(vec![]);
            let v = b.view();
            b.click(pos2(v.frac_of(hz(id)) * 1000.0, 200.0));
            assert_eq!(b.ui().selected, Some(id));
        };
        table(&mut b);
        assert!(seen(&b, 2) && !seen(&b, 400));
        // T44.45: with a whole row between it and the edge, not in the dimmed line
        let clear = |b: &Bench, id: u32| {
            let comma = crate::strings::lang().decimal_comma();
            let at = b.texts(&crate::sdr::dial_text(CENTER + hz(id), comma))[0].1;
            at.top() >= at.height() && at.bottom() + at.height() <= WINDOW.y
        };
        for id in [400, 100] {
            click(&mut b, id);
            table(&mut b);
            assert!(seen(&b, id) && clear(&b, id), "row {id}");
            assert_eq!(b.ui().row_wanted, None);
        }
    }

    /// At the limit a button is grey, keeps the focus and does nothing: one press more does not go the other way (as in the ordinary waterfall).
    #[test]
    fn a_button_at_the_limit_keeps_the_focus() {
        let mut b = Bench::new("focus");
        b.ui().show(view(10_000.0, 11_200.0));
        b.frame(vec![]);
        let [minus, plus] = b.ui().wf.buttons.unwrap();
        b.ctx.memory_mut(|m| m.request_focus(plus));
        for _ in 0..3 {
            b.press(Key::Enter, Modifiers::NONE);
            assert!((b.view().width() - BAND_MIN_HZ).abs() < 1e-6);
            assert_eq!(b.ctx.memory(|m| m.focused()), Some(plus));
        }
        b.ctx.memory_mut(|m| m.request_focus(minus));
        for _ in 0..14 {
            b.press(Key::Enter, Modifiers::NONE);
        }
        assert_eq!(b.ui().wf.zoom, None);
        assert_eq!(b.ctx.memory(|m| m.focused()), Some(minus));
    }

    /// Point 7: on a new centre the view keeps its radio frequencies while they are in the stream; else the whole band is seen.
    #[test]
    fn a_new_centre_keeps_the_radio_frequencies() {
        let mut b = Bench::new("centre");
        b.ui().show(view(10_000.0, 12_000.0));
        b.rows(96_000.0, CENTER + 12_000.0, 1);
        assert_eq!(b.view(), view(-2000.0, 0.0));
        b.rows(96_000.0, CENTER + 12_000.0, 3);
        assert_eq!(b.view(), view(-2000.0, 0.0));
        b.rows(96_000.0, CENTER - 60_000.0, 1);
        assert_eq!(b.ui().wf.zoom, None);
        // also when nothing of the picture is left between the two
        b.ui().show(view(10_000.0, 12_000.0));
        b.rows(384_000.0, CENTER - 60_000.0, 1);
        assert_eq!(b.view(), view(10_000.0, 12_000.0));
    }

    /// The station that is heard has one sign at the edge beyond which it is: a hand and the way back over it, a click goes there and tunes nothing.
    #[test]
    fn the_sign_at_the_edge_goes_back_to_what_is_heard() {
        let mut b = Bench::new("sign");
        b.ui().listening = Some(5000.0);
        for (lo, arrow) in [(10_000.0, "←"), (-10_000.0, "→")] {
            b.ui().show(view(lo, lo + 2000.0));
            b.frame(vec![]);
            let signs = b.texts(arrow);
            assert_eq!(signs.len(), 1, "{signs:?}");
            let want = format!("{arrow} {} kHz", band_khz(CENTER + 5000.0));
            assert_eq!(signs[0].0, want);
            let at = signs[0].1.center();
            b.frame(vec![Event::PointerMoved(at)]);
            for _ in 0..3 {
                b.time += 1.0;
                b.frame(vec![]);
            }
            assert_eq!(b.cursor, egui::CursorIcon::PointingHand);
            let back = fill(txt().band_back_to, &[&band_khz(CENTER + 5000.0)]);
            assert_eq!(b.texts(&back).len(), 1);
            b.click(at);
            assert_eq!(b.view(), view(4000.0, 6000.0));
            assert_eq!((b.ui().asked, b.ui().selected), (None, None));
            b.frame(vec![]);
            assert!(b.texts(arrow).is_empty(), "it is seen");
        }
    }

    /// One tooltip at a time, with the frequency under the pointer, none over the buttons; how to zoom goes away after some seconds.
    #[test]
    fn the_tooltip_says_the_frequency_under_the_pointer() {
        let mut b = Bench::new("tip");
        b.ui().show(view(10_000.0, 12_000.0));
        let tip = txt().wf_view_tip;
        b.frame(vec![Event::PointerMoved(pos2(250.0, 150.0))]);
        for _ in 0..3 {
            b.time += 0.7;
            b.frame(vec![]);
        }
        let comma = crate::strings::lang().decimal_comma();
        let hz = crate::sdr::dial_text(CENTER + 10_500.0, comma);
        let found = b.texts(&hz);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].0.contains(tip));
        for _ in 0..6 {
            b.time += 1.0;
            b.frame(vec![]);
        }
        assert_eq!(b.texts(&hz).len(), 1);
        assert!(b.texts(tip).is_empty());
        b.frame(vec![Event::PointerMoved(pos2(600.0, WINDOW.y - 10.0))]);
        for _ in 0..3 {
            b.time += 1.0;
            b.frame(vec![]);
        }
        assert!(b.texts(&hz).is_empty());
    }

    /// The labels of the axis in a zoomed view are whole, tell neighbours apart and do not meet; the row under the picture says what is seen.
    #[test]
    fn the_axis_and_the_range_say_what_is_seen() {
        let mut b = Bench::new("axis");
        for width in [1000.0, 1500.0, 2000.0, 5000.0, 10_000.0, 40_000.0] {
            for lo in [-31_234.5, 0.0, 777.7] {
                b.ui().show(view(lo, lo + width));
                b.frame(vec![]);
                b.frame(vec![]);
                let labels: Vec<(String, Rect)> = b
                    .texts("")
                    .into_iter()
                    .filter(|t| t.1.bottom() < AXIS_H)
                    .collect();
                assert!(labels.len() >= 3, "{width}: {labels:?}");
                for (i, (text, at)) in labels.iter().enumerate() {
                    assert!(at.left() >= 0.0 && at.right() <= WINDOW.x, "{text} {at}");
                    let khz: f64 = text.replace(',', ".").parse().unwrap();
                    let bb = khz * 1000.0 - CENTER;
                    let x = (bb - lo) / width * 1000.0;
                    let off = f64::from(at.left()) - x;
                    assert!((0.0..6.0).contains(&off), "{width} {text}: {off}");
                    for (other, there) in &labels[i + 1..] {
                        assert!(text != other && !at.intersects(*there), "{labels:?}");
                    }
                }
                let d = range_decimals(width);
                let from = crate::iq_file::local(&khz_fixed(CENTER + lo, d));
                let range = b.texts(&format!("{from}–"));
                assert_eq!(range.len(), 1, "{from}: {range:?}");
                assert!(range[0].1.top() > WINDOW.y - BAR_H);
            }
        }
        b.ui().wf.zoom = None;
        b.frame(vec![]);
        assert!(b.texts("–").is_empty(), "the whole band says nothing");
    }

    /// The reach of a click: 250 Hz over the whole band as before, 24 points nearer by, never less than 30 Hz.
    #[test]
    fn the_reach_of_a_click_goes_with_the_view() {
        assert_eq!(pick_reach_hz(92.0), 250.0);
        assert!((pick_reach_hz(2.0) - 48.0).abs() < 1e-9);
        assert_eq!(pick_reach_hz(1.0), 30.0);
        assert_eq!(tick_text(7_030_100.0, 100.0).replace(',', "."), "7030.10");
    }

    /// Z3: what the rows of 384 kHz take of the memory of the process, and what is left of it when the band mode ends.
    /// `cargo test --release -p cw-app -- --ignored --nocapture the_memory_of_the_rows_of_the_band`
    #[test]
    #[ignore = "a measurement: prints the memory of the process (Linux)"]
    fn the_memory_of_the_rows_of_the_band() {
        let mb = || {
            let s = std::fs::read_to_string("/proc/self/status").unwrap();
            let line = s.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
            let kb = line.split_whitespace().nth(1).unwrap();
            kb.parse::<f64>().unwrap() / 1024.0
        };
        let rate = 384_000.0;
        let mut b = Bench::empty("rss");
        for bins in [false, true, false, true] {
            let start = mb();
            // the rows that wait for the window, as many as keep their bins, and the kept ones
            let mut waiting = Vec::new();
            for k in 0..KEEP_ROWS + 40 {
                let r = row(rate, CENTER, |j| -90.0 + ((j + k) % 7) as f32, bins);
                if k < KEEP_ROWS {
                    b.ui().picture.push(r, geometry(rate, 2048));
                } else {
                    waiting.push(r);
                }
            }
            let full = mb();
            drop(waiting);
            *b.ui() = BandUi::default();
            println!(
                "Z3: 384 kHz, bins {bins}: {:.1} MB more, after the end {:.1} MB",
                full - start,
                mb() - start
            );
        }
    }

    /// Z2: the time of a frame with the whole band (as before) and with a zoomed picture: still, with a new row, and while it is dragged; the picture with
    /// its bar alone, and the whole window with the six signals of the Demo.
    /// `cargo test --release -p cw-app -- --ignored --nocapture the_cost_of_a_frame_of_the_band`
    #[test]
    #[ignore = "a measurement: prints the time of a frame"]
    fn the_cost_of_a_frame_of_the_band() {
        type Draw = fn(&mut CwApp, &mut egui::Ui);
        let window: Draw = |app, ui| app.main_layout(ui, app.effective_decoder());
        let parts: [(&str, Draw, f32); 2] = [
            ("picture", CwApp::band_picture_ui, 100.0),
            ("window", window, 200.0),
        ];
        for rate in [96_000.0, 192_000.0, 384_000.0] {
            let n = (rate / 96_000.0) as usize * 16_384;
            let mut rng = Rng::from_seed(84);
            let noise: Vec<f32> = (0..n)
                .map(|_| (-90.0 + 5.0 * rng.normal()) as f32)
                .collect();
            let fresh =
                |k: usize, bins: bool| row(rate, CENTER, |j| noise[(j + 977 * k) % n], bins);
            for (part, draw, y) in parts {
                for (what, width) in [
                    ("today", 0.0),
                    ("whole", 0.0),
                    ("40 kHz", 40_000.0),
                    ("10 kHz", 10_000.0),
                    ("2 kHz", 2000.0),
                    ("1 kHz", 1000.0),
                ] {
                    let mut b = Bench::empty("cost");
                    if part == "window" {
                        b.size = vec2(1280.0, 800.0);
                    }
                    let signals = [-31_000.0, -17_500.0, -4000.0, 6500.0, 14_000.0, 27_000.0];
                    b.ui().tracks = (1u32..).zip(signals).map(|(i, hz)| track(i, hz)).collect();
                    // the picture before FUNC8.4 had no bins to take
                    let bins = what != "today";
                    for k in 0..KEEP_ROWS {
                        let r = fresh(k, bins);
                        b.ui().picture.push(r, geometry(rate, 2048));
                    }
                    if width > 0.0 {
                        let view = b.app.band_ui.limits().around(3000.0, width);
                        b.ui().show(view);
                    }
                    for _ in 0..5 {
                        b.run(vec![], Modifiers::NONE, draw);
                    }
                    let start = b.view();
                    let mut ms: [Vec<f64>; 3] = Default::default();
                    // dragged by 23 points a frame, there and back; a new row in every fifth frame (12 rows in 60 frames a second)
                    for (kind, ms) in ms.iter_mut().enumerate() {
                        if kind == 2 {
                            let press = Event::PointerButton {
                                pos: pos2(500.0, y),
                                button: PointerButton::Primary,
                                pressed: true,
                                modifiers: Modifiers::NONE,
                            };
                            let events = vec![Event::PointerMoved(pos2(500.0, y)), press];
                            b.run(events, Modifiers::NONE, draw);
                        }
                        for i in 0..100usize {
                            let new = kind == 1 || (kind == 2 && i % 5 == 0);
                            let new = new.then(|| fresh(i, bins));
                            let mut events = Vec::new();
                            if kind == 2 {
                                let there = (i as i32 % 40 - 20).abs() as f32;
                                events.push(Event::PointerMoved(pos2(40.0 + 23.0 * there, y)));
                            }
                            let t = std::time::Instant::now();
                            if let Some(r) = new {
                                b.ui().picture.push(r, geometry(rate, 2048));
                            }
                            b.run(events, Modifiers::NONE, draw);
                            ms.push(t.elapsed().as_secs_f64() * 1e3);
                        }
                    }
                    assert_eq!(b.view() != start, width > 0.0, "{part} {what}: the drag");
                    let mean = ms[2].iter().sum::<f64>() / ms[2].len() as f64;
                    let mid = ms.each_mut().map(|v| {
                        v.sort_by(f64::total_cmp);
                        v[v.len() / 2]
                    });
                    let most = ms[2][ms[2].len() - 1];
                    println!(
                        "Z2: {rate:.0} {part:<7} {what:<6} median: still {:.3} ms, new row {:.3} ms, dragged {:.3} ms (mean {mean:.3}, longest {most:.2})",
                        mid[0], mid[1], mid[2]
                    );
                }
            }
        }
    }
}
