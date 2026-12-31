//! The picture of a zoomed waterfall (FUNC8.3, SPEC §36): the columns of [`WfHistory`] once more, made of the finer spectrum of the piece that is seen.
//! The arithmetic, the kept sound and the spectrum are `cw_engine::zoom`; the page has the same picture in `web/waterfall-zoom.js`.

use crate::app::CwApp;
use crate::settings::ModeChoice;
use crate::strings::s as txt;
use crate::waterfall::{scale_of_active, unit_of, Style, WfHistory, ROWS};
use cw_engine::zoom::{self, Follower, Limits, Piece, View, Zoomer};

/// The noise in the window of the finer spectrum, twice as long as today's, lies so much lower, dB: the dark end of the scale goes down by it, the
/// loud end stays.
const QUIETER_DB: f32 = 3.01;
/// Column 0 of today's picture and the width of one, Hz.
const COARSE: (f64, f64) = (26.0 * 7.8125, 7.8125);

/// One column of the finer picture.
#[derive(Clone, Copy, Default, PartialEq)]
struct Made {
    /// The column of the history it belongs to; 0 for none.
    seq: u64,
    /// The number of its newest row, which tells the columns of two histories apart.
    no: u64,
    /// Made of the finer spectrum, or never to be (its sound is gone); else it stands in for it.
    done: bool,
}

/// The kept sound and the finer picture.
#[derive(Default)]
pub struct ZoomPicture {
    zoomer: Zoomer,
    /// The band under the picture has moved: the next row begins a new stream (an SDR whose dial was turned).
    pub moved: bool,
    piece: Option<Piece>,
    /// `ROWS` columns of `piece.cols` levels, dB; a column of the history stands at its number modulo `ROWS`.
    db: Vec<f32>,
    made: Vec<Made>,
    version: u64,
}

/// Levels on a grid of frequencies, stretched: the value at `hz`, or `None` outside.
fn between(db: &[f32], (first, step): (f64, f64), hz: f64) -> Option<f32> {
    let p = (hz - first) / step;
    if p < -0.5 || p > db.len() as f64 - 0.5 {
        return None;
    }
    let p = p.clamp(0.0, (db.len() - 1) as f64);
    let i = p.floor() as usize;
    let f = (p - i as f64) as f32;
    let next = db.get(i + 1).copied().unwrap_or(db[i]);
    Some(db[i] * (1.0 - f) + next * f)
}

/// The scale of a column of the finer picture: today's with the dark end lower by the noise.
fn finer(scale: (f32, f32)) -> (f32, f32) {
    (scale.0 - QUIETER_DB, scale.1 + QUIETER_DB)
}

impl ZoomPicture {
    /// Takes the sound that a row of the spectrum brought, whether or not the row is drawn; the number of the row.
    pub fn hear(&mut self, sound: &[f32]) -> u64 {
        let no = self.zoomer.sound.push(sound);
        if std::mem::take(&mut self.moved) {
            self.zoomer.sound.cut();
        }
        no
    }

    /// The levels of a column of the past from the kept sound (`cw_engine::zoom::Zoomer::plain`).
    pub fn plain(&mut self, no: u64, rows: u32, out: &mut [f32]) -> bool {
        self.zoomer.plain(no, rows, out)
    }

    /// Whether the sound of so many rows up to the row `no` is still kept.
    pub fn kept(&self, no: u64, rows: u32) -> bool {
        self.zoomer.sound.has_rows(no, rows)
    }

    /// Gives back what the columns of the past were made with.
    pub fn forget_plain(&mut self) {
        self.zoomer.forget_plain();
    }

    /// The piece that the picture shows, `None` when nobody is zoomed in.
    pub fn piece(&self) -> Option<Piece> {
        self.piece
    }

    /// The finer levels of the made column of the number `seq`.
    #[cfg(test)]
    pub(crate) fn made_column(&self, seq: u64) -> Option<&[f32]> {
        let at = (seq % ROWS as u64) as usize;
        let cols = self.piece?.cols as usize;
        let made = self.made.get(at)?;
        (made.seq == seq && made.done).then(|| &self.db[at * cols..(at + 1) * cols])
    }

    /// Changes with every column that is made.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Bytes of the kept sound.
    #[cfg(test)]
    fn sound_bytes(&self) -> usize {
        self.zoomer.sound.bytes()
    }

    /// Brings the finer picture of `view` up to the history, the newest columns first, until `enough` says so (asked after each column); without a view that
    /// needs one it is dropped. A column that is not made yet shows the picture that was there before. True while columns are missing.
    pub fn follow(
        &mut self,
        view: View,
        history: &WfHistory,
        (range_db, auto): (f32, bool),
        mut enough: impl FnMut() -> bool,
    ) -> bool {
        if !view.fine() {
            if self.piece.take().is_some() {
                self.zoomer.set(None);
                self.db = Vec::new();
                self.made = Vec::new();
                self.version += 1;
            }
            return false;
        }
        let old = match self.piece {
            Some(p) if p.serves(view) => None,
            before => {
                let piece = Piece::of(view);
                self.piece = Some(piece);
                self.zoomer.set(self.piece);
                let db = std::mem::replace(&mut self.db, vec![0.0; ROWS * piece.cols as usize]);
                let made = std::mem::replace(&mut self.made, vec![Made::default(); ROWS]);
                before.map(|p| (p, db, made))
            }
        };
        let Some(piece) = self.piece else {
            return false;
        };
        let cols = piece.cols as usize;
        let step = piece.step_hz();
        // first something to see in every column
        for age in 0..history.columns() {
            let Some(col) = history.column(age) else {
                break;
            };
            let at = (col.seq % ROWS as u64) as usize;
            if (self.made[at].seq, self.made[at].no) == (col.seq, col.no) {
                continue;
            }
            self.made[at] = Made {
                seq: col.seq,
                no: col.no,
                done: false,
            };
            self.version += 1;
            let before = old
                .as_ref()
                .filter(|(_, _, made)| (made[at].seq, made[at].no) == (col.seq, col.no));
            let (floor, peak, active) = col.levels;
            let scale = scale_of_active(floor, peak, active, range_db, auto);
            let (lo, span) = finer(scale);
            for (c, v) in self.db[at * cols..(at + 1) * cols].iter_mut().enumerate() {
                let hz = (f64::from(piece.first) + c as f64) * step;
                let kept = before.and_then(|(p, db, _)| {
                    let n = p.cols as usize;
                    between(
                        &db[at * n..(at + 1) * n],
                        (f64::from(p.first) * p.step_hz(), p.step_hz()),
                        hz,
                    )
                });
                *v = kept.unwrap_or_else(|| {
                    if !col.made {
                        return f32::NAN; // nothing to show yet: the ground
                    }
                    // today's level where it has the same colour on the finer scale
                    let db = between(col.db, COARSE, hz).unwrap_or(col.db[0]);
                    lo + (db - scale.0) / scale.1 * span
                });
            }
        }
        for age in 0..history.columns() {
            let Some(col) = history.column(age) else {
                break;
            };
            let at = (col.seq % ROWS as u64) as usize;
            if self.made[at].done {
                continue;
            }
            if enough() {
                return true;
            }
            self.zoomer
                .column(col.no, col.rows, &mut self.db[at * cols..(at + 1) * cols]);
            self.made[at].done = true;
            self.version += 1;
        }
        false
    }

    /// The columns with their scale, the newest first.
    fn rows<'a>(
        &'a self,
        history: &'a WfHistory,
        (range_db, auto): (f32, bool),
    ) -> impl Iterator<Item = (&'a [f32], (f32, f32))> + 'a {
        let cols = self.piece.map_or(0, |p| p.cols as usize);
        (0..history.columns()).map_while(move |age| {
            let col = history.column(age)?;
            let at = (col.seq % ROWS as u64) as usize;
            let (floor, peak, active) = col.levels;
            Some((
                self.db.get(at * cols..(at + 1) * cols)?,
                finer(scale_of_active(floor, peak, active, range_db, auto)),
            ))
        })
    }

    /// The picture as `(width, height, RGBA)`, as [`WfHistory::rgba`] or, `horizontal`, [`WfHistory::rgba_horizontal`], but of the finer columns.
    pub fn rgba(
        &self,
        history: &WfHistory,
        levels: (f32, bool),
        style: &Style,
        horizontal: bool,
    ) -> (usize, usize, Vec<u8>) {
        let cols = self.piece.map_or(0, |p| p.cols as usize);
        let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
        let mut out = ground.repeat(ROWS * cols);
        let cells = out.as_chunks_mut::<4>().0;
        for (age, (db, (lo, span))) in self.rows(history, levels).enumerate() {
            let colours = style.faded(age as f32 / ROWS as f32);
            // `level_index(unit_of(…))` for all the cells of a frame: what is no number or below the scale becomes 0
            let k = 255.0 / span;
            let colour = |v: f32| colours[(((v - lo) * k + 0.5) as usize).min(255)];
            if horizontal {
                let column = cells[ROWS - 1 - age..].iter_mut().step_by(ROWS);
                for (o, &v) in column.zip(db) {
                    if !v.is_nan() {
                        *o = colour(v);
                    }
                }
            } else {
                for (o, &v) in cells[age * cols..].iter_mut().zip(db) {
                    if !v.is_nan() {
                        *o = colour(v);
                    }
                }
            }
        }
        if horizontal {
            (ROWS, cols, out)
        } else {
            (cols, ROWS, out)
        }
    }

    /// The levels `0..=1` of the column `age` at `n` points between the parts `from` and `to` of the picture, as [`WfHistory::units_row`]; each point
    /// is the loudest level up to the next one, so that no thin trace falls between two.
    pub fn units_row(
        &self,
        history: &WfHistory,
        age: usize,
        levels: (f32, bool),
        n: usize,
        (from, to): (f32, f32),
    ) -> Vec<f32> {
        let Some((db, (lo, span))) = self.rows(history, levels).nth(age).filter(|_| n > 1) else {
            return vec![0.0; n];
        };
        let half = 0.5 * (to - from) / (n - 1) as f32;
        let cell = |f: f32| ((f.clamp(0.0, 1.0) * db.len() as f32) as usize).min(db.len() - 1);
        (0..n)
            .map(|i| {
                let mid = from + (to - from) * i as f32 / (n - 1) as f32;
                let cells = &db[cell(mid - half)..=cell(mid + half)];
                unit_of(cells.iter().copied().fold(f32::MIN, f32::max), lo, span)
            })
            .collect()
    }
}

/// Every third column (row, `horizontal`) of a picture `w` by `h`, for the glow of the finer picture: `(width, height, RGBA)`.
pub fn every_third(w: usize, h: usize, rgba: &[u8], horizontal: bool) -> (usize, usize, Vec<u8>) {
    let cells = rgba.as_chunks::<4>().0;
    let (dx, dy) = if horizontal { (1, 3) } else { (3, 1) };
    let mut out = Vec::with_capacity(rgba.len() / 3 + 4 * (w + h));
    for row in cells.chunks_exact(w.max(1)).step_by(dy) {
        for c in row.iter().step_by(dx) {
            out.extend_from_slice(c);
        }
    }
    (w.div_ceil(dx), h.div_ceil(dy), out)
}

/// How long one frame may make missing columns of the finer picture, s.
const SLICE_S: f64 = 0.004;
/// Points that one line of a wheel stands for.
const LINE_PT: f32 = 100.0;

/// How long the tooltip of a picture is shown, s: it covers something and the pointer rests on the picture all the time.
const PICTURE_TIP_S: f64 = 4.0;

/// A view rests when it has not moved for so long, s: the screen reader hears its range then.
const REST_S: f64 = 0.7;

/// The sign of a station that lies outside the picture, at the edge it is beyond: a click brings the view to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSign {
    /// Where it stands.
    pub rect: egui::Rect,
    /// The tone of the station, Hz.
    pub hz: f64,
    /// Its channel, `None` for the arrow of the station that is heard.
    pub channel: Option<u32>,
}

/// The zoomed view of the operator and what goes with it (FUNC8). It is never saved.
#[derive(Default)]
pub struct ViewState {
    /// The view, when it is not the span of the setting.
    pub zoom: Option<View>,
    /// The piece and the version of the finer picture in the texture; `None` when today's picture is there.
    pub drawn: Option<(Piece, u64)>,
    /// Where the arrow of the station that is heard stands, when that lies outside the picture.
    pub arrow: Option<egui::Rect>,
    /// The signs at the edges, the arrow too.
    pub signs: Vec<EdgeSign>,
    /// The last frame drew the picture (not the band mode, an IQ file or the small bar).
    pub(crate) on_screen: bool,
    /// The tuning that the view has followed, Hz.
    pub(crate) followed_hz: f64,
    /// The tuning that a click in the picture chose, Hz: near the edge it moves nothing.
    pub(crate) clicked_hz: Option<f64>,
    /// How the view goes with the station that is heard, and what the pointer does on the picture.
    pub(crate) follower: Follower,
    /// Whether the last frame was in RTTY.
    rtty: Option<bool>,
    /// Where the pointer was over the picture in the last frame.
    pointer_at: Option<egui::Pos2>,
    /// The frequency that a drag holds under the pointer.
    held_hz: Option<f64>,
    /// The buttons − and +.
    pub(crate) buttons: Option<[egui::Id; 2]>,
    /// The view of the last frame and since when it is there, s.
    since: Option<(View, f64)>,
    /// What the screen reader was told about the view.
    pub(crate) said: String,
    /// Since when the tooltip of the picture is shown in this visit of the pointer, s.
    pub(crate) tip_since: Option<f64>,
    /// The stopped picture in the texture: its newest column and the count of its changes (FUNC8.5).
    pub(crate) drawn_past: Option<(u64, u64)>,
    /// Where the radio was for the rows of the waterfall (FUNC8.5).
    pub(crate) dial_log: crate::wf_dial::DialLog,
    /// The button of the stopped picture that is held down.
    pub(crate) hold: Option<crate::wf_back::Hold>,
    /// The column a drag along time started from.
    pub(crate) time_drag: Option<u64>,
    /// Where a drag was pressed whose direction is not chosen yet: along time it has not gone far enough.
    time_wait: Option<egui::Pos2>,
    /// A drag let go before it began: the click that the picture takes at this place.
    pub(crate) tap: Option<egui::Pos2>,
    /// That drag began on the live picture.
    pub(crate) drag_began_live: bool,
    /// A drag along time is on: where it started.
    time_from: Option<egui::Pos2>,
    /// The pause button.
    pub(crate) back_button: Option<egui::Id>,
    /// The focus goes to "Live": the pause button had it.
    pub(crate) focus_live: bool,
    /// The same for the pause button, when the live picture comes back by a button that goes.
    pub(crate) focus_pause: bool,
    /// A run has ended since the program started: without a worker the stopped picture then ages no more.
    pub(crate) run_over: bool,
    /// The buttons that stop and move the picture, as last drawn.
    pub(crate) back_ids: Vec<egui::Id>,
    /// When a held `Shift` with an arrow may move the picture again, seconds.
    pub(crate) key_next_s: f64,
    /// The screen reader has heard of a stopped picture.
    pub(crate) back_told: bool,
}

impl ViewState {
    /// The sign at the edge under a point.
    pub fn sign_at(&self, p: egui::Pos2) -> Option<EdgeSign> {
        self.signs.iter().find(|s| s.rect.contains(p)).copied()
    }

    /// How long the tooltip of the picture may still be shown in this visit of the pointer, s; `None` when its time is over.
    pub(crate) fn tip_left(&self, now: f64) -> Option<f64> {
        let left = PICTURE_TIP_S - self.tip_since.map_or(0.0, |since| now - since);
        (left > 0.0).then_some(left)
    }

    /// After the tooltip was put on `resp`: its time runs from the frame it is seen in, and a frame comes at its end.
    pub(crate) fn tip_runs(&mut self, resp: &egui::Response, now: f64, left: f64) {
        if resp.is_tooltip_open() {
            self.tip_since.get_or_insert(now);
            let left = std::time::Duration::from_secs_f64(left);
            resp.ctx.request_repaint_after(left);
        }
    }

    /// The buttons − and +, each `on` while there is somewhere to go; the step that was clicked: `1` closer, `-1` out.
    pub(crate) fn step_buttons(&mut self, ui: &mut egui::Ui, on: [bool; 2]) -> Option<i32> {
        let mut clicked = None;
        let drawn = [("−", txt().wide_zf_out, -1), ("+", txt().wide_zf_in, 1)].map(
            |(sign, tip, closer)| {
                let on = on[usize::from(closer > 0)];
                let button = egui::Button::new(sign).min_size(egui::vec2(24.0, 0.0));
                // one that goes out at the limit keeps the focus: one press more must not do the opposite
                let resp = ui
                    .scope(|ui| {
                        if !on {
                            ui.multiply_opacity(ui.visuals().disabled_alpha());
                            let w = &mut ui.visuals_mut().widgets;
                            w.hovered = w.inactive;
                            w.active.bg_fill = w.inactive.bg_fill;
                            w.active.weak_bg_fill = w.inactive.weak_bg_fill;
                        }
                        ui.add(button)
                    })
                    .inner;
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, tip));
                if on && resp.clicked() {
                    clicked = Some(closer);
                }
                resp.on_hover_text(button_tip(tip, closer))
            },
        );
        self.buttons = Some([drawn[0].id, drawn[1].id]);
        clicked
    }

    /// The range in words after the buttons that end at `from` in the row `bar`, `text` or, when there is no more room before `end`, `short`.
    pub(crate) fn range_text(
        ui: &mut egui::Ui,
        bar: egui::Rect,
        (from, end): (f32, f32),
        text: &str,
        short: &str,
    ) {
        let font = egui::TextStyle::Small.resolve(ui.style());
        for shown in [text, short] {
            let ink = ui.visuals().text_color();
            let size = ui
                .painter()
                .layout_no_wrap(shown.to_string(), font.clone(), ink)
                .size();
            let at = egui::pos2(from + 10.0, bar.center().y - 0.5 * size.y);
            if at.x + size.x + 8.0 <= end {
                let label = egui::Label::new(egui::RichText::new(shown).small())
                    .selectable(false)
                    .extend();
                ui.put(egui::Rect::from_min_size(at, size), label)
                    .on_hover_text(text);
                return;
            }
        }
    }

    /// The range of the view for the screen reader, a part of the window that it reads out when it changes: only when the view has come to rest, not at
    /// every step of a gesture. `words` are those of a `zoomed` view, or after the zoom the name of what is seen then.
    pub(crate) fn tell_reader(&mut self, ui: &mut egui::Ui, view: View, zoomed: bool, words: &str) {
        let now = ui.input(|i| i.time);
        let since = match self.since {
            Some((was, since)) if was == view => since,
            _ => now,
        };
        self.since = Some((view, since));
        if now - since < REST_S {
            let left = std::time::Duration::from_secs_f64(REST_S - (now - since));
            ui.ctx().request_repaint_after(left);
        } else if (zoomed || !self.said.is_empty()) && self.said != words {
            self.said = words.to_string();
        }
        if self.said.is_empty() {
            return;
        }
        let at = egui::Rect::from_min_size(ui.min_rect().min, egui::Vec2::ZERO);
        let told = ui.interact(at, ui.scope_id().with("wf-seen-sr"), egui::Sense::hover());
        let said = &self.said;
        told.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said));
        ui.ctx().accesskit_node_builder(told.id, |node| {
            node.set_live(egui::accesskit::Live::Polite);
        });
    }
}

/// A picture that is zoomed and moved: the ordinary waterfall and the picture of the band mode. What a gesture, a button or a key does is here once.
pub(crate) trait Zoomable {
    /// How far a view may go.
    fn limits(&self) -> Limits;
    /// The view that is shown.
    fn seen(&self) -> View;
    /// Shows another view.
    fn show(&mut self, view: View);
    /// The frequency at the part `frac` of the view that is shown, Hz.
    fn hz_at(&self, frac: f32) -> f64;
    /// What goes with the view.
    fn view_state(&mut self) -> &mut ViewState;
    /// Whether the picture can be stopped and moved back in time (FUNC8.5).
    fn has_past(&self) -> bool {
        false
    }
    /// A drag along time: `older` is how far the pointer has gone from where it was pressed, in pictures, towards the past.
    fn drag_time(&mut self, _start: bool, _older: f64) {}

    /// One step closer (`1`) or out (`-1`): about `heard`, the station that is heard, when it is in the picture, else about the middle.
    fn step_zoom(&mut self, closer: i32, heard: Option<f64>) {
        let view = self.seen();
        let about = heard
            .filter(|hz| (view.lo..=view.hi).contains(hz))
            .unwrap_or(0.5 * (view.lo + view.hi));
        self.show(
            self.limits()
                .zoom(view, about, zoom::ZOOM_STEP.powi(-closer)),
        );
    }

    /// One step down (`-1`) or up (`1`) the band.
    fn step_move(&mut self, up: i32) {
        let view = self.seen();
        let by = f64::from(up) * zoom::PAN_PART * view.width();
        self.show(self.limits().pan(view, by));
    }

    /// The gestures in the picture `pic`: the wheel with `Ctrl`, two fingers and, unless a drag `marks` something, a drag along the frequency, which runs
    /// down in a `horizontal` picture.
    fn gestures(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        pic: egui::Rect,
        horizontal: bool,
        marks: bool,
    ) {
        let frac = |p: egui::Pos2| {
            if horizontal {
                (p.y - pic.top()) / pic.height().max(1.0)
            } else {
                (p.x - pic.left()) / pic.width().max(1.0)
            }
        };
        let along = |d: egui::Vec2| {
            f64::from(if horizontal {
                d.y / pic.height().max(1.0)
            } else {
                d.x / pic.width().max(1.0)
            })
        };
        let (now, turns) = ui.input(|i| {
            let turned = |e: &egui::Event| {
                matches!(e, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_))
            };
            (i.time, i.events.iter().any(turned))
        });
        let held = resp.is_pointer_button_down_on();
        let at = ui.input(|i| i.pointer.latest_pos());
        let at = at.filter(|_| held || resp.contains_pointer());
        let state = self.view_state();
        // (the pointer that comes over the picture has moved, too)
        let moved = at.is_some() && (turns || at != state.pointer_at);
        state.pointer_at = at;
        state.follower.pointer(now, held, moved);
        if let Some(at) = resp.hover_pos().or(resp.interact_pointer_pos()) {
            let (steps, touch) = ui.input(|i| {
                let steps: Vec<(f64, f64)> = i
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Zoom(times) => Some((1.0 / f64::from(times.max(0.01)), 0.0)),
                        egui::Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                            ..
                        } if is_view_wheel(*delta, *modifiers, !horizontal) => {
                            let d = wheel_points(*unit, *delta);
                            Some(if modifiers.command || modifiers.ctrl {
                                (
                                    zoom::wheel_times(f64::from(if d.y != 0.0 {
                                        d.y
                                    } else {
                                        d.x
                                    })),
                                    0.0,
                                )
                            } else {
                                (1.0, along(d))
                            })
                        }
                        _ => None,
                    })
                    .collect();
                (steps, i.multi_touch())
            });
            for (times, moved) in steps {
                let view = self.seen();
                let next = if times == 1.0 {
                    self.limits().pan(view, -moved * view.width())
                } else {
                    let about = self.hz_at(frac(at).clamp(0.0, 1.0));
                    self.limits().zoom(view, about, times)
                };
                self.show(next);
            }
            if let Some(t) = touch {
                let view = self.seen();
                let about = self.hz_at(frac(t.center_pos).clamp(0.0, 1.0));
                let l = self.limits();
                let next = l.zoom(view, about, 1.0 / f64::from(t.zoom_delta.max(0.01)));
                self.show(l.pan(next, -along(t.translation_delta) * next.width()));
                self.view_state().held_hz = None;
                return;
            }
        }
        if resp.drag_stopped() {
            // let go before the drag along time began: a click where the pointer was pressed
            let at = ui.input(|i| i.pointer.latest_pos());
            let wait = self.view_state().time_wait.take().filter(|_| !marks);
            if let Some((from, at)) = wait.zip(at) {
                if (at - from).length() < TIME_DRAG_PT {
                    self.view_state().tap = Some(from);
                }
            }
        }
        if marks || !resp.dragged_by(egui::PointerButton::Primary) {
            let state = self.view_state();
            state.held_hz = None;
            state.time_from = None;
            state.time_wait = None;
            return;
        }
        let view = self.seen();
        if resp.drag_started() {
            let from = ui.input(|i| i.pointer.press_origin());
            let state = self.view_state();
            state.held_hz = None;
            state.time_from = None;
            state.time_wait = from;
        }
        // The direction is chosen once: along the frequency as soon as the drag is one, along time only [`TIME_DRAG_PT`] from the press (FUNC8.5)
        let mut starting = false;
        let wait = self.view_state().time_wait;
        if let Some((from, at)) = wait.zip(resp.interact_pointer_pos()) {
            let d = at - from;
            let (time, hz) = if horizontal { (d.x, d.y) } else { (d.y, d.x) };
            let along_time = self.has_past() && time.abs() > hz.abs();
            if along_time && d.length() < TIME_DRAG_PT {
                return;
            }
            let held = (!along_time).then(|| self.hz_at(frac(from)));
            let state = self.view_state();
            state.time_wait = None;
            state.time_from = along_time.then_some(from);
            state.held_hz = held;
            starting = along_time;
        }
        if let Some(from) = self.view_state().time_from {
            if let Some(at) = resp.interact_pointer_pos() {
                // the picture follows the pointer: the past lies below the vertical one and left of the horizontal one
                let older = if horizontal {
                    (at.x - from.x) / pic.width().max(1.0)
                } else {
                    (from.y - at.y) / pic.height().max(1.0)
                };
                self.drag_time(starting, f64::from(older));
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            return;
        }
        if let (Some(held), Some(at)) = (self.view_state().held_hz, resp.interact_pointer_pos()) {
            self.show(self.limits().pan(view, held - self.hz_at(frac(at))));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
}

impl Zoomable for CwApp {
    fn limits(&self) -> Limits {
        zoom::AUDIO
    }

    fn seen(&self) -> View {
        self.shown_view()
    }

    fn show(&mut self, view: View) {
        self.set_view(view);
    }

    fn hz_at(&self, frac: f32) -> f64 {
        self.shown_view().hz_at(frac)
    }

    fn view_state(&mut self) -> &mut ViewState {
        &mut self.wf_view
    }

    fn has_past(&self) -> bool {
        true
    }

    fn drag_time(&mut self, start: bool, older: f64) {
        self.back_drag(start, older);
    }
}

/// How far from the press a drag of the mouse along time begins, points: a shorter one is a click.
const TIME_DRAG_PT: f32 = 12.0;

/// The tooltip of the button − (`-1`) or +: what it does and its key, which the list of the shortcuts names first in every language (`Ctrl+↑/↓`).
fn button_tip(tip: &str, closer: i32) -> String {
    let keys = txt().sc_wf_zoom.split_whitespace().next().unwrap_or("");
    let ctrl = keys.split('+').next().unwrap_or("");
    format!("{tip} ({ctrl}+{})", if closer > 0 { "↑" } else { "↓" })
}

/// Whether a wheel event is for the view and not for the tuning: with `Ctrl` it zooms; two fingers sideways move the vertical picture.
pub fn is_view_wheel(delta: egui::Vec2, modifiers: egui::Modifiers, vertical: bool) -> bool {
    modifiers.command
        || modifiers.ctrl
        || (vertical && !modifiers.shift && delta.x.abs() > delta.y.abs())
}

/// A wheel event in points.
fn wheel_points(unit: egui::MouseWheelUnit, delta: egui::Vec2) -> egui::Vec2 {
    match unit {
        egui::MouseWheelUnit::Point => delta,
        _ => delta * LINE_PT,
    }
}

impl CwApp {
    /// The view that the picture shows: the zoomed one or the span of the setting, so that in RTTY both tones are in it.
    pub(crate) fn shown_view(&self) -> View {
        let chosen = self
            .wf_view
            .zoom
            .unwrap_or_else(|| View::span(&self.extra.wf_span));
        chosen.holding(self.rtty_tones())
    }

    /// The two tones that RTTY listens to, Hz; `None` in CW.
    fn rtty_tones(&self) -> Option<(f64, f64)> {
        let rtty = &self.extra.rtty;
        self.extra.rtty_enabled.then_some((
            rtty.center_hz - 0.5 * rtty.shift_hz,
            rtty.center_hz + 0.5 * rtty.shift_hz,
        ))
    }

    /// The channel of the station that is heard, with its tone: the open one nearest to the tuning, within the capture range; none while every signal is
    /// decoded and in RTTY.
    pub(crate) fn heard_channel(&self) -> Option<(u32, f64)> {
        if self.extra.rtty_enabled || self.mode != ModeChoice::Single {
            return None;
        }
        let off = |hz: f64| (hz - self.tuned_hz()).abs();
        self.state
            .channels
            .iter()
            .filter(|c| !c.closed && off(c.freq_hz) <= self.extra.capture_hz)
            .min_by(|a, b| off(a.freq_hz).total_cmp(&off(b.freq_hz)))
            .map(|c| (c.id, c.freq_hz))
    }

    /// The tuning the engine really uses while it runs, that of the field otherwise, Hz.
    pub(crate) fn tuned_hz(&self) -> f64 {
        if self.worker.is_some() {
            self.sent_freq_hz
        } else {
            self.freq_hz
        }
    }

    /// The span whose button is pressed; none while the view is another one.
    pub(crate) fn pressed_span(&self) -> Option<&str> {
        match self.wf_view.zoom {
            Some(v) => v.name(),
            None => Some(&self.extra.wf_span),
        }
    }

    /// The part of the texture that `view` shows.
    pub(crate) fn picture_part(&self, view: View) -> (f32, f32) {
        match self.state.zoomed.piece() {
            Some(p) => {
                let (a, b) = p.edges_hz();
                let part = |hz: f64| ((hz - a) / (b - a)) as f32;
                (part(view.lo), part(view.hi))
            }
            None => view.fracs(),
        }
    }

    /// Makes the columns of the finer picture that are missing, a few milliseconds at a time; what the texture has to show, `None` for today's picture.
    pub(crate) fn follow_zoom(&mut self, ctx: &egui::Context) -> Option<(Piece, u64)> {
        let view = self.shown_view();
        let levels = (self.extra.wf_range_db, self.extra.wf_auto);
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_secs_f64(SLICE_S);
        // the stopped picture first: its columns are what the finer picture is made over
        if self.follow_back(deadline) {
            ctx.request_repaint();
        }
        let state = &mut self.state;
        let history = state
            .past
            .as_deref()
            .map_or(&state.waterfall, |p| &p.history);
        if state.zoomed.follow(view, history, levels, || {
            std::time::Instant::now() > deadline
        }) {
            ctx.request_repaint();
        }
        state.zoomed.piece().map(|p| (p, state.zoomed.version()))
    }

    /// Changes the view; one that is as wide as a span of the setting is that span again only when the operator chooses it. In RTTY what is kept is what is
    /// drawn: with both tones.
    pub(crate) fn set_view(&mut self, view: View) {
        let view = view.holding(self.rtty_tones());
        if view != self.shown_view() {
            self.wf_view.zoom = Some(view);
        }
    }

    /// The tone that is listened to, Hz: the station, or the middle of the pair of RTTY; none while every signal is decoded.
    fn zoom_tone(&self) -> Option<f64> {
        if self.extra.rtty_enabled {
            Some(self.extra.rtty.center_hz)
        } else if self.mode == ModeChoice::Single {
            Some(self.freq_hz)
        } else {
            None
        }
    }

    /// One step closer (`1`) or out (`-1`) with the keys or the buttons: about the station that is heard when it is in the picture, else about the middle.
    pub(crate) fn zoom_step(&mut self, closer: i32) {
        self.step_zoom(closer, self.zoom_tone());
    }

    /// The view one step down (`-1`) or up (`1`) the band.
    pub(crate) fn move_step(&mut self, up: i32) {
        self.step_move(up);
    }

    /// The view as wide as it is, with `hz` in the middle (a click on a sign at the edge).
    pub(crate) fn view_to(&mut self, hz: f64) {
        self.set_view(View::around(hz, self.shown_view().width()));
    }

    /// Once a frame: a zoomed view goes with the tone that wanders to the edge or beyond, by the tuning or, when the pointer lets it ([`Follower`]), by
    /// itself; in RTTY it keeps both tones. A change between CW and RTTY ends the zoom.
    pub(crate) fn zoom_follows_tone(&mut self, now_s: f64) {
        let rtty = self.extra.rtty_enabled;
        if self
            .wf_view
            .rtty
            .replace(rtty)
            .is_some_and(|was| was != rtty)
        {
            self.wf_view.zoom = None;
            self.back_live();
        }
        let from = std::mem::replace(&mut self.wf_view.followed_hz, self.freq_hz);
        let heard = self.heard_channel();
        let Some(view) = self.wf_view.zoom else {
            self.wf_view.follower.see(false, now_s, heard);
            return;
        };
        let single = !rtty && self.mode == ModeChoice::Single;
        let next = if single && (self.freq_hz - from).abs() <= 1e-6 {
            // the station drifted to the edge of the picture (a view that was moved away from it stays away)
            let clicked = self
                .wf_view
                .clicked_hz
                .filter(|hz| (hz - self.freq_hz).abs() < 1e-6);
            let follower = &mut self.wf_view.follower;
            follower.go(zoom::AUDIO, view, now_s, heard, clicked)
        } else {
            self.wf_view.follower.see(true, now_s, heard);
            if rtty {
                view.holding(self.rtty_tones())
            } else if single {
                view.follow_from(from, self.freq_hz)
            } else {
                view
            }
        };
        self.wf_view.zoom = Some(next);
    }

    /// The tone that a click in the picture tuned to moves nothing when it is in the picture, however near the edge.
    pub(crate) fn click_keeps_view(&mut self) {
        let view = self.shown_view();
        self.wf_view.clicked_hz = None;
        if (view.lo..=view.hi).contains(&self.freq_hz) {
            self.wf_view.followed_hz = self.freq_hz;
            self.wf_view.clicked_hz = Some(self.freq_hz);
        }
    }

    /// Whether the band that is decoded round the tuning is drawn: always in a span of the setting, else only when one of its edges is in the
    /// picture (it would only make the whole of it lighter).
    pub(crate) fn capture_edge_seen(&self, view: View, target: f64) -> bool {
        let seen = |hz: f64| (view.lo..=view.hi).contains(&hz);
        view.name().is_some()
            || seen(target - self.extra.capture_hz)
            || seen(target + self.extra.capture_hz)
    }

    /// The gestures that change the view of the picture `pic`: the wheel with `Ctrl`, two fingers, a drag along the frequency.
    pub(crate) fn zoom_gestures(&mut self, ui: &egui::Ui, resp: &egui::Response, pic: egui::Rect) {
        let (horizontal, marks) = (self.wf_horizontal(), self.magnify.open);
        self.gestures(ui, resp, pic, horizontal, marks);
    }

    /// The buttons − and + after the spans.
    pub(crate) fn zoom_buttons(&mut self, ui: &mut egui::Ui) {
        let width = self.shown_view().width();
        let whole = zoom::BAND_HZ.1 - zoom::BAND_HZ.0;
        let least = View::narrowest(self.rtty_tones());
        let on = [width < whole - 1e-6, width > least + 1e-6];
        let clicked = self.wf_view.step_buttons(ui, on);
        if let Some(closer) = clicked {
            self.zoom_step(closer);
        }
    }

    /// What a zoomed view shows, in words, after the buttons that end at `from` in the row `bar`; the two frequencies alone when there is no more room before
    /// the button of the settings. The screen reader is told when the view rests.
    pub(crate) fn zoom_text(&mut self, ui: &mut egui::Ui, bar: egui::Rect, from: f32) {
        let view = self.shown_view();
        let hz = |v: f64| format!("{v:.0}");
        let text = crate::strings::fill(
            txt().wf_seen,
            &[&hz(view.lo), &hz(view.hi), &hz(view.width())],
        );
        // after the zoom the reader is told the name of the span
        let words = match view.name() {
            None => text.as_str(),
            Some("wide") => txt().wf_span_wide,
            Some("cw") => txt().wf_span_cw,
            Some(_) => txt().wf_span_full,
        };
        let zoomed = view.name().is_none();
        self.wf_view.tell_reader(ui, view, zoomed, words);
        if !zoomed {
            return;
        }
        let end = if self.wf_panel_button_rect.is_positive() {
            self.wf_panel_button_rect.left()
        } else {
            bar.right()
        };
        let short = format!("{}–{} Hz", hz(view.lo), hz(view.hi));
        ViewState::range_text(ui, bar, (from, end), &text, &short);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::settings_ui::Setting;
    use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};

    pub(crate) const WINDOW: Vec2 = Vec2::new(900.0, 326.0);

    /// The waterfall in a window of its own, driven by events.
    pub(crate) struct Bench {
        pub(crate) app: CwApp,
        pub(crate) ctx: egui::Context,
        pub(crate) time: f64,
        pub(crate) shapes: Vec<egui::epaint::ClippedShape>,
        pub(crate) cursor: egui::CursorIcon,
        pub(crate) tree: Option<egui::accesskit::TreeUpdate>,
    }

    impl Bench {
        pub(crate) fn new(name: &str) -> Bench {
            let dir =
                cw_testkit::temp_dir().join(format!("cw-app-zoom-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            let mut app = CwApp::with_settings(Settings::default(), dir.join("settings.json"));
            app.mode = ModeChoice::Single;
            app.freq_hz = 700.0;
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let mut b = Bench {
                app,
                ctx,
                time: 0.0,
                shapes: Vec::new(),
                cursor: Default::default(),
                tree: None,
            };
            b.frame(vec![]);
            b.frame(vec![]);
            b
        }

        pub(crate) fn frame(&mut self, events: Vec<Event>) {
            self.frame_with(events, Modifiers::NONE);
        }

        pub(crate) fn frame_with(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
            self.time += 0.016;
            events.insert(0, Event::ModifiersChanged(modifiers));
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| app.waterfall_panel(ui));
            out.textures_delta.clear();
            self.shapes = out.shapes;
            self.cursor = out.platform_output.cursor_icon;
            self.tree = out.platform_output.accesskit_update;
        }

        /// One frame of the window with a key pressed: the shortcuts, then the waterfall where it has the place.
        pub(crate) fn press(&mut self, key: Key, modifiers: Modifiers) {
            for events in [
                vec![Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                // (and let go, as a keyboard does: a second press is then no repeat)
                vec![Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: false,
                    repeat: false,
                    modifiers,
                }],
            ] {
                self.time += 0.016;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                };
                let app = &mut self.app;
                let mut out = self.ctx.run_ui(input, |ui| {
                    app.handle_shortcuts(ui.ctx());
                    if !app.band_shown() {
                        app.waterfall_panel(ui);
                    }
                });
                out.textures_delta.clear();
            }
        }

        /// The texts of the last frame that hold `part`, with their places.
        pub(crate) fn texts(&self, part: &str) -> Vec<(String, Rect)> {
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

        /// Rests the pointer at `at` until its tooltip is there; the pointer's look.
        fn rest(&mut self, at: Pos2) -> egui::CursorIcon {
            self.frame(vec![Event::PointerMoved(at)]);
            for _ in 0..4 {
                self.time += 1.0;
                self.frame(vec![]);
            }
            self.cursor
        }

        /// A station that is heard at `hz`.
        pub(crate) fn station(&mut self, channel: u32, hz: f64) {
            self.app.state.apply(cw_engine::EngineEvent::ChannelOpened {
                channel,
                freq_hz: hz,
                time_s: 0.0,
            });
            let c = self.app.state.channels.iter_mut().find(|c| c.id == channel);
            c.expect("the channel").wpm = Some(26.0);
        }

        pub(crate) fn button(&mut self, at: Pos2, button: PointerButton, pressed: bool) {
            self.frame(vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }

        pub(crate) fn click(&mut self, at: Pos2) {
            self.button(at, PointerButton::Primary, true);
            self.button(at, PointerButton::Primary, false);
            // no double click
            self.time += 1.0;
        }

        pub(crate) fn drag(&mut self, from: Pos2, to: Pos2) {
            self.button(from, PointerButton::Primary, true);
            for k in 1..=8 {
                self.frame(vec![Event::PointerMoved(
                    from + (to - from) * k as f32 / 8.0,
                )]);
            }
            self.button(to, PointerButton::Primary, false);
            self.time += 1.0;
        }

        pub(crate) fn wheel(&mut self, at: Pos2, delta: Vec2, modifiers: Modifiers) {
            self.frame_with(
                vec![
                    Event::PointerMoved(at),
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers,
                    },
                ],
                modifiers,
            );
        }

        /// The frequency at a part of the picture, and a place there.
        fn hz(&self, frac: f32) -> f64 {
            self.app.shown_view().hz_at(frac)
        }
    }

    /// `seconds` of sound with tones that are keyed on for half a second and off for half a second, as the rows that the engine gives.
    pub(crate) fn play(app: &mut CwApp, tones: &[f64], seconds: f64) {
        for ev in rows_of(tones, seconds) {
            app.state.apply(ev);
        }
    }

    /// The rows of `play`.
    pub(crate) fn rows_of(tones: &[f64], seconds: f64) -> Vec<cw_engine::EngineEvent> {
        let mut events = events_of(tones, seconds, |t| t.fract() < 0.5);
        events.retain(|ev| matches!(ev, cw_engine::EngineEvent::Spectrum { .. }));
        events
    }

    /// Everything the engine says about `tones` keyed by `key` (stream time, s): the rows and what it reads.
    pub(crate) fn events_of(
        tones: &[f64],
        seconds: f64,
        key: impl Fn(f64) -> bool,
    ) -> Vec<cw_engine::EngineEvent> {
        let cfg = cw_engine::EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: cw_engine::Mode::Fixed { freq_hz: 600.0 },
            decoder: cw_engine::DecoderKind::Classic,
            afc: true,
            emit_spectrum: true,
            capture_features: false,
            context: None,
        };
        let mut engine = cw_engine::Engine::new(cfg).unwrap();
        let mut noise = cw_core::rng::Rng::from_seed(5);
        let sound: Vec<f32> = (0..(seconds * 8000.0) as usize)
            .map(|i| {
                let t = i as f64 / 8000.0;
                let on = if key(t) { 0.1 } else { 0.0 };
                let tone: f64 = tones
                    .iter()
                    .map(|hz| (std::f64::consts::TAU * hz * t).sin())
                    .sum();
                (on * tone + 1e-4 * noise.normal()) as f32
            })
            .collect();
        let mut events = Vec::new();
        engine.push_audio(&sound, &mut events);
        events
    }

    /// The axis in the radio's kHz: neighbours in a zoomed view read differently, do not meet and stand whole in the window, also when the dial is not round.
    #[test]
    fn the_axis_in_khz_tells_neighbours_apart() {
        let mut b = Bench::new("khz");
        b.app.extra.rig_axis_rf = true;
        b.app.extra.rig_source = "manual".into();
        for (dial, orient) in [7_029_437.0, 14_030_050.0, 50_100_005.0]
            .into_iter()
            .flat_map(|d| [(d, "vertical"), (d, "horizontal")])
        {
            b.app.extra.rig_manual_hz = dial;
            b.app.change(Setting::WfOrient(orient.into()));
            for width in [100.0, 200.0, 500.0, 890.0] {
                b.app.wf_view.zoom = Some(View::new(421.0, 421.0 + width));
                b.frame(vec![]);
                b.frame(vec![]);
                let places: Vec<(String, Rect)> = b
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some((
                            t.galley.text().to_string(),
                            t.visual_bounding_rect(),
                            s.clip_rect,
                        )),
                        _ => None,
                    })
                    .filter_map(|(text, at, clip)| {
                        let khz: f64 = text.replace([',', '\u{a0}', ' '], ".").parse().ok()?;
                        let near = (khz * 1000.0 - dial).abs() < 5000.0;
                        near.then(|| {
                            assert!(clip.expand(0.5).contains_rect(at), "{text} {at} {clip}");
                            (text, at)
                        })
                    })
                    .collect();
                let what = format!("{dial} {orient} {width}: {places:?}");
                assert!(places.len() >= 2, "{what}");
                for (i, (text, at)) in places.iter().enumerate() {
                    for (other, there) in &places[i + 1..] {
                        assert!(text != other && !at.intersects(*there), "{what}");
                    }
                }
            }
        }
        // a span of the setting has the tenth of a kilohertz, as always
        b.app.change(Setting::WfSpan("cw".into()));
        assert_eq!(b.app.wf_view.zoom, None);
    }

    /// A span that is chosen in the panel of the settings ends the zoom, as the buttons under the picture do.
    #[test]
    fn a_span_chosen_anywhere_ends_the_zoom() {
        let mut b = Bench::new("panel-span");
        for span in ["wide", "wide", "full", "cw"] {
            b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
            b.app.change(Setting::WfSpan(span.into()));
            assert_eq!(b.app.wf_view.zoom, None);
            assert_eq!(b.app.shown_view(), View::span(span));
        }
    }

    const CTRL: Modifiers = Modifiers::COMMAND;

    /// The click that ends a drag tunes nothing; the frequency that was taken stays under the pointer to a point (P6).
    #[test]
    fn a_drag_moves_the_view_and_tunes_nothing() {
        for horizontal in [false, true] {
            let mut b = Bench::new("drag");
            if horizontal {
                b.app.change(Setting::WfOrient("horizontal".into()));
            }
            b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
            b.frame(vec![]);
            // mostly along the frequency: a drag that runs mostly along time moves the picture in time (FUNC8.5)
            let from = pos2(500.0, 100.0);
            let to = if horizontal {
                pos2(480.0, 60.0)
            } else {
                pos2(420.0, 60.0)
            };
            let before = b.app.shown_view();
            b.drag(from, to);
            let after = b.app.shown_view();
            assert!((b.app.freq_hz - 700.0).abs() < 1e-9, "{}", b.app.freq_hz);
            assert!((after.width() - 200.0).abs() < 1e-9);
            // the picture is 900 wide or, turned, what the axis and the seconds leave of the height
            let per_point = |v: View| (v.hi - v.lo) / if horizontal { 287.0 } else { 900.0 };
            let moved = f64::from(if horizontal { 40.0f32 } else { 80.0 }) * per_point(after);
            assert!(
                (after.lo - before.lo - moved).abs() < per_point(after),
                "{horizontal}: {after:?}"
            );
            // a click still tunes
            b.click(pos2(450.0, 150.0));
            assert!((b.app.freq_hz - 700.0).abs() > 1.0);
        }
        // the whole band has nowhere to go
        let mut b = Bench::new("drag-full");
        b.drag(pos2(500.0, 100.0), pos2(300.0, 100.0));
        assert_eq!(b.app.wf_view.zoom, None);
        assert!((b.app.freq_hz - 700.0).abs() < 1e-9);
    }

    /// While "Magic selection" is open a drag marks, as before; the wheel with Ctrl still zooms.
    #[test]
    fn with_magic_selection_open_a_drag_marks() {
        let mut b = Bench::new("magnify");
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        b.app.magnify.open = true;
        b.drag(pos2(500.0, 100.0), pos2(300.0, 60.0));
        assert_eq!(b.app.shown_view(), View::new(600.0, 800.0));
        b.wheel(pos2(450.0, 100.0), vec2(0.0, 100.0), CTRL);
        assert!(b.app.shown_view().width() < 200.0);
    }

    /// The wheel with Ctrl zooms about the pointer (P6: within a point) and tunes nothing; without it the wheel tunes and the view stays.
    #[test]
    fn the_wheel_with_ctrl_zooms_about_the_pointer() {
        let mut b = Bench::new("wheel");
        let at = pos2(270.0, 100.0);
        for (delta, closer) in [(100.0, true), (100.0, true), (6.0, true), (-100.0, false)] {
            let before = b.app.shown_view();
            let hz = b.hz(0.3);
            b.wheel(at, vec2(0.0, delta), CTRL);
            let after = b.app.shown_view();
            assert_eq!(after.width() < before.width(), closer);
            let px = f64::from(after.frac_of(hz) - 0.3) * 900.0;
            assert!(px.abs() < 1.0, "{px}");
        }
        assert!((b.app.freq_hz - 700.0).abs() < 1e-9);
        let view = b.app.shown_view();
        b.wheel(at, vec2(0.0, 100.0), Modifiers::NONE);
        assert!((b.app.freq_hz - 700.0).abs() > 1.0, "the wheel tunes");
        assert_eq!(b.app.shown_view().width(), view.width());
        // two fingers sideways move the vertical picture; a pinch zooms
        b.frame(vec![]);
        b.app.wf_view.zoom = Some(View::new(1000.0, 1200.0));
        let hz = b.app.freq_hz;
        b.wheel(at, vec2(-90.0, 5.0), Modifiers::NONE);
        assert!(
            (b.app.shown_view().lo - 1020.0).abs() < 0.1,
            "{:?}",
            b.app.shown_view()
        );
        b.frame(vec![Event::PointerMoved(at), Event::Zoom(1.25)]);
        assert!((b.app.shown_view().width() - 160.0).abs() < 0.1);
        assert!((b.app.freq_hz - hz).abs() < 1e-9);
    }

    /// At an edge of the band the view stops and keeps its width; it is never narrower than 100 Hz nor wider than the band.
    #[test]
    fn the_view_stops_at_the_edges_of_the_band() {
        let mut b = Bench::new("edge");
        b.app.wf_view.zoom = Some(View::new(250.0, 450.0));
        for _ in 0..5 {
            b.app.move_step(-1);
        }
        let v = b.app.shown_view();
        assert!((v.lo - zoom::BAND_HZ.0).abs() < 1e-9 && (v.width() - 200.0).abs() < 1e-9);
        for _ in 0..5 {
            b.wheel(pos2(2.0, 100.0), vec2(0.0, 100.0), CTRL);
        }
        assert!((b.app.shown_view().width() - zoom::MIN_SPAN_HZ).abs() < 1e-9);
        assert!((b.app.shown_view().lo - zoom::BAND_HZ.0).abs() < 1.0);
        for _ in 0..30 {
            b.wheel(pos2(450.0, 100.0), vec2(0.0, -100.0), CTRL);
        }
        assert_eq!(b.app.shown_view().name(), Some("full"));
        assert_eq!(b.app.pressed_span(), Some("full"));
    }

    /// The buttons and the keys zoom about the station that is heard; the arrow at the edge brings it back.
    #[test]
    fn the_keys_zoom_about_the_station_and_the_arrow_shows_it() {
        let mut b = Bench::new("keys");
        for _ in 0..6 {
            let before = b.app.shown_view().frac_of(700.0);
            b.app.zoom_step(1);
            assert!((b.app.shown_view().frac_of(700.0) - before).abs() < 1e-3);
        }
        assert_eq!(b.app.pressed_span(), None);
        for _ in 0..12 {
            b.app.move_step(1);
        }
        assert!(b.app.shown_view().lo > 700.0);
        b.frame(vec![]);
        let arrow = b.app.wf_view.arrow.expect("the arrow of the station");
        let width = b.app.shown_view().width();
        b.click(arrow.center());
        assert!(
            (b.app.freq_hz - 700.0).abs() < 1e-9,
            "a click on the arrow tunes nothing"
        );
        let v = b.app.shown_view();
        assert!((v.frac_of(700.0) - 0.5).abs() < 1e-3 && (v.width() - width).abs() < 1e-9);
        // out of the picture the middle stays where it is
        b.app.wf_view.zoom = Some(View::new(1000.0, 1300.0));
        b.app.zoom_step(1);
        assert_eq!(b.app.shown_view(), View::new(1050.0, 1250.0));
    }

    /// A zoomed view goes with the tuning when it reaches the edge; a span of the setting does not.
    #[test]
    fn a_zoomed_view_follows_the_tone() {
        let mut b = Bench::new("follow");
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        b.app.freq_hz = 740.0;
        b.frame(vec![]);
        assert_eq!(b.app.shown_view(), View::new(600.0, 800.0));
        b.app.freq_hz = 900.0;
        b.frame(vec![]);
        assert_eq!(b.app.shown_view(), View::new(720.0, 920.0));
        // moving the view away stays: only a new tuning brings it back
        b.app.wf_view.zoom = Some(View::new(1500.0, 1700.0));
        b.frame(vec![]);
        assert_eq!(b.app.shown_view(), View::new(1500.0, 1700.0));
        b.app.wf_view.zoom = None;
        b.app.extra.wf_span = "cw".into();
        b.app.freq_hz = 2500.0;
        b.frame(vec![]);
        assert_eq!(b.app.shown_view().name(), Some("cw"));
    }

    /// A station that drifts by itself takes the view along when it enters the last tenth; after a click at the edge the view waits, also when the station
    /// that is heard is a new place of the same channel.
    #[test]
    fn a_station_that_drifts_to_the_edge_takes_the_view_along() {
        let mut b = Bench::new("drift");
        let hear = |b: &mut Bench, hz: f64| {
            b.app
                .state
                .channels
                .iter_mut()
                .find(|c| c.id == 4)
                .unwrap()
                .freq_hz = hz;
            b.frame(vec![]);
        };
        b.station(4, 770.0);
        b.app.freq_hz = 775.0;
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        b.frame(vec![]);
        for i in 0..=100 {
            hear(&mut b, 770.0 + 0.2 * f64::from(i));
        }
        let v = b.app.shown_view();
        assert!(
            (v.hi - 810.0).abs() < 1e-3 && (v.width() - 200.0).abs() < 1e-9,
            "{v:?}"
        );
        hear(&mut b, 787.0);
        assert_eq!(b.app.shown_view(), v, "it does not go back");
        // a click at the edge: the same channel is then heard there
        b.app.freq_hz = 805.0;
        b.app.click_keeps_view();
        hear(&mut b, 804.0);
        hear(&mut b, 806.0);
        assert_eq!(b.app.shown_view(), v);
        hear(&mut b, 811.0);
        assert!((b.app.shown_view().hi - 831.0).abs() < 1e-3);
    }

    /// The view does not go away under the pointer: not while a button is held, nor for a second after the last movement, unless the station leaves it.
    #[test]
    fn the_view_waits_for_the_pointer() {
        let v = View::new(600.0, 800.0);
        let start = |name: &str| {
            let mut b = Bench::new(name);
            b.station(4, 770.0);
            b.app.freq_hz = 775.0;
            b.app.wf_view.zoom = Some(v);
            b.frame(vec![]);
            b
        };
        let to = |b: &mut Bench, hz: f64, after: f64| {
            b.app.state.channels[0].freq_hz = hz;
            b.time += after;
            b.frame(vec![]);
            b.app.shown_view()
        };
        let at = pos2(450.0, 150.0);
        let mut b = start("rest");
        b.frame(vec![Event::PointerMoved(at)]);
        assert_eq!(to(&mut b, 785.0, 0.5), v);
        assert!((to(&mut b, 785.0, 0.6).hi - 805.0).abs() < 1e-3);
        let mut b = start("rest-out");
        b.frame(vec![Event::PointerMoved(at)]);
        assert!((to(&mut b, 802.0, 0.1).hi - 822.0).abs() < 1e-3);
        let mut b = start("held");
        b.button(at, PointerButton::Primary, true);
        assert_eq!(to(&mut b, 790.0, 10.0), v);
        assert_eq!(to(&mut b, 830.0, 18.0), v);
        b.button(at, PointerButton::Primary, false);
        assert_eq!(b.app.freq_hz, 775.0, "no click");
        assert!((to(&mut b, 830.0, 0.0).hi - 850.0).abs() < 1e-3);
        // a step of the tuning does not wait
        let mut b = start("step");
        b.frame(vec![Event::PointerMoved(at)]);
        b.app.freq_hz = 790.0;
        assert!((to(&mut b, 770.0, 0.0).hi - 810.0).abs() < 1e-3);
        // the same after a drag
        let mut b = start("dragged");
        b.button(at, PointerButton::Primary, true);
        b.frame(vec![Event::PointerMoved(pos2(440.0, 150.0))]);
        b.frame(vec![Event::PointerMoved(pos2(430.0, 150.0))]);
        let held = b.app.shown_view();
        assert_eq!(to(&mut b, 825.0, 20.0), held);
        b.button(pos2(430.0, 150.0), PointerButton::Primary, false);
        assert!((to(&mut b, 825.0, 0.0).hi - 845.0).abs() < 1e-3);
        // moved away in the hold
        let mut b = start("away");
        b.button(at, PointerButton::Primary, true);
        b.frame(vec![Event::PointerMoved(pos2(500.0, 150.0))]);
        b.frame(vec![Event::PointerMoved(pos2(890.0, 150.0))]);
        let away = b.app.shown_view();
        assert!(away.hi < 770.0, "{away:?}");
        b.button(pos2(890.0, 150.0), PointerButton::Primary, false);
        assert_eq!(to(&mut b, 775.0, 0.1), away);
        assert_eq!(to(&mut b, 777.0, 3.0), away);
        assert_eq!(to(&mut b, 779.0, 3.0), away);
    }

    /// A button of a span, also of the one that is set, Ctrl+Home and a change between CW and RTTY end the zoom; nothing is saved.
    #[test]
    fn a_span_and_a_change_of_the_mode_end_the_zoom() {
        let mut b = Bench::new("back");
        b.app.extra.wf_span = "cw".into();
        let zoomed = View::new(600.0, 800.0);
        b.app.wf_view.zoom = Some(zoomed);
        b.frame(vec![]);
        for rtty in [true, false] {
            b.app.set_rtty(rtty);
            b.frame(vec![]);
            assert_eq!(b.app.wf_view.zoom, None, "RTTY {rtty}");
            b.app.wf_view.zoom = Some(zoomed);
            b.frame(vec![]);
            assert!(b.app.wf_view.zoom.is_some(), "RTTY {rtty}: it stays");
        }
        assert_eq!(b.app.extra.wf_span, "cw");
        // the first of the buttons under the picture: the whole band
        b.click(pos2(16.0, WINDOW.y - 13.0));
        assert_eq!(
            (b.app.wf_view.zoom, b.app.extra.wf_span.as_str()),
            (None, "full")
        );
        b.app.wf_view.zoom = Some(zoomed);
        b.click(pos2(16.0, WINDOW.y - 13.0));
        assert_eq!(
            b.app.shown_view().name(),
            Some("full"),
            "also the one that is set"
        );
        let back = crate::shortcuts::action_for(Key::Home, CTRL, false);
        assert_eq!(back, Some(crate::shortcuts::Action::WfBack));
    }

    /// Point 7: in RTTY the view that is kept is the one that is drawn, + goes out where both tones just fit, and the pair takes the view with it.
    #[test]
    fn rtty_keeps_the_view_that_is_drawn() {
        let mut b = Bench::new("rtty");
        b.app.set_rtty(true);
        b.app.extra.rtty = b.app.extra.rtty.with_center(2210.0).unwrap();
        let shift = b.app.extra.rtty.shift_hz;
        b.app.wf_view.zoom = None;
        b.frame(vec![]);
        for _ in 0..12 {
            b.app.zoom_step(1);
            assert_eq!(b.app.wf_view.zoom, Some(b.app.shown_view()));
        }
        let v = b.app.shown_view();
        assert!((v.width() - (shift + 60.0)).abs() < 1e-6, "{v:?}");
        // the button is out: a click on it changes nothing, and one step out is a step from what is seen
        b.frame(vec![]);
        let plus = b.texts("+").iter().find(|t| t.0 == "+").unwrap().1;
        b.click(plus.center());
        assert_eq!(b.app.shown_view(), v);
        b.app.zoom_step(-1);
        assert!((b.app.shown_view().width() - 1.5 * v.width()).abs() < 1e-6);
        b.app.extra.rtty = b.app.extra.rtty.with_center(1500.0).unwrap();
        b.frame(vec![]);
        assert_eq!(b.app.wf_view.zoom, Some(b.app.shown_view()));
        assert!(b.app.wf_view.zoom.unwrap().lo < 1500.0);
    }

    /// Points 1 and 4: the keys change the view, also while a group of buttons has the focus, and change nothing while the band mode, an IQ file or the small
    /// bar has the place of the picture.
    #[test]
    fn the_keys_of_the_view_work_only_on_a_picture_that_is_seen() {
        let mut b = Bench::new("pressed");
        b.press(Key::ArrowUp, CTRL);
        b.press(Key::ArrowUp, CTRL);
        let near = b.app.shown_view().width();
        assert!((near - 3796.875 / 2.25).abs() < 1.0, "{near}");
        b.press(Key::ArrowDown, CTRL);
        assert!(b.app.shown_view().width() > near);
        let lo = b.app.shown_view().lo;
        b.press(Key::ArrowRight, CTRL);
        assert!(b.app.shown_view().lo > lo);
        b.press(Key::Home, CTRL);
        assert_eq!(b.app.wf_view.zoom, None);
        // Tab as far as the span that is chosen: there an arrow chooses the next one
        for _ in 0..8 {
            b.press(Key::Tab, Modifiers::NONE);
            b.press(Key::ArrowRight, Modifiers::NONE);
            if b.app.extra.wf_span == "wide" {
                break;
            }
        }
        b.press(Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(b.app.extra.wf_span, "full");
        b.app.freq_hz = 700.0;
        let focus = b.ctx.memory(|m| m.focused());
        assert!(focus.is_some());
        b.press(Key::ArrowUp, CTRL);
        b.press(Key::ArrowRight, CTRL);
        assert!(b.app.wf_view.zoom.is_some());
        assert_eq!(b.app.extra.wf_span, "full");
        b.press(Key::Home, CTRL);
        assert_eq!(b.app.wf_view.zoom, None);
        assert_eq!(b.ctx.memory(|m| m.focused()), focus);
        // the arrows alone belong to the group
        b.press(Key::ArrowRight, Modifiers::NONE);
        assert_eq!(b.app.extra.wf_span, "wide");
        assert!((b.app.freq_hz - 700.0).abs() < 1e-9);

        let zoomed = Some(View::new(600.0, 800.0));
        let nothing = |b: &mut Bench, what: &str| {
            b.app.wf_view.zoom = zoomed;
            b.press(Key::F10, Modifiers::NONE);
            for key in [
                Key::ArrowUp,
                Key::ArrowDown,
                Key::ArrowLeft,
                Key::ArrowRight,
                Key::Home,
            ] {
                b.press(key, CTRL);
                assert_eq!(b.app.wf_view.zoom, zoomed, "{what} {key:?}");
            }
        };
        b.app.band_ui.stopped = true;
        nothing(&mut b, "band");
        b.app.band_ui.stopped = false;
        b.app
            .set_window_mode(&b.ctx.clone(), crate::compact::WindowMode::Compact);
        nothing(&mut b, "bar");
        b.app
            .set_window_mode(&b.ctx.clone(), crate::compact::WindowMode::Full);
        for path in [None, Some("no-such-file.wav".into())] {
            let mut open = crate::iq_file::IqOpen::new(crate::iq_file::tests::info(None));
            open.path = path;
            b.app.iq_file = Some(open);
            nothing(&mut b, "IQ file");
        }
        b.app.close_iq_file();
        b.press(Key::F10, Modifiers::NONE);
        b.press(Key::Home, CTRL);
        assert_eq!(b.app.wf_view.zoom, None, "and they are back");
    }

    /// A zoom while an engine is being made (T44.42): the picture is there, the view changes and is kept when the engine runs.
    #[test]
    fn a_zoom_while_an_engine_is_made_stays() {
        let mut b = Bench::new("making");
        let wav = cw_testkit::temp_dir().join(format!("cw-app-zoom-{}.wav", std::process::id()));
        cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 16_000], 8000).unwrap();
        b.app.wav_path = wav.to_str().unwrap().into();
        b.app.start_file();
        assert!(b.app.worker.is_none(), "the engine is not ready at once");
        b.press(Key::ArrowUp, CTRL);
        b.press(Key::ArrowUp, CTRL);
        let view = b.app.wf_view.zoom;
        assert!(view.is_some());
        b.app.wait_for_engine();
        b.frame(vec![]);
        assert_eq!(b.app.wf_view.zoom, view);
        b.app.stop();
        std::fs::remove_file(&wav).ok();
    }

    /// Points 2 and 9: the station that is heard has one sign when it is outside, the arrow, with what its label says; over it there is a hand and the way
    /// back, not the tone under it; a click goes back and tunes nothing.
    #[test]
    fn the_station_that_is_heard_has_one_sign_at_the_edge() {
        for orient in ["vertical", "horizontal"] {
            let mut b = Bench::new("one-sign");
            b.app.change(Setting::WfOrient(orient.into()));
            b.station(3, 703.0);
            b.app.wf_view.zoom = Some(View::new(1000.0, 1300.0));
            b.frame(vec![Event::PointerMoved(pos2(400.0, 150.0))]);
            b.frame(vec![]);
            let signs = b.texts("703 Hz");
            assert_eq!(signs.len(), 1, "{orient}: {signs:?}");
            let want = if orient == "vertical" {
                fill_arrow("←", "703", "26")
            } else {
                "↑ 703 Hz".to_string()
            };
            assert_eq!(signs[0].0, want);
            let at = signs[0].1.center();
            assert_eq!(b.rest(at), egui::CursorIcon::PointingHand);
            let back = crate::strings::fill(txt().wf_back_to, &["703"]);
            assert_eq!(b.texts(&back).len(), 1, "{orient}");
            assert!(b.texts(txt().wf_view_tip).is_empty());
            assert_eq!(b.texts("703 Hz").len(), 2, "no line of the cursor");
            assert!(b.texts("100").iter().all(|(t, _)| !t.contains(" - ")));
            b.click(at);
            assert!((b.app.freq_hz - 700.0).abs() < 1e-9);
            let v = b.app.shown_view();
            assert!((v.frac_of(703.0) - 0.5).abs() < 1e-3 && (v.width() - 300.0).abs() < 1e-9);
            // in the picture it has its label again
            b.frame(vec![]);
            assert!(b.app.wf_view.signs.is_empty());
        }
    }

    fn fill_arrow(arrow: &str, hz: &str, wpm: &str) -> String {
        let label = crate::strings::fill(txt().channel_label, &[hz, wpm]);
        format!("{arrow} {label}")
    }

    /// Point 2 while every signal is decoded: a click on the label of a station outside the picture brings the view there; the tuning and the mode stay.
    #[test]
    fn a_label_at_the_edge_goes_to_its_station() {
        let mut b = Bench::new("edge-label");
        b.app.set_mode(ModeChoice::Multi);
        b.station(1, 500.0);
        b.station(2, 1150.0);
        b.app.wf_view.zoom = Some(View::new(1000.0, 1300.0));
        b.frame(vec![]);
        let signs = b.app.wf_view.signs.clone();
        assert_eq!(signs.len(), 1, "{signs:?}");
        assert_eq!((signs[0].channel, b.app.wf_view.arrow), (Some(1), None));
        assert!(b.texts("500 Hz")[0].0.starts_with('\u{25c0}'));
        assert_eq!(
            b.rest(signs[0].rect.center()),
            egui::CursorIcon::PointingHand
        );
        b.click(signs[0].rect.center());
        assert_eq!(b.app.mode, ModeChoice::Multi);
        assert!((b.app.freq_hz - 700.0).abs() < 1e-9);
        assert!((b.app.shown_view().frac_of(500.0) - 0.5).abs() < 1e-3);
    }

    /// Point 10: a click on a tone in the picture never moves the picture, also at its very edge; a step of the wheel towards the edge does, one away from it
    /// does not, and a station that drifts out takes the view with it.
    #[test]
    fn a_click_never_moves_the_picture() {
        let mut b = Bench::new("click-stays");
        let view = View::new(638.0, 812.0);
        for x in [5.0, 60.0, 450.0, 840.0, 895.0] {
            b.app.wf_view.zoom = Some(view);
            b.click(pos2(x, 150.0));
            for _ in 0..3 {
                b.frame(vec![]);
            }
            let near = View::new(638.0, 812.0).hz_at(x / 900.0);
            assert!((b.app.freq_hz - near).abs() < 3.0, "{x}");
            assert_eq!(b.app.shown_view(), view, "{x}");
        }
        // from 810 Hz: down is towards the middle, up is towards the edge
        b.app.step_freq_to(805.0);
        b.frame(vec![]);
        assert_eq!(b.app.shown_view(), view);
        b.app.step_freq_to(810.0);
        b.frame(vec![]);
        assert!(b.app.shown_view().lo > 640.0);
        // the drift of the station itself
        b.app.wf_view.zoom = Some(view);
        b.station(1, 808.0);
        let hear = |b: &mut Bench, hz: f64| {
            b.app.state.channels[0].freq_hz = hz;
            b.frame(vec![]);
        };
        hear(&mut b, 811.0);
        assert_eq!(b.app.shown_view(), view);
        hear(&mut b, 813.0);
        assert!((b.app.shown_view().frac_of(813.0) - 0.9).abs() < 1e-3);
        // a view that was moved away stays away
        b.app.wf_view.zoom = Some(View::new(1500.0, 1700.0));
        hear(&mut b, 815.0);
        hear(&mut b, 817.0);
        assert_eq!(b.app.shown_view(), View::new(1500.0, 1700.0));
    }

    /// Point 8: the tooltips say how the picture is zoomed and moved, and name the keys.
    #[test]
    fn the_tooltips_say_how_to_zoom() {
        for mode in [ModeChoice::Single, ModeChoice::Multi] {
            let mut b = Bench::new("tips");
            b.app.set_mode(mode);
            b.rest(pos2(450.0, 150.0));
            assert_eq!(b.texts(txt().wf_view_tip).len(), 1, "{mode:?}");
            for (sign, tip, key) in [("−", txt().wide_zf_out, "↓"), ("+", txt().wide_zf_in, "↑")]
            {
                b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
                b.frame(vec![]);
                let at = b.texts(sign).iter().find(|t| t.0 == sign).unwrap().1;
                b.rest(at.center());
                assert_eq!(
                    b.texts(&format!("{tip} (Ctrl+{key})")).len(),
                    1,
                    "{sign}: {:?}",
                    b.texts("")
                );
            }
        }
        for lang in crate::strings::Lang::ALL {
            let keys = lang.strings().sc_wf_zoom.split_whitespace().next().unwrap();
            assert!(
                keys.ends_with("+↑/↓") && keys.matches('+').count() == 1,
                "{keys}"
            );
        }
    }

    /// The tooltip of the picture goes away by itself, because the pointer rests there all the time; the next visit of the pointer has it again.
    #[test]
    fn the_tooltip_of_the_picture_goes_away() {
        for (mode, orient) in [
            (ModeChoice::Single, "vertical"),
            (ModeChoice::Multi, "vertical"),
            (ModeChoice::Single, "horizontal"),
        ] {
            let mut b = Bench::new("tip-time");
            b.app.extra.wf_orient = orient.into();
            b.app.set_mode(mode);
            let (here, near, away) = (
                pos2(450.0, 150.0),
                pos2(470.0, 140.0),
                pos2(450.0, WINDOW.y - 5.0),
            );
            let wait = |b: &mut Bench, s: f64| {
                for _ in 0..(s / 0.1).round() as usize {
                    b.time += 0.084; // (and a frame has 0.016 s)
                    b.frame(vec![]);
                }
                b.texts(txt().wf_view_tip).len()
            };
            b.frame(vec![Event::PointerMoved(here)]);
            assert_eq!(wait(&mut b, 0.7), 1, "{mode:?} {orient}: shown");
            assert_eq!(wait(&mut b, 2.5), 1, "{mode:?} {orient}: still there");
            assert_eq!(wait(&mut b, 2.0), 0, "{mode:?} {orient}: gone");
            b.frame(vec![Event::PointerMoved(near)]);
            assert_eq!(wait(&mut b, 1.5), 0, "{mode:?} {orient}: moved inside");
            b.frame(vec![Event::PointerMoved(away)]);
            wait(&mut b, 0.5);
            b.frame(vec![Event::PointerMoved(here)]);
            assert_eq!(wait(&mut b, 0.7), 1, "{mode:?} {orient}: come back");
        }
    }

    /// A button that goes out at the limit keeps the focus, and one press more does nothing: with the focus on the other one it zoomed back out.
    #[test]
    fn the_focus_stays_on_the_button_at_the_limit() {
        let mut b = Bench::new("limit");
        b.app.wf_view.zoom = Some(View::new(640.0, 760.0));
        b.frame(vec![]);
        let [minus, plus] = b.app.wf_view.buttons.unwrap();
        b.ctx.memory_mut(|m| m.request_focus(plus));
        b.press(Key::Enter, Modifiers::NONE);
        assert!((b.app.shown_view().width() - 100.0).abs() < 1e-6);
        assert_eq!(b.ctx.memory(|m| m.focused()), Some(plus));
        b.press(Key::Enter, Modifiers::NONE);
        assert!((b.app.shown_view().width() - 100.0).abs() < 1e-6);
        assert_eq!(b.ctx.memory(|m| m.focused()), Some(plus));
        b.ctx.memory_mut(|m| m.request_focus(minus));
        // (100 Hz times 1.5 nine times is the whole band)
        for _ in 0..11 {
            b.press(Key::Enter, Modifiers::NONE);
        }
        assert_eq!(b.app.shown_view().name(), Some("full"));
        assert_eq!(b.ctx.memory(|m| m.focused()), Some(minus));
    }

    /// Point 5: the settings of the waterfall mark no span while the view is zoomed.
    #[test]
    fn the_settings_mark_no_span_while_zoomed() {
        let mut b = Bench::new("marked");
        b.ctx.enable_accesskit();
        b.app.extra.wf_span = "cw".into();
        for (zoom, want) in [(None, 1), (Some(View::new(600.0, 800.0)), 0), (None, 1)] {
            b.app.wf_view.zoom = zoom;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500.0, 900.0))),
                ..Default::default()
            };
            let app = &mut b.app;
            let mut out = b.ctx.run_ui(input, |ui| app.wf_settings(ui));
            out.textures_delta.clear();
            let tree = out.platform_output.accesskit_update.unwrap();
            let names = [txt().wf_span_full, txt().wf_span_wide, txt().wf_span_cw];
            let spans: Vec<_> = tree
                .nodes
                .iter()
                .filter(|(_, n)| n.label().is_some_and(|l| names.contains(&l)))
                .collect();
            assert_eq!(spans.len(), 3);
            let marked = spans
                .iter()
                .filter(|(_, n)| n.toggled() == Some(egui::accesskit::Toggled::True))
                .count();
            assert_eq!(marked, want);
        }
    }

    /// Points 11, 13 and 14: the range says that it is the tone; it is a label for the screen reader, which hears a new one when the view rests; without room
    /// only the two frequencies stand there.
    #[test]
    fn the_range_is_a_label_and_is_told_at_rest() {
        let mut b = Bench::new("range");
        b.ctx.enable_accesskit();
        let long = |lo: &str, hi: &str, w: &str| crate::strings::fill(txt().wf_seen, &[lo, hi, w]);
        let told = |b: &Bench| -> Vec<String> {
            let tree = b.tree.as_ref().unwrap();
            let live = |n: &egui::accesskit::Node| n.live() == Some(egui::accesskit::Live::Polite);
            let nodes = tree.nodes.iter().filter(|(_, n)| live(n));
            nodes
                .filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string))
                .collect()
        };
        b.time += 1.0;
        b.frame(vec![]);
        assert!(told(&b).is_empty(), "nothing is told before a zoom");
        b.app.wf_view.zoom = Some(View::new(560.0, 760.0));
        b.frame(vec![]);
        assert_eq!(b.texts(&long("560", "760", "200")).len(), 1);
        assert!(told(&b).is_empty());
        let said = b.tree.as_ref().unwrap().nodes.iter().any(|(_, n)| {
            n.role() == egui::Role::Label && n.value() == Some(&long("560", "760", "200"))
        });
        assert!(said, "a label of its own");
        // a gesture: many steps, none is told
        for k in 1..40 {
            b.app.wf_view.zoom = Some(View::new(560.0 + f64::from(k), 760.0 + f64::from(k)));
            b.frame(vec![]);
            assert!(told(&b).is_empty(), "{k}");
        }
        b.time += 1.0;
        b.frame(vec![]);
        assert_eq!(told(&b), [long("599", "799", "200")]);
        b.app.wf_view.zoom = None;
        b.frame(vec![]);
        b.time += 1.0;
        b.frame(vec![]);
        assert_eq!(told(&b), [txt().wf_span_full]);

        // a narrow window
        let mut shown = Vec::new();
        for width in (300..900).step_by(20) {
            b.app.wf_view.zoom = Some(View::new(560.0, 760.0));
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width as f32, 326.0))),
                ..Default::default()
            };
            let app = &mut b.app;
            let mut out = b.ctx.run_ui(input, |ui| app.waterfall_panel(ui));
            out.textures_delta.clear();
            b.shapes = out.shapes;
            let settings = b.texts(txt().wf_panel_button)[0].1.left();
            let texts = b.texts("560–760 Hz");
            if let Some((text, at)) = texts.first() {
                assert!(at.right() <= settings, "{width}: {text}");
                shown.push(text.len());
            }
        }
        shown.dedup();
        assert_eq!(shown.len(), 2, "the short form, then the long one");
        assert_eq!(shown[0], "560–760 Hz".len());
    }

    /// A new session while zoomed: the view stays, the old columns keep their picture and the new ones are made of the new sound.
    #[test]
    fn a_new_session_goes_on_in_the_zoomed_view() {
        let mut b = Bench::new("session");
        play(&mut b.app, &[700.0], 3.0);
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        settle(&mut b);
        let first = b.app.state.waterfall.columns();
        let loudest = |b: &Bench, age: usize| {
            let z = &b.app.state.zoomed;
            let units = z.units_row(
                &b.app.state.waterfall,
                age,
                (60.0, true),
                201,
                b.app.picture_part(b.app.shown_view()),
            );
            // the middle of the loudest points (the scale ends there)
            let top = units.iter().copied().fold(0.0, f32::max);
            let first = units.iter().position(|&u| u == top).unwrap();
            let last = units.iter().rposition(|&u| u == top).unwrap();
            600.0 + 0.5 * (first + last) as f64
        };
        play(&mut b.app, &[740.0], 3.0);
        settle(&mut b);
        assert_eq!(b.app.shown_view(), View::new(600.0, 800.0));
        assert!(b.app.state.waterfall.columns() > first);
        // the third second of each: a tone from 2.0 to 2.5 s
        let rate = b.app.state.waterfall.columns() as f64 / 6.0;
        let age = (0.75 * rate) as usize;
        assert!(
            (loudest(&b, age) - 740.0).abs() <= 3.0,
            "{}",
            loudest(&b, age)
        );
        let old = age + (3.0 * rate) as usize;
        assert!(
            (loudest(&b, old) - 700.0).abs() <= 3.0,
            "{}",
            loudest(&b, old)
        );
    }

    /// Frames until no column is missing.
    fn settle(b: &mut Bench) {
        for _ in 0..200 {
            b.frame(vec![]);
            if b.app.state.zoomed.made.iter().filter(|m| m.done).count()
                == b.app.state.waterfall.columns()
            {
                return;
            }
        }
        panic!("the picture is never finished");
    }

    /// P5: a click at a thousand places tunes to the frequency at that place as today: the step of 5 Hz, both directions.
    #[test]
    fn a_click_tunes_to_the_place_that_was_clicked() {
        for horizontal in [false, true] {
            let mut b = Bench::new("click");
            if horizontal {
                b.app.change(Setting::WfOrient("horizontal".into()));
            }
            for view in [
                View::new(621.3, 721.3),
                View::new(601.3, 801.3),
                View::span("cw"),
                View::span("full"),
            ] {
                b.app.wf_view.zoom = Some(view);
                b.frame(vec![]);
                let (first, length) = if horizontal {
                    (0.0, WINDOW.y - 26.0 - 13.0)
                } else {
                    (0.0, WINDOW.x)
                };
                for i in 0..1000 {
                    let frac = (i as f32 + 0.5) / 1000.0;
                    let along = first + frac * length;
                    b.app.wf_view.zoom = Some(view);
                    b.app.freq_hz = 0.0;
                    b.app.wf_view.followed_hz = 0.0;
                    let at = if horizontal {
                        pos2(300.0, along)
                    } else {
                        pos2(along, 150.0)
                    };
                    if b.app
                        .wf_view
                        .arrow
                        .is_some_and(|r| r.expand(1.0).contains(at))
                    {
                        continue;
                    }
                    b.click(at);
                    let hz = view.hz_at(frac);
                    let want = cw_engine::waterfall::click_freq_in_range(
                        cw_engine::waterfall::hz_to_frac(hz),
                    );
                    let near = (b.app.freq_hz - hz).abs();
                    match want {
                        // exactly between two steps the last bit decides
                        Some(w) => assert!(
                            (b.app.freq_hz - w).abs() < 1e-9 || (near - 2.5).abs() < 1e-3,
                            "{horizontal} {view:?} {hz}: {} for {w}",
                            b.app.freq_hz
                        ),
                        None => assert_eq!(b.app.freq_hz, 0.0, "{hz}"),
                    }
                }
            }
        }
    }

    /// The finer picture has two stations 40 Hz apart as two traces; the horizontal one is the vertical one turned; today's picture is back with a span.
    #[test]
    fn two_stations_forty_hertz_apart_are_two_traces() {
        let mut b = Bench::new("two");
        play(&mut b.app, &[680.0, 720.0], 5.0);
        b.app.wf_view.zoom = Some(View::new(600.0, 800.0));
        settle(&mut b);
        let (z, h) = (&b.app.state.zoomed, &b.app.state.waterfall);
        let part = b.app.picture_part(b.app.shown_view());
        // the keyed half of the fourth second
        let age = (0.75 * h.columns() as f64 / 5.0) as usize;
        let row = z.units_row(h, age, (60.0, true), 201, part);
        let db = |hz: usize| row[hz - 600];
        assert!(
            db(680) - db(700) > 0.1 && db(720) - db(700) > 0.1,
            "{row:?}"
        );
        let style = Style::of("classic", 50);
        let (w, rows, up) = z.rgba(h, (60.0, true), &style, false);
        let (tw, th, turned) = z.rgba(h, (60.0, true), &style, true);
        assert_eq!((w, rows), (th, tw));
        for (x, y) in [(3, 5), (w / 2, 0), (w - 1, 77), (17, ROWS - 1)] {
            let a = 4 * (y * w + x);
            let c = 4 * (x * tw + (ROWS - 1 - y));
            assert_eq!(up[a..a + 4], turned[c..c + 4], "{x} {y}");
        }
        let (gw, gh, glow) = every_third(w, rows, &up, false);
        assert_eq!((gw, gh, glow.len()), (w.div_ceil(3), rows, 4 * gw * gh));
        assert_eq!(
            glow[4 * (gw + 2)..4 * (gw + 3)],
            up[4 * (w + 6)..4 * (w + 7)]
        );
        // P10
        assert!(z.sound_bytes() <= 5_000_000, "{}", z.sound_bytes());
        b.app.wf_view.zoom = None;
        b.frame(vec![]);
        assert_eq!(
            (b.app.state.zoomed.piece(), b.app.wf_view.drawn),
            (None, None)
        );
    }

    /// The head of the picture is quiet: a column that has been drawn never changes, whether it was made as it came or later from the kept sound, and a
    /// view that asks for another piece shows the old picture until its own is made.
    #[test]
    fn a_column_that_was_drawn_does_not_change() {
        let mut live = Bench::new("live");
        let mut later = Bench::new("later");
        let view = View::new(600.0, 800.0);
        live.app.wf_view.zoom = Some(view);
        for _ in 0..4 {
            play(&mut live.app, &[700.0], 1.0);
            settle(&mut live);
            play(&mut later.app, &[700.0], 1.0);
        }
        later.app.wf_view.zoom = Some(view);
        settle(&mut later);
        assert_eq!(live.app.state.zoomed.db, later.app.state.zoomed.db);
        // a new piece: nothing is made yet, and the trace is there
        let z = &mut later.app.state.zoomed;
        assert!(z.follow(
            View::new(680.0, 880.0),
            &later.app.state.waterfall,
            (60.0, true),
            || true
        ));
        let cols = z.piece().unwrap().cols as usize;
        let step = z.piece().unwrap().step_hz();
        let col = later.app.state.waterfall.column(12).unwrap();
        let at = (col.seq % ROWS as u64) as usize;
        let row = &z.db[at * cols..(at + 1) * cols];
        let top = (0..cols)
            .max_by(|&a, &c| row[a].total_cmp(&row[c]))
            .unwrap();
        let hz = (f64::from(z.piece().unwrap().first) + top as f64) * step;
        assert!((hz - 700.0).abs() < 8.0, "{hz}");
    }

    /// With an SDR whose dial was turned the rows of the new axis begin a stream of their own.
    #[test]
    fn a_turned_dial_begins_a_new_stream() {
        let mut z = ZoomPicture::default();
        z.hear(&[0.1; 1024]);
        z.moved = true;
        assert_eq!(z.hear(&[0.1; 256]), 5);
        assert!(!z.moved);
    }

    /// The points of a wheel, and which of its events are for the view.
    #[test]
    fn the_steps_of_the_wheel() {
        let line = wheel_points(egui::MouseWheelUnit::Line, vec2(0.0, 1.0));
        assert_eq!(line, vec2(0.0, 100.0));
        assert!(!is_view_wheel(vec2(0.0, 9.0), Modifiers::NONE, true));
        assert!(!is_view_wheel(vec2(9.0, 0.0), Modifiers::SHIFT, true));
        assert!(!is_view_wheel(vec2(9.0, 0.0), Modifiers::NONE, false));
    }

    /// P4: a frame at the fastest picture, with a new column in every second one, for the three spans and a zoomed view:
    /// `cargo test --release -p cw-app -- --ignored --nocapture the_cost_of_a_frame`
    #[test]
    #[ignore = "a measurement: prints the time of a frame"]
    fn the_cost_of_a_frame() {
        for horizontal in ["vertical", "horizontal"] {
            for view in ["full", "wide", "cw", "zoomed"] {
                let mut b = Bench::new("cost");
                b.app.extra.wf_orient = horizontal.into();
                b.app.change(Setting::WfSpeed(31));
                match view {
                    "zoomed" => b.app.wf_view.zoom = Some(View::new(500.0, 1400.0)),
                    name => b.app.extra.wf_span = name.into(),
                }
                play(&mut b.app, &[660.0, 700.0], 10.0);
                for _ in 0..100 {
                    b.frame(vec![]);
                }
                let mut later = rows_of(&[660.0, 700.0], 14.0);
                let mut ms = [Vec::new(), Vec::new()];
                for i in 0..800 {
                    let new = i % 2;
                    if new == 1 {
                        b.app.state.apply(later.remove(0));
                    }
                    let t = std::time::Instant::now();
                    b.frame(vec![]);
                    ms[new].push(t.elapsed().as_secs_f64() * 1e3);
                }
                let mid = |v: &mut Vec<f64>| {
                    v.sort_by(f64::total_cmp);
                    v[v.len() / 2]
                };
                let [mut still, mut new] = ms;
                let mut all = [still.clone(), new.clone()].concat();
                println!(
                    "{horizontal:<10} {view:<6} median frame {:.3} ms (without a new column {:.3}, with one {:.3})",
                    mid(&mut all),
                    mid(&mut still),
                    mid(&mut new)
                );
                if view == "zoomed" {
                    // P2: the frames until the whole picture is made anew, 16.7 ms each
                    b.app.wf_view.zoom = Some(View::new(1700.0, 2600.0));
                    let mut frames = 0;
                    let mut longest = 0.0f64;
                    while frames == 0 || b.app.state.zoomed.made.iter().any(|m| !m.done) {
                        let t = std::time::Instant::now();
                        b.frame(vec![]);
                        longest = longest.max(t.elapsed().as_secs_f64() * 1e3);
                        frames += 1;
                    }
                    println!("{horizontal:<10} 900 Hz made anew in {frames} frames, the longest {longest:.1} ms");
                }
            }
        }
    }
}
