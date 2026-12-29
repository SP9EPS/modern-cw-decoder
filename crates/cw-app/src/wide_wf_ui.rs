//! The wide-band waterfall of an open IQ file in the window (T43.3c, M43): the picture, its axes, the map of the file, the cursor,
//! the gaps, the controls under the picture and the keys. The rules (limits, ticks, labels, colours) are in `wide_wf.rs`; the page
//! draws the same on a canvas (`web/waterfall-wide.js`).

use crate::app::CwApp;
use crate::models::ModeChoice;
use crate::strings::{fill, s as txt};
use crate::waterfall_ui::{picture_and_bar, BAR_H};
use crate::wide_wf::{
    clock_text, freq_label, freq_steps_hz, freq_ticks, grid_rgba, length_text, pick_step,
    time_label, time_ticks, Extent, MemWhy, Phase, Snapshot, ViewAct, WideView, WideWf,
    FOLLOW_AVAILABLE, KEY_STEP, PAGE_STEP, TIME_STEPS_S, ZOOM_STEP,
};
use cw_iq::pyramid::Plane;

/// Width of the strip of the time axis (vertical) and of the frequency axis (horizontal), points.
const AXIS_W: f32 = 66.0;
/// Height of the strip of the frequency axis (vertical) and of the time axis (horizontal), points.
const AXIS_H: f32 = 18.0;
/// Thickness of the map of the file, points (16 on a short window).
const MAP_T: f32 = 24.0;
/// Gap between the picture and the map, points.
const MAP_GAP: f32 = 4.0;
/// A window shorter than this has the thin map.
const MAP_THIN_BELOW_H: f32 = 260.0;
/// The detail of a short view is not asked before the view has rested this long, seconds (also in `wide_wf.rs`).
const BAR_MIN_W: f32 = 200.0;
/// The height of one line of the row of the listening, points.
const LISTEN_ROW_H: f32 = 24.0;
/// The height of the row of the view and of the one of the decoding, points: their fields and buttons stand in it whole, with their frames.
const CONTROL_ROW_H: f32 = 34.0;

/// How many lines the row of the listening takes in a panel `width` points wide: the controls need about 1400 points in one line (the
/// longest texts, a note beside them) and wrap in two or three on a narrower window; the message about the sound (`error`) is a
/// line of its own.
fn listen_row_count(width: f32, error: bool) -> usize {
    let controls = if width >= 1400.0 {
        1
    } else if width >= 800.0 {
        2
    } else {
        3
    };
    controls + usize::from(error)
}

/// The pointer now, for a selection that is being drawn.
fn resp_pos(ui: &egui::Ui) -> Option<egui::Pos2> {
    ui.input(|i| i.pointer.latest_pos())
}

/// How far (points) from a decoded track's trace a point still hits it (a mouse).
const TRACK_HIT_PX: f32 = 6.0;
/// The colour of the trace of the track that is listened to (the same on the page).
pub(crate) const LISTEN_COLOUR: egui::Color32 = egui::Color32::from_rgb(0xff, 0xd2, 0x4a);
/// The same for a finger: 6 points is narrower than a fingertip.
const TRACK_HIT_TOUCH_PX: f32 = 16.0;

/// A texture and what it was made from.
struct Tex {
    handle: egui::TextureHandle,
    /// The glow (the setting "bloom"): the picture blurred and lifted, drawn over it; none on a light look and on the map.
    glow: Option<egui::TextureHandle>,
    key: TexKey,
}

/// What a texture depends on: it is made again when any of it changes.
#[derive(Clone, Debug, PartialEq)]
struct TexKey {
    serial: u64,
    look: String,
    range: u32,
    auto: bool,
    horizontal: bool,
    amber: bool,
    smooth: bool,
    bloom: bool,
    offset: u32,
}

/// The wide-band view of the open file with the textures of the picture and of the map.
pub struct WideUi {
    /// The job and the view.
    pub wf: WideWf,
    tex: Option<Tex>,
    map_tex: Option<Tex>,
    /// The window with the data of the file is open.
    pub info_open: bool,
    /// The pointer over the picture last frame, for the label of the position.
    hover: Option<egui::Pos2>,
    /// Where the button "Cancel" was drawn last frame (a build or a detail is running).
    pub(crate) cancel_rect: Option<egui::Rect>,
    /// The marker before the last click, so that the double click (the whole file) leaves it where it was.
    marker_before_click: Option<f64>,
    /// The rectangles of the picture and of the map last frame (the tests click in them).
    #[allow(dead_code)] // read by the tests of the program
    pub(crate) pic_rect: egui::Rect,
    #[allow(dead_code)] // read by the tests of the program
    pub(crate) map_rect: egui::Rect,
    /// A screenshot run's view, set when the extent is known.
    preset_view: Option<[f64; 4]>,
    preset_wait: Option<f64>,
    /// The decoding and the playback of the file (T43.4c).
    pub(crate) bar: crate::iqbar::IqBar,
    /// Why the decoding did not start (a text), shown in the row of the decoding.
    pub(crate) run_note: Option<String>,
    /// The tracks that are decoded, drawn over the picture (T43.4c).
    pub(crate) tracks: Vec<cw_iq::scan::TrackLine>,
    /// A selection is being drawn with Shift held: where the drag began.
    sel_from: Option<egui::Pos2>,
    /// A screenshot run: the decoding starts when the index is built, and the playback runs to the end.
    auto_decode: bool,
    /// The listening to one track (T43.8): the thread, once something was picked.
    listen: Option<crate::iqlisten::Listen>,
    /// The track being listened to (its identifier).
    pub(crate) listen_track: Option<u32>,
    /// The sound settings.
    listen_set: crate::iqlisten::ListenSettings,
    /// What was last told to the thread: (track, playing), to tune again only on a change.
    listen_sent: Option<(u32, bool)>,
    /// The settings the thread has (a change of the tone or the filter is sent when the field is left, not on every frame).
    listen_sent_set: crate::iqlisten::ListenSettings,
    /// The output device the thread was told to use.
    listen_sent_device: Option<String>,
    /// The sound is muted (the volume stays where it was).
    listen_muted: bool,
    /// The tone was raised to this value because the filter was widened (shown once, until the tone is changed).
    listen_pitch_raised: Option<f64>,
    /// A click on a track or a row that could not start the sound says why (a text), shown beside the playback.
    pub(crate) listen_msg: Option<String>,
    /// The tone and the filter being edited (a drag or a typed value in progress): sent to the sound when the field is left.
    listen_edit: Option<(f64, f64)>,
    /// A touch was seen: the trace of a track is hit from further away.
    touch_seen: bool,
    /// A click on a track asks for the playback from this time at 1x (taken by the row of the playback on its next frame).
    pending_play: Option<f64>,
}

impl WideUi {
    /// A view whose index is "being built" for ever, for the tests.
    #[cfg(test)]
    pub(crate) fn building_forever(path: std::path::PathBuf) -> Self {
        let mut ui = WideUi::new(path.clone(), cw_testkit::temp_dir().join("cw-none"), 1);
        ui.wf = WideWf::building_forever(path);
        ui
    }

    /// The picture has its texture (a grid was drawn).
    #[allow(dead_code)] // read by the tests of the program
    pub(crate) fn picture_ready(&self) -> bool {
        self.tex.is_some()
    }

    /// Starts the build of the index of `path` into the cache folder `cache` (`threads` for the FFTs).
    pub fn new(path: std::path::PathBuf, cache: std::path::PathBuf, threads: usize) -> Self {
        WideUi {
            wf: WideWf::start(path, cache, threads),
            tex: None,
            map_tex: None,
            info_open: false,
            hover: None,
            cancel_rect: None,
            marker_before_click: None,
            pic_rect: egui::Rect::NOTHING,
            map_rect: egui::Rect::NOTHING,
            preset_view: None,
            preset_wait: None,
            bar: crate::iqbar::IqBar::default(),
            run_note: None,
            tracks: Vec::new(),
            sel_from: None,
            auto_decode: false,
            listen: None,
            listen_track: None,
            listen_set: crate::iqlisten::ListenSettings::default(),
            listen_sent: None,
            listen_sent_set: crate::iqlisten::ListenSettings::default(),
            listen_sent_device: None,
            listen_muted: false,
            listen_pitch_raised: None,
            listen_msg: None,
            pending_play: None,
            listen_edit: None,
            touch_seen: false,
        }
    }

    /// Picks the track `id` to listen to; the same track again (or none) switches the listening off. Returns whether a track is now
    /// listened to. A new pick forgets what was said about the last one.
    pub(crate) fn pick_listen(&mut self, id: Option<u32>) -> bool {
        self.listen_msg = None;
        self.listen_pitch_raised = None;
        if id.is_none() || id == self.listen_track {
            self.listen_track = None;
            if let Some(l) = &self.listen {
                l.stop();
            }
            self.listen_sent = None;
            false
        } else {
            self.listen_track = id;
            self.listen_sent = None;
            true
        }
    }

    /// A click on the track `id` (the picture or the table): picks it, and when the playback is not running at 1x it starts it from the
    /// start of the station at 1x, so that the station is heard (the click on a station is "let me hear it"). A click on the track
    /// that is listened to ends the listening and leaves the playback as it is.
    pub(crate) fn click_track(&mut self, id: u32) {
        if !self.pick_listen(Some(id)) {
            return;
        }
        if let Some(k) = self.tracks.iter().find(|k| k.id == id) {
            if !(self.bar.playing && self.bar.speed == crate::iqbar::Speed::X1) {
                self.pending_play = Some(k.t_first);
            }
        }
    }

    /// Picks (or, on the same row again, ends) the listening to the track whose radio frequency is `rf_hz` (to the Hz, as the rows of
    /// the signal table have it); a row without a track of the run says so.
    pub(crate) fn pick_listen_at_rf(&mut self, rf_hz: f64) {
        let id = self
            .tracks
            .iter()
            .find(|k| k.rf_hz.is_some_and(|r| (r - rf_hz).abs() < 0.5))
            .map(|k| k.id);
        match id {
            Some(id) => self.click_track(id),
            None => self.listen_msg = Some(txt().iq_listen_no_rf.to_string()),
        }
    }

    /// The radio frequency of the track that is listened to (the rows of the table that have it are marked).
    pub(crate) fn listened_rf_hz(&self) -> Option<f64> {
        let id = self.listen_track?;
        self.tracks.iter().find(|k| k.id == id)?.rf_hz
    }

    /// The frequency of the track that is listened to (`7029,871 kHz`, or the offset for a file without a centre frequency) and the
    /// tooltip for it, for the small window; none while nothing is listened to.
    pub(crate) fn listen_badge(&self) -> Option<(String, String)> {
        let id = self.listen_track?;
        let k = self.tracks.iter().find(|k| k.id == id)?;
        let (key, hz) = match k.rf_hz {
            Some(r) => (txt().iq_listen_label, r),
            None => (txt().iq_listen_offset, k.bb_hz),
        };
        let khz = crate::iq_file::local(&format!("{:.3}", hz / 1000.0));
        Some((format!("{khz} kHz"), fill(key, &[&khz])))
    }

    /// What is wrong with the sound, in the language of the program (none while it is fine).
    pub(crate) fn listen_error_text(&self) -> Option<String> {
        Some(self.listen.as_ref()?.state().error?.text())
    }

    /// Keeps the thread of the listening in step with the picked track, the playback bar and the settings (once per frame):
    /// `device` is the output device of the setting.
    fn sync_listen(&mut self, device: &Option<String>) {
        let Some(id) = self.listen_track else {
            return;
        };
        // a track that is not there (a new run replaced them, the run was stopped before it found it): nothing to listen to
        let Some(k) = self.tracks.iter().find(|k| k.id == id) else {
            self.pick_listen(None);
            return;
        };
        let bb = k.bb_hz;
        // sound only while the playback runs at 1x and is not waiting at the frontier of the decoding (the bar stands there, the
        // sound would go on and be tuned back to the bar every second)
        let playing = self.bar.sound_wanted();
        let volume = if self.listen_muted {
            0.0
        } else {
            self.listen_set.volume
        };
        let mut want = self.listen_set;
        want.volume = volume;
        let first = self.listen.is_none();
        let l = self.listen.get_or_insert_with(|| {
            crate::iqlisten::Listen::new(self.wf.path.clone(), device.clone())
        });
        if first {
            self.listen_sent_device = device.clone();
        } else if self.listen_sent_device != *device {
            l.set_device(device.clone());
            self.listen_sent_device = device.clone();
        }
        let st = l.state();
        let off = (st.position_s - self.bar.t_s).abs() > 1.0;
        if self.listen_sent != Some((id, playing)) || (playing && st.tuned && off) {
            l.tune(bb, self.bar.t_s, playing, want);
            self.listen_sent = Some((id, playing));
            self.listen_sent_set = want;
        } else if want != self.listen_sent_set {
            l.settings(want);
            self.listen_sent_set = want;
        }
    }
}

/// Where the picture is and how a time and a frequency map to its points.
#[derive(Clone, Copy)]
struct Geo {
    pic: egui::Rect,
    horizontal: bool,
    view: WideView,
    /// How far (points) from the trace of a track a point still hits it: wider for a finger than for a mouse.
    hit_px: f32,
}

impl Geo {
    /// The point of an instant along the time axis of the picture (vertical: the later on top).
    fn t_px(&self, t: f64) -> f32 {
        let k = ((t - self.view.t0) / self.view.span_t()) as f32;
        if self.horizontal {
            self.pic.left() + k * self.pic.width()
        } else {
            self.pic.bottom() - k * self.pic.height()
        }
    }

    /// The point of a baseband frequency along the frequency axis (vertical: across, the lowest at the left; horizontal: down, the
    /// lowest on top).
    fn f_px(&self, f: f64) -> f32 {
        let k = ((f - self.view.f0) / self.view.span_f()) as f32;
        if self.horizontal {
            self.pic.top() + k * self.pic.height()
        } else {
            self.pic.left() + k * self.pic.width()
        }
    }

    /// The point of a time and a frequency in the picture.
    fn point(&self, t: f64, f: f64) -> egui::Pos2 {
        if self.horizontal {
            egui::pos2(self.t_px(t), self.f_px(f))
        } else {
            egui::pos2(self.f_px(f), self.t_px(t))
        }
    }

    /// The decoded track a point of the picture is on (within [`TRACK_HIT_PX`] across the track, inside its stretch of time), the
    /// nearest when several.
    fn track_at<'a>(
        &self,
        tracks: &'a [cw_iq::scan::TrackLine],
        p: egui::Pos2,
    ) -> Option<&'a cw_iq::scan::TrackLine> {
        let across = if self.horizontal { p.y } else { p.x };
        let t = self.t_at(p);
        tracks
            .iter()
            .filter(|k| t >= k.t_first && t <= k.t_last)
            .map(|k| (k, (self.f_px(k.bb_hz) - across).abs()))
            .filter(|(_, d)| *d <= self.hit_px)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(k, _)| k)
    }

    /// The instant at a point.
    fn t_at(&self, p: egui::Pos2) -> f64 {
        let k = if self.horizontal {
            f64::from((p.x - self.pic.left()) / self.pic.width())
        } else {
            f64::from((self.pic.bottom() - p.y) / self.pic.height())
        };
        self.view.t0 + k * self.view.span_t()
    }

    /// The baseband frequency at a point.
    fn f_at(&self, p: egui::Pos2) -> f64 {
        let k = if self.horizontal {
            f64::from((p.y - self.pic.top()) / self.pic.height())
        } else {
            f64::from((p.x - self.pic.left()) / self.pic.width())
        };
        self.view.f0 + k * self.view.span_f()
    }

    /// The part of the picture that holds the times `a..b` (a strip across the band).
    fn time_band(&self, a: f64, b: f64) -> egui::Rect {
        let (pa, pb) = (self.t_px(a), self.t_px(b));
        let (lo, hi) = (pa.min(pb), pa.max(pb));
        // a gap shorter than a point still shows
        let hi = hi.max(lo + 2.0);
        if self.horizontal {
            egui::Rect::from_min_max(
                egui::pos2(lo, self.pic.top()),
                egui::pos2(hi, self.pic.bottom()),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(self.pic.left(), lo),
                egui::pos2(self.pic.right(), hi),
            )
        }
        .intersect(self.pic)
    }

    /// The part of the picture that holds the frequencies `a..b`.
    fn freq_band(&self, a: f64, b: f64) -> egui::Rect {
        let (pa, pb) = (self.f_px(a), self.f_px(b));
        let (lo, hi) = (pa.min(pb), pa.max(pb));
        if self.horizontal {
            egui::Rect::from_min_max(
                egui::pos2(self.pic.left(), lo),
                egui::pos2(self.pic.right(), hi),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(lo, self.pic.top()),
                egui::pos2(hi, self.pic.bottom()),
            )
        }
        .intersect(self.pic)
    }
}

/// The keys of the IQ view, in the order polled.
pub const WIDE_KEYS: [egui::Key; 16] = [
    egui::Key::ArrowUp,
    egui::Key::ArrowDown,
    egui::Key::ArrowLeft,
    egui::Key::ArrowRight,
    egui::Key::PageUp,
    egui::Key::PageDown,
    egui::Key::Plus,
    egui::Key::Equals,
    egui::Key::Minus,
    egui::Key::OpenBracket,
    egui::Key::CloseBracket,
    egui::Key::Num0,
    egui::Key::Home,
    egui::Key::End,
    egui::Key::Escape,
    egui::Key::Space,
];

/// What a key does to the view (the table 4.3 of the plan; the arrows follow the screen, so in the horizontal view the time runs
/// along ← → and the frequency along ↑ ↓): `None` for a key that is not one of them.
pub fn wide_key_act(key: egui::Key, mods: egui::Modifiers, horizontal: bool) -> Option<ViewAct> {
    if mods.command || mods.alt {
        return None;
    }
    use egui::Key as K;
    let later = if horizontal {
        K::ArrowRight
    } else {
        K::ArrowUp
    };
    let earlier = if horizontal {
        K::ArrowLeft
    } else {
        K::ArrowDown
    };
    let higher = if horizontal {
        K::ArrowDown
    } else {
        K::ArrowRight
    };
    let lower = if horizontal { K::ArrowUp } else { K::ArrowLeft };
    Some(match key {
        k if k == later => ViewAct::PanTime(KEY_STEP),
        k if k == earlier => ViewAct::PanTime(-KEY_STEP),
        k if k == higher => ViewAct::PanFreq(KEY_STEP),
        k if k == lower => ViewAct::PanFreq(-KEY_STEP),
        K::PageUp => ViewAct::PanTime(PAGE_STEP),
        K::PageDown => ViewAct::PanTime(-PAGE_STEP),
        // + and - are the time on every layout (on some a plus needs Shift, on others not); the band has its own keys
        K::Plus | K::Equals => ViewAct::ZoomTime(1.0 / ZOOM_STEP),
        K::Minus => ViewAct::ZoomTime(ZOOM_STEP),
        K::CloseBracket => ViewAct::ZoomFreq(1.0 / ZOOM_STEP),
        K::OpenBracket => ViewAct::ZoomFreq(ZOOM_STEP),
        K::Num0 => ViewAct::Whole,
        K::Home => ViewAct::Start,
        K::End => ViewAct::ToCursor,
        _ => return None,
    })
}

/// Diagonal lines over `rect` (a gap in the recording), in `ink`.
fn hatch(painter: &egui::Painter, rect: egui::Rect, ink: egui::Color32) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let p = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(90));
    let step = 6.0;
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        p.line_segment(
            [
                egui::pos2(x, rect.bottom()),
                egui::pos2(x + rect.height(), rect.top()),
            ],
            egui::Stroke::new(1.0, ink),
        );
        x += step;
    }
}

/// A frequency in kHz for the row of the decoding: up to three decimals, the zeros at the end left out (`7009.8`).
fn band_khz(hz: f64) -> String {
    let s = format!("{:.3}", hz / 1000.0);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl CwApp {
    /// A live source (the capture, a WAV file) takes the window's channels: the playback of an open IQ file stops and, when it goes on,
    /// it makes the window anew first, so that no two channels with the same number meet.
    pub(crate) fn wide_detach(&mut self) {
        if let Some(w) = self.wide.as_mut() {
            w.bar.detach();
        }
    }

    /// An open IQ file is drawn as the wide-band view (not as the panel with its numbers).
    pub(crate) fn wide_view_shown(&self) -> bool {
        self.iq_panel_shown() && self.wide.is_some()
    }

    /// Starts and drops the job of the wide-band view with the file: one for each open file that is shown.
    pub(crate) fn wide_sync(&mut self) {
        let path = self.iq_file.as_ref().and_then(|o| o.path.clone());
        match (&self.wide, path) {
            (Some(w), Some(p)) if w.wf.path == p => {}
            (_, Some(p)) if self.iq_panel_shown() => {
                let threads = std::thread::available_parallelism()
                    .map_or(1, |n| n.get().saturating_sub(1).clamp(1, 4));
                let mut ui = WideUi::new(p, self.wide_cache.clone(), threads);
                // the data of the file start closed (they covered the picture); open when the file does not say its centre
                // frequency, because the field to type it is there
                ui.info_open = self
                    .iq_file
                    .as_ref()
                    .is_some_and(|o| o.center_hz().is_none());
                if let Some(pre) = self.wide_preset.take() {
                    if let Some(open) = pre.info_open {
                        ui.info_open = open;
                    }
                    ui.wf.plane = if pre.peak { Plane::Peak } else { Plane::Mean };
                    if let Some(c) = pre.cursor {
                        ui.wf.cursor_s = c;
                        ui.wf.follow = false;
                    }
                    ui.preset_view = pre.view;
                    ui.preset_wait = pre.wait_pct;
                    ui.auto_decode = pre.decode;
                }
                self.wide = Some(ui);
            }
            (_, None) => self.wide = None,
            _ => {}
        }
        if self.iq_file.is_none() {
            self.wide = None;
        }
        self.iq_mode_sync();
    }

    /// An IQ file is read in the "All" view: the bar, the table and the cards are those of many signals, not only the highlight of the
    /// button. What was chosen before comes back when the file closes (or a live source takes the window); the area and the profile
    /// are not touched.
    fn iq_mode_sync(&mut self) {
        if self.wide_view_shown() {
            if self.mode_before_iq.is_none() {
                self.mode_before_iq = Some((self.mode, self.extra.rtty_enabled));
            }
            if self.mode != ModeChoice::Multi || self.extra.rtty_enabled {
                self.set_mode(ModeChoice::Multi);
            }
            // the lines of the text carry the UTC of the file when it says when it began (else the time from its start)
            if self.iq_anchor_set.is_none() {
                let start = self.iq_file.as_ref().and_then(|o| o.info.start_unix);
                self.utc_anchor = start.map(Into::into);
                self.iq_anchor_set = Some(start);
            }
        } else {
            if let Some(set) = self.iq_anchor_set.take() {
                if self.utc_anchor == set.map(Into::into) {
                    self.utc_anchor = None;
                }
            }
            self.iq_mode_back();
        }
    }

    fn iq_mode_back(&mut self) {
        if let Some((mode, rtty)) = self.mode_before_iq.take() {
            if self.band_shown() {
                // the last table of the band mode came back by "Undo": the choice of before the file waits under it, nothing takes it away
                self.mode = mode;
                self.extra.rtty_enabled = rtty;
                self.pending_mode_send = true;
            } else if rtty {
                self.set_rtty(true);
            } else {
                self.set_mode(mode);
            }
        }
    }

    /// For a screenshot run with an IQ file: the shot waits until the index is built (or as far as the run asked) and the detail of
    /// the view is in.
    pub(crate) fn wide_shot_ready(&self) -> bool {
        let Some(w) = self.wide.as_ref() else {
            return self.wide_preset.is_none();
        };
        if w.auto_decode
            && !(w
                .bar
                .view()
                .is_some_and(|v| v.phase == crate::iqrun::RunPhase::Done)
                && w.bar.t_s > 0.0)
        {
            return false;
        }
        let snap = w.wf.snapshot();
        let pct = snap.done_frames as f64 * 100.0 / snap.total_frames.max(1) as f64;
        match self.wide_preset.as_ref().and_then(|p| p.wait_pct) {
            Some(p) => snap.phase == Phase::Building && pct >= p || snap.phase != Phase::Building,
            None => {
                snap.phase != Phase::Building
                    && snap.meta.is_some()
                    && !w.wf.detail_running()
                    && w.wf.drawn().is_some_and(|d| {
                        d.grid.exact || w.wf.view.span_t() > cw_iq::pyramid::LIVE_MAX_S
                    })
                    || matches!(snap.phase, Phase::Failed(_))
            }
        }
    }

    /// The extent of the open file for the axes: from the pyramid when it is there, else from the header.
    pub(crate) fn wide_extent(&self, snap: &Snapshot) -> Option<Extent> {
        let open = self.iq_file.as_ref()?;
        let center = open.center_hz();
        Some(match &snap.meta {
            Some(m) => Extent::of(&m.geometry, center),
            None => {
                let fs = f64::from(open.info.sample_rate);
                Extent {
                    duration_s: open.info.duration_s,
                    fs_hz: fs,
                    usable_hz: 0.48 * fs,
                    center_hz: center,
                    start_unix: open.info.start_unix,
                }
            }
        })
    }

    /// Does what a key or a button asks of the view; a move stops the following, "to the cursor" starts it, a zoom of the time while
    /// the playback runs and the view follows keeps it (about the marker).
    pub(crate) fn wide_act(&mut self, act: ViewAct, now_s: f64) {
        let Some(snap) = self.wide.as_ref().map(|w| w.wf.snapshot()) else {
            return;
        };
        let Some(e) = self.wide_extent(&snap) else {
            return;
        };
        let Some(w) = self.wide.as_mut() else {
            return;
        };
        // a zoom of the time while the playback runs and the view follows the marker is made about the marker (it stays where it is on
        // the screen) and keeps the following; any other move stops the following, "to the marker" starts it
        let following_zoom = matches!(act, ViewAct::ZoomTime(_)) && w.wf.follow && w.bar.playing;
        if let (true, ViewAct::ZoomTime(k)) = (following_zoom, act) {
            let v = w.wf.view;
            let anchor = ((w.wf.cursor_s - v.t0) / v.span_t()).clamp(0.0, 1.0);
            w.wf.view = v.zoom_time(k, anchor, &e);
        } else {
            w.wf.view = w.wf.view.act(act, w.wf.cursor_s, &e);
        }
        w.wf.follow = FOLLOW_AVAILABLE && (following_zoom || matches!(act, ViewAct::ToCursor));
        w.wf.view_changed(now_s);
    }

    /// The keys of the IQ view; `true` when the key was one of them (the tuning and the speed keys do nothing in this view).
    pub(crate) fn wide_key(&mut self, key: egui::Key, mods: egui::Modifiers, now_s: f64) -> bool {
        if !self.wide_view_shown() {
            return false;
        }
        if key == egui::Key::Escape {
            // Esc stops the build of the index, or else the detail being computed; with neither it is not the view's key
            let Some(w) = self.wide.as_mut() else {
                return false;
            };
            if w.wf.snapshot().phase == Phase::Building {
                w.wf.cancel_build();
                return true;
            }
            if w.wf.detail_running() {
                w.wf.cancel_detail();
                return true;
            }
            if w.listen_track.is_some() {
                w.pick_listen(None);
                return true;
            }
            return false;
        }
        if key == egui::Key::Space {
            // the playback of the decoded text: the same as the button
            if mods.command || mods.alt || mods.shift {
                return false;
            }
            if let Some(w) = self.wide.as_mut() {
                w.bar.toggle_requested = true;
            }
            return true;
        }
        match wide_key_act(key, mods, self.wf_horizontal()) {
            Some(a) => {
                self.wide_act(a, now_s);
                true
            }
            None => false,
        }
    }

    /// The view as the panel of the waterfall: the picture with its axes and the map, the bar with the controls under it.
    pub(crate) fn wide_panel(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        let (all, _) = ui.allocate_exact_size(
            egui::vec2(avail.x.max(50.0), avail.y.max(0.0)),
            egui::Sense::hover(),
        );
        // the row of the decoding is under the bar of the view (T43.4c); a very short panel has none
        let run_h = if all.height() >= 160.0 {
            CONTROL_ROW_H
        } else {
            0.0
        };
        // the listening to a track has a row of its own under the row of the decoding, that wraps on a narrow window (the error
        // of the sound goes to a line of its own)
        let listen_h = match self.wide.as_ref() {
            Some(w) if run_h > 0.0 && w.listen_track.is_some() => {
                let rows = listen_row_count(all.width(), w.listen_error_text().is_some());
                rows as f32 * LISTEN_ROW_H + 4.0
            }
            _ => 0.0,
        };
        let rows_h = run_h + listen_h;
        let pic_h = if run_h > 0.0 {
            (all.height() - rows_h - CONTROL_ROW_H).max(0.0)
        } else {
            picture_and_bar(all.height()).0
        };
        let whole = egui::Rect::from_min_size(all.min, egui::vec2(all.width(), pic_h));
        let bar = egui::Rect::from_min_size(
            egui::pos2(all.left(), all.top() + pic_h),
            egui::vec2(all.width(), all.height() - run_h - listen_h - pic_h),
        );
        let run = egui::Rect::from_min_size(
            egui::pos2(all.left(), all.bottom() - run_h - listen_h),
            egui::vec2(all.width(), run_h),
        );
        let listen = egui::Rect::from_min_size(
            egui::pos2(all.left(), all.bottom() - listen_h),
            egui::vec2(all.width(), listen_h),
        );
        self.wide_picture(ui, whole);
        // the rows are drawn beside the layout: one that is a little higher than its place must not make the panel higher, which then grew with
        // every frame until it left no line of text under the picture (B2 of the second UX review)
        let mut rows = ui.new_child(egui::UiBuilder::new().max_rect(all));
        self.wide_bar(&mut rows, bar);
        if run_h > 0.0 {
            self.wide_run_bar(&mut rows, run);
        }
        if listen_h > 0.0 {
            self.wide_listen_row(&mut rows, listen);
        }
        self.wf_anchor = all.left_bottom();
    }

    fn wide_look_key(&self, serial: u64, horizontal: bool, offset: f32) -> TexKey {
        TexKey {
            serial,
            look: self.extra.wf_look.clone(),
            range: self.extra.wf_range_db.to_bits(),
            auto: self.extra.wf_auto,
            horizontal,
            amber: self.theme.wf_amber.is_some(),
            smooth: self.extra.wf_smooth_image,
            bloom: self.extra.wf_bloom,
            offset: offset.to_bits(),
        }
    }

    fn wide_picture(&mut self, ui: &mut egui::Ui, whole: egui::Rect) {
        let now = ui.input(|i| i.time);
        let horizontal = self.wf_horizontal();
        let style = self.wf_style();
        let ground = egui::Color32::from_rgb(style.bg[0], style.bg[1], style.bg[2]);
        let painter = ui.painter_at(whole);
        let Some(snap) = self.wide.as_ref().map(|w| w.wf.snapshot()) else {
            return;
        };
        let Some(ext) = self.wide_extent(&snap) else {
            return;
        };
        // the rectangles: the picture, the map, the strips of the axes
        let thin = whole.height() < MAP_THIN_BELOW_H;
        let map_t = if thin { 16.0 } else { MAP_T };
        let axis_w = AXIS_W.min(whole.width() * 0.25);
        let (pic, map, tstrip, fstrip) = if horizontal {
            let pic_left = whole.left() + axis_w;
            let bottom_axis = AXIS_H;
            let map = egui::Rect::from_min_max(
                egui::pos2(pic_left, whole.bottom() - map_t),
                egui::pos2(whole.right(), whole.bottom()),
            );
            let pic = egui::Rect::from_min_max(
                egui::pos2(pic_left, whole.top()),
                egui::pos2(
                    whole.right(),
                    (map.top() - MAP_GAP - bottom_axis).max(whole.top() + 20.0),
                ),
            );
            let tstrip = egui::Rect::from_min_max(
                pic.left_bottom(),
                egui::pos2(pic.right(), pic.bottom() + bottom_axis),
            );
            let fstrip =
                egui::Rect::from_min_max(whole.left_top(), egui::pos2(pic_left, pic.bottom()));
            (pic, map, tstrip, fstrip)
        } else {
            let pic_left = whole.left() + axis_w;
            let map = egui::Rect::from_min_max(
                egui::pos2(whole.right() - map_t, whole.top()),
                egui::pos2(whole.right(), whole.bottom() - AXIS_H),
            );
            let pic = egui::Rect::from_min_max(
                egui::pos2(pic_left, whole.top()),
                egui::pos2(
                    (map.left() - MAP_GAP).max(pic_left + 40.0),
                    whole.bottom() - AXIS_H,
                ),
            );
            let tstrip =
                egui::Rect::from_min_max(whole.left_top(), egui::pos2(pic_left, pic.bottom()));
            let fstrip = egui::Rect::from_min_max(
                pic.left_bottom(),
                egui::pos2(pic.right(), whole.bottom()),
            );
            (pic, map, tstrip, fstrip)
        };
        if !pic.is_positive() {
            return;
        }
        // the ground of the look is under the picture and the map only; the strips of the axes stay the panel's own ground (light in
        // the light theme, as in the audio waterfall), so their dark text is read
        painter.rect_filled(pic, 0.0, ground);
        if let Some(w) = self.wide.as_mut() {
            w.pic_rect = pic;
            w.map_rect = map;
        }
        let mut view_changed = false;
        {
            let Some(w) = self.wide.as_mut() else { return };
            if !w.wf.initialised {
                w.wf.view = WideView::whole(&ext);
                if let Some([t0, t1, f0, f1]) = w.preset_view {
                    w.wf.view = WideView { t0, t1, f0, f1 }.clamped(&ext);
                    w.wf.follow = false;
                }
                w.wf.initialised = true;
                view_changed = true;
            }
            // the file may have been described again (the typed centre changes only the axis, not the limits)
            let clamped = w.wf.view.clamped(&ext);
            if clamped != w.wf.view {
                w.wf.view = clamped;
                view_changed = true;
            }
            if w.wf.follow && !w.wf.drag {
                let f = w.wf.view.following(w.wf.cursor_s, &ext);
                if f != w.wf.view {
                    w.wf.view = f;
                    view_changed = true;
                }
            }
            if view_changed {
                w.wf.view_changed(now);
            }
        }
        // the grid of the picture and of the map
        let ppp = ui.pixels_per_point();
        let px_long = |len: f32| ((len * ppp).round() as usize).clamp(8, 2048);
        let (px_t, px_f) = if horizontal {
            (px_long(pic.width()), px_long(pic.height()))
        } else {
            (px_long(pic.height()), px_long(pic.width()))
        };
        let mp_t = px_long(if horizontal {
            map.width()
        } else {
            map.height()
        });
        // the map shows how busy a moment is, so it needs a fine grid in frequency (about 190 Hz a column)
        let mp_f = 512;
        let _ = ppp;
        let (changed, offset) = match self.wide.as_mut() {
            Some(w) => {
                let c = w.wf.refresh(&snap, px_t, px_f, now);
                w.wf.refresh_map(&snap, &ext, mp_t, mp_f, now);
                (c, snap.meta.as_ref().map_or(-200.0, |m| m.offset_db))
            }
            None => return,
        };
        let _ = changed;
        self.wide_textures(ui, offset, horizontal, &style);
        let ctx = ui.ctx().clone();
        let busy = snap.phase == Phase::Building
            || self.wide.as_ref().is_some_and(|w| w.wf.detail_running());
        if self
            .wide
            .as_ref()
            .is_some_and(|w| w.wf.waits_for_the_store())
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(15));
        } else if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        } else if let Some(w) = self.wide.as_ref() {
            // the picture is not exact and its detail waits for the view to rest: a frame is wanted then even if the pointer did
            // not move (a key moved the view)
            if let Some(wait) = w.wf.detail_wait(&snap, now) {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.02));
            }
        }
        // the picture
        let level: u32 = self.extra.wf_brightness_pct.min(100);
        let tint = self.theme.wf_tint;
        let scale = |c: u8| (u32::from(c) * level / 100) as u8;
        let col = egui::Color32::from_rgb(scale(tint.r()), scale(tint.g()), scale(tint.b()));
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let (view, cursor_s, follow, plane) = match self.wide.as_ref() {
            Some(w) => (w.wf.view, w.wf.cursor_s, w.wf.follow, w.wf.plane),
            None => return,
        };
        let _ = (follow, plane);
        // a finger is wider than a mouse pointer: once a touch was seen the trace of a track is hit from further away
        if ui.input(|i| i.any_touches()) {
            if let Some(w) = self.wide.as_mut() {
                w.touch_seen = true;
            }
        }
        let touch = self.wide.as_ref().is_some_and(|w| w.touch_seen);
        let geo = Geo {
            pic,
            horizontal,
            view,
            hit_px: if touch {
                TRACK_HIT_TOUCH_PX
            } else {
                TRACK_HIT_PX
            },
        };
        if let Some(t) = self.wide.as_ref().and_then(|w| w.tex.as_ref()) {
            let clipped = painter.with_clip_rect(pic);
            clipped.image(t.handle.id(), pic, uv, col);
            if let Some(g) = &t.glow {
                clipped.image(g.id(), pic, uv, egui::Color32::from_white_alpha(90));
            }
        }
        if style.crt {
            self.paint_crt(&painter, pic);
        }
        // outside the usable band: dimmed
        let dim = egui::Color32::from_black_alpha(110);
        let below = geo.freq_band(-ext.fs_hz, -ext.usable_hz);
        let above = geo.freq_band(ext.usable_hz, ext.fs_hz);
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| pic.contains(*p));
        let mut tip: Option<String> = None;
        for r in [below, above] {
            if r.width() > 0.5 && r.height() > 0.5 {
                painter.rect_filled(r, 0.0, dim);
                if pointer.is_some_and(|p| r.contains(p)) {
                    tip = Some(txt().wide_unusable_tip.to_string());
                }
            }
        }
        // gaps and the zeros at the edges of the recording: hatched, with their text under the pointer
        if let Some(meta) = &snap.meta {
            let fs = f64::from(meta.geometry.sample_rate);
            let mut zones: Vec<(f64, f64, bool)> = Vec::new();
            let st = &meta.stats;
            if st.lead_pad_frames > 0 {
                zones.push((0.0, st.lead_pad_frames as f64 / fs, true));
            }
            for g in &st.gaps {
                zones.push((g.t_s, g.t_s + g.frames as f64 / fs, false));
            }
            if st.trail_pad_frames > 0 {
                zones.push((
                    ext.duration_s - st.trail_pad_frames as f64 / fs,
                    ext.duration_s,
                    true,
                ));
            }
            for (a, b, pad) in zones {
                if b < view.t0 || a > view.t1 {
                    continue;
                }
                let r = geo.time_band(a, b);
                let thick = if horizontal { r.width() } else { r.height() };
                if thick < cw_iq::wideview::HATCH_MIN_PX {
                    // a thin gap: one line in the colour of warnings (a hatch of a thin strip is a dotted line like a grid line)
                    let m = r.center();
                    let (p1, p2) = if horizontal {
                        (egui::pos2(m.x, pic.top()), egui::pos2(m.x, pic.bottom()))
                    } else {
                        (egui::pos2(pic.left(), m.y), egui::pos2(pic.right(), m.y))
                    };
                    // dashed and thin: a continuous orange line is the cursor's
                    painter.extend(egui::Shape::dashed_line(
                        &[p1, p2],
                        egui::Stroke::new(1.0, self.theme.warn),
                        4.0,
                        3.0,
                    ));
                } else {
                    hatch(&painter, r, ink.gamma_multiply(0.55));
                }
                if pointer.is_some_and(|p| r.expand(2.0).contains(p)) {
                    let secs =
                        crate::settings_ui::decimal_text(b - a, if b - a < 10.0 { 1 } else { 0 });
                    tip = Some(fill(
                        if pad {
                            txt().wide_pad_tip
                        } else {
                            txt().wide_gap_tip
                        },
                        &[&secs],
                    ));
                }
            }
        }
        self.wide_axes(ui, &painter, &geo, tstrip, fstrip, &ext);
        // the decoded tracks: a thin line along the time of each, beside its signal (not over it), cut to the chosen stretch; the
        // tracks outside the choice (its band, its time) are grey
        if let Some(w) = self.wide.as_ref() {
            let clipped = painter.with_clip_rect(pic);
            let from = crate::iqbar::parse_time(&w.bar.from_text).ok().flatten();
            let to = crate::iqbar::parse_time(&w.bar.to_text).ok().flatten();
            let band = w.bar.band_hz;
            let chosen = from.is_some() || to.is_some() || band.is_some();
            let side = if geo.horizontal {
                egui::vec2(0.0, 4.0)
            } else {
                egui::vec2(4.0, 0.0)
            };
            let hover_id = ui
                .input(|i| i.pointer.hover_pos())
                .filter(|p| pic.contains(*p))
                .and_then(|p| geo.track_at(&w.tracks, p))
                .map(|k| k.id);
            for k in &w.tracks {
                if k.t_last < view.t0
                    || k.t_first > view.t1
                    || k.bb_hz < view.f0
                    || k.bb_hz > view.f1
                {
                    continue;
                }
                let (lo, hi) = (from.unwrap_or(0.0), to.unwrap_or(f64::INFINITY));
                let in_band = band.is_none_or(|(a, b)| k.bb_hz >= a && k.bb_hz <= b);
                let inside = in_band && k.t_last >= lo && k.t_first <= hi;
                let (ta, tb) = if chosen && inside {
                    (k.t_first.max(lo), k.t_last.min(hi))
                } else {
                    (k.t_first, k.t_last)
                };
                let a = geo.point(ta.max(view.t0), k.bb_hz) + side;
                let b = geo.point(tb.min(view.t1), k.bb_hz) + side;
                let colour = if chosen && !inside {
                    self.theme.text_dim.gamma_multiply(0.7)
                } else {
                    self.theme.wf_label.gamma_multiply(0.75)
                };
                // the track that is listened to has a thick yellow trace (as on the page); the one under the pointer a thicker one
                let heard = w.listen_track == Some(k.id);
                let hovered = hover_id == Some(k.id);
                let (shade, line) = if heard {
                    (6.0, 4.0)
                } else if hovered {
                    (3.5, 2.0)
                } else {
                    (2.5, 1.0)
                };
                let colour = if heard { LISTEN_COLOUR } else { colour };
                clipped.line_segment(
                    [a, b],
                    egui::Stroke::new(shade, egui::Color32::from_black_alpha(80)),
                );
                clipped.line_segment([a, b], egui::Stroke::new(line, colour));
            }
        }
        // the selection to decode: the stretch of the fields and the band, and the one being drawn
        if let Some(w) = self.wide.as_ref() {
            let clipped = painter.with_clip_rect(pic);
            let from = crate::iqbar::parse_time(&w.bar.from_text).ok().flatten();
            let to = crate::iqbar::parse_time(&w.bar.to_text).ok().flatten();
            let band = w.bar.band_hz;
            let mut rect = None;
            if from.is_some() || to.is_some() || band.is_some() {
                let (t0, t1) = (from.unwrap_or(0.0), to.unwrap_or(ext.duration_s));
                let (f0, f1) = band.unwrap_or((view.f0, view.f1));
                rect = Some(geo.time_band(t0, t1).intersect(geo.freq_band(f0, f1)));
            }
            if let (Some(a), Some(b)) = (w.sel_from, resp_pos(ui)) {
                rect = Some(egui::Rect::from_two_pos(a, b).intersect(pic));
            }
            if let Some(r) = rect.filter(|r| r.is_positive()) {
                clipped.rect_filled(r, 0.0, self.theme.wf_label.gamma_multiply(0.12));
                clipped.rect_stroke(
                    r,
                    0.0,
                    egui::Stroke::new(1.5, self.theme.wf_label),
                    egui::StrokeKind::Inside,
                );
            }
        }
        // the cursor
        if cursor_s >= view.t0 && cursor_s <= view.t1 {
            let p = geo.t_px(cursor_s);
            let (a, b) = if horizontal {
                (egui::pos2(p, pic.top()), egui::pos2(p, pic.bottom()))
            } else {
                (egui::pos2(pic.left(), p), egui::pos2(pic.right(), p))
            };
            painter.line_segment(
                [a, b],
                egui::Stroke::new(3.5, egui::Color32::from_black_alpha(130)),
            );
            painter.line_segment([a, b], egui::Stroke::new(1.5, self.theme.wf_label));
            // a marker on the time axis
            let tri = if horizontal {
                vec![
                    egui::pos2(p - 4.0, tstrip.top()),
                    egui::pos2(p + 4.0, tstrip.top()),
                    egui::pos2(p, tstrip.top() + 6.0),
                ]
            } else {
                vec![
                    egui::pos2(tstrip.right(), p - 4.0),
                    egui::pos2(tstrip.right(), p + 4.0),
                    egui::pos2(tstrip.right() - 6.0, p),
                ]
            };
            ui.painter_at(tstrip.expand(8.0))
                .add(egui::Shape::convex_polygon(
                    tri,
                    self.theme.wf_label,
                    egui::Stroke::NONE,
                ));
        }
        // the picture takes the pointer first; the button "Cancel" of the state of the job is registered after it, so it is the
        // one on top where the two meet (a click on it must not reach the picture)
        let resp = ui.interact(
            pic,
            egui::Id::unique(("wide-pic", self.wf_panel_epoch)),
            egui::Sense::click_and_drag(),
        );
        // the indicator and the state of the job, over the top left corner
        self.wide_status(ui, &painter, pic, &snap, &ext, cursor_s, ink, backing);
        self.wide_pointer(ui, &resp, &geo, &ext, now);
        if let Some(p) = resp.hover_pos() {
            let f = geo.f_at(p);
            let t = geo.t_at(p);
            let step = 1.0;
            let mut text = format!(
                "{} kHz · {}",
                crate::iq_file::local(&freq_label(f, ext.center_hz, step)),
                clock_text(t.clamp(0.0, ext.duration_s), ext.start_unix)
            );
            if let Some(tp) = &tip {
                text = format!("{text} · {tp}");
            }
            if let Some(k) = self.wide.as_ref().and_then(|w| geo.track_at(&w.tracks, p)) {
                text = format!(
                    "{text} · {} kHz · SNR {:.0} dB · {}",
                    crate::iq_file::local(&freq_label(k.bb_hz, ext.center_hz, step)),
                    k.snr_db_mean,
                    txt().iq_listen_hover
                );
            }
            let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), ink);
            let mut at = p + egui::vec2(14.0, -22.0);
            if at.x + galley.size().x + 6.0 > pic.right() {
                at.x = p.x - 14.0 - galley.size().x;
            }
            at.y =
                at.y.clamp(pic.top() + 2.0, pic.bottom() - galley.size().y - 4.0);
            painter.rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(3.0, 1.0)),
                2.0,
                backing,
            );
            painter.galley(at, galley, ink);
        }
        if let Some(w) = self.wide.as_mut() {
            w.hover = resp.hover_pos();
        }
        // the help of the picture: when the pointer rests, in the top right corner of the picture (a tooltip at the pointer would
        // cover the axes and the buttons)
        if resp.hovered() {
            let rested = ui.input(|i| i.pointer.time_since_last_movement()) >= 1.5;
            if rested {
                let galley = painter.layout(
                    if self.wide.as_ref().is_some_and(|w| !w.tracks.is_empty()) {
                        format!("{} {}", txt().wide_view_tip, txt().wide_view_tip_track)
                    } else {
                        txt().wide_view_tip.to_string()
                    },
                    egui::FontId::proportional(12.0),
                    ink,
                    (pic.width() * 0.6).min(440.0),
                );
                // at the bottom right: the top of the picture (the newest rows, the axes) stays uncovered
                let at = egui::pos2(
                    pic.right() - galley.size().x - 10.0,
                    pic.bottom() - galley.size().y - 10.0,
                );
                painter.rect_filled(
                    egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(5.0, 3.0)),
                    3.0,
                    backing,
                );
                painter.galley(at, galley, ink);
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(1600));
            }
        }
        self.wide_map(ui, map, &geo, &ext, &snap, now);
        // the notes at the bottom left, one above the other
        let mut notes: Vec<&str> = Vec::new();
        if let Some(open) = self.iq_file.as_ref() {
            if open.center_hz().is_none() {
                notes.push(txt().wide_center_unknown);
            }
        }
        if snap.phase != Phase::Building {
            // the index is not kept for the next time, and the reason that is true
            match snap.memory_why {
                Some(MemWhy::Folder) => notes.push(txt().wide_mem_note),
                Some(MemWhy::Busy) => notes.push(txt().wide_busy_note),
                None => {}
            }
        }
        let mut y = pic.bottom() - 8.0;
        for text in notes {
            y = self.wide_note(&painter, pic, y, text, ink, backing);
        }
    }

    /// A note at the bottom left of the picture whose bottom edge is at `bottom`; returns the top edge for the next note.
    fn wide_note(
        &self,
        painter: &egui::Painter,
        pic: egui::Rect,
        bottom: f32,
        text: &str,
        ink: egui::Color32,
        backing: egui::Color32,
    ) -> f32 {
        let galley =
            painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), ink);
        let at = egui::pos2(pic.left() + 6.0, bottom - galley.size().y);
        painter.rect_filled(
            egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(4.0, 2.0)),
            3.0,
            backing,
        );
        let top = at.y - 6.0;
        painter.galley(at, galley, ink);
        top
    }

    /// Makes the textures of the picture and of the map when what they depend on changed.
    fn wide_textures(
        &mut self,
        ui: &egui::Ui,
        offset: f32,
        horizontal: bool,
        style: &crate::waterfall_look::Style,
    ) {
        let amber = self.theme.wf_amber;
        let (range, auto) = (self.extra.wf_range_db, self.extra.wf_auto);
        let options = if self.extra.wf_smooth_image {
            egui::TextureOptions::LINEAR
        } else {
            egui::TextureOptions::NEAREST
        };
        let ctx = ui.ctx().clone();
        let span_f = self.wide.as_ref().map_or(0.0, |w| w.wf.view.span_f());
        let bloom = self.extra.wf_bloom;
        let make = |grid: &cw_iq::pyramid::Grid,
                    serial: u64,
                    slot: &mut Option<Tex>,
                    name: &str,
                    key: TexKey,
                    is_map: bool| {
            if slot.as_ref().is_some_and(|t| t.key == key) {
                return;
            }
            // a pixel wider than 50 Hz: the thin tracks are widened by a pixel (T43.3e)
            let widen = span_f / grid.w.max(1) as f64 > cw_iq::wideview::WIDEN_ABOVE_HZ_PER_PX;
            let options = if widen {
                egui::TextureOptions::NEAREST
            } else {
                options
            };
            let (w, h, rgba) = if is_map {
                crate::wide_wf::map_rgba(grid, offset, style, horizontal)
            } else {
                grid_rgba(grid, offset, range, auto, style, horizontal, widen)
            };
            let image = crate::waterfall::color_image(w, h, &rgba, amber);
            // the glow of the picture, as in the audio waterfall (not on a light look, not on the map)
            let halo = (!is_map && bloom && !style.light).then(|| {
                let halo = crate::waterfall::bloom_rgba(w, h, &rgba);
                crate::waterfall::color_image(w, h, &halo, amber)
            });
            let _ = serial;
            match slot {
                Some(t) => {
                    t.handle.set(image, options);
                    match (halo, &mut t.glow) {
                        (Some(h), Some(g)) => g.set(h, options),
                        (Some(h), None) => {
                            t.glow = Some(ctx.load_texture(format!("{name}-glow"), h, options));
                        }
                        (None, _) => t.glow = None,
                    }
                    t.key = key;
                }
                None => {
                    *slot = Some(Tex {
                        handle: ctx.load_texture(name, image, options),
                        glow: halo.map(|h| ctx.load_texture(format!("{name}-glow"), h, options)),
                        key,
                    });
                }
            }
        };
        let key_of = |this: &Self, serial: u64| this.wide_look_key(serial, horizontal, offset);
        let (main, map) = match self.wide.as_ref() {
            Some(w) => (
                w.wf.drawn().map(|d| (d.grid.clone(), d.serial)),
                w.wf.map_grid().map(|(g, s)| (g.clone(), s)),
            ),
            None => return,
        };
        let main_key = main.as_ref().map(|(_, s)| key_of(self, *s));
        let map_key = map.as_ref().map(|(_, s)| key_of(self, *s));
        let Some(w) = self.wide.as_mut() else { return };
        if let (Some((g, s)), Some(k)) = (&main, main_key) {
            make(g, *s, &mut w.tex, "wide-waterfall", k, false);
        }
        if let (Some((g, s)), Some(k)) = (&map, map_key) {
            make(g, *s, &mut w.map_tex, "wide-map", k, true);
        }
    }

    /// The axes: the frequency in kHz of the radio frequency and the time in UTC (or from the start).
    fn wide_axes(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        geo: &Geo,
        tstrip: egui::Rect,
        fstrip: egui::Rect,
        ext: &Extent,
    ) {
        // the strips of the axes are the panel's own ground: the text of the theme
        let dim = self.theme.text;
        let font = egui::FontId::proportional(12.0);
        let measure = |t: &str| {
            ui.painter()
                .layout_no_wrap(t.to_string(), font.clone(), dim)
                .size()
        };
        let v = geo.view;
        let horizontal = geo.horizontal;
        // frequency
        let sample = |s: f64| {
            let f = v.f1.min(ext.fs_hz / 2.0);
            crate::iq_file::local(&freq_label(f, ext.center_hz, s))
        };
        let f_len = if horizontal {
            geo.pic.height()
        } else {
            geo.pic.width()
        };
        let f_label = |s: f64| {
            if horizontal {
                measure(&sample(s)).y
            } else {
                measure(&format!("{} kHz", sample(s))).x
            }
        };
        let fstep = pick_step(&freq_steps_hz(), v.span_f(), f_len, f_label, 14.0);
        let ticks = freq_ticks(v.f0, v.f1, ext.center_hz, fstep);
        let n = ticks.len();
        for (i, f) in ticks.into_iter().enumerate() {
            let p = geo.f_px(f);
            let mut text = crate::iq_file::local(&freq_label(f, ext.center_hz, fstep));
            if i + 1 == n {
                text = format!("{text} kHz");
            }
            let stroke = egui::Stroke::new(1.0, dim);
            // a faint line over the picture: the eye goes from a track to its number (T43.3e)
            let faint = egui::Stroke::new(1.0, dim.gamma_multiply(0.14));
            if horizontal {
                painter.line_segment(
                    [
                        egui::pos2(geo.pic.left(), p),
                        egui::pos2(geo.pic.right(), p),
                    ],
                    faint,
                );
            } else {
                painter.line_segment(
                    [
                        egui::pos2(p, geo.pic.top()),
                        egui::pos2(p, geo.pic.bottom()),
                    ],
                    faint,
                );
            }
            if horizontal {
                painter.line_segment(
                    [
                        egui::pos2(fstrip.right() - 4.0, p),
                        egui::pos2(fstrip.right(), p),
                    ],
                    stroke,
                );
                let hh = measure(&text).y * 0.5;
                let py = p.clamp(fstrip.top() + hh, fstrip.bottom() - hh);
                painter.text(
                    egui::pos2(fstrip.right() - 6.0, py),
                    egui::Align2::RIGHT_CENTER,
                    text,
                    font.clone(),
                    dim,
                );
            } else {
                painter.line_segment(
                    [
                        egui::pos2(p, fstrip.top()),
                        egui::pos2(p, fstrip.top() + 4.0),
                    ],
                    stroke,
                );
                let w = measure(&text).x;
                let align = if p + w * 0.5 > fstrip.right() {
                    egui::Align2::RIGHT_TOP
                } else if p - w * 0.5 < fstrip.left() {
                    egui::Align2::LEFT_TOP
                } else {
                    egui::Align2::CENTER_TOP
                };
                painter.text(
                    egui::pos2(p, fstrip.top() + 5.0),
                    align,
                    text,
                    font.clone(),
                    dim,
                );
            }
        }
        // the kHz between the labels, when they are at least 8 px apart
        if fstep >= 2000.0 && 1000.0 / v.span_f() * f64::from(f_len) >= 8.0 {
            for f in freq_ticks(v.f0, v.f1, ext.center_hz, 1000.0) {
                let p = geo.f_px(f);
                let (a, b) = if horizontal {
                    (
                        egui::pos2(fstrip.right() - 3.0, p),
                        egui::pos2(fstrip.right(), p),
                    )
                } else {
                    (
                        egui::pos2(p, fstrip.top()),
                        egui::pos2(p, fstrip.top() + 3.0),
                    )
                };
                painter.line_segment([a, b], egui::Stroke::new(1.0, dim.gamma_multiply(0.6)));
            }
        }
        // time
        let t_len = if horizontal {
            geo.pic.width()
        } else {
            geo.pic.height()
        };
        let t_label = |s: f64| {
            let t = time_label(v.t1, s, ext.start_unix);
            if horizontal {
                measure(&t).x
            } else {
                measure(&t).y
            }
        };
        let tstep = pick_step(&TIME_STEPS_S, v.span_t(), t_len, t_label, 14.0);
        for t in time_ticks(v.t0, v.t1, ext.start_unix, tstep) {
            if t < 0.0 || t > ext.duration_s {
                continue;
            }
            let p = geo.t_px(t);
            let text = time_label(t, tstep, ext.start_unix);
            let stroke = egui::Stroke::new(1.0, dim);
            if horizontal {
                painter.line_segment(
                    [
                        egui::pos2(p, tstrip.top()),
                        egui::pos2(p, tstrip.top() + 4.0),
                    ],
                    stroke,
                );
                // the first and the last label keep inside the strip (the last one was cut at the edge of the window)
                let w = measure(&text).x;
                let align = if p + w * 0.5 > tstrip.right() {
                    egui::Align2::RIGHT_TOP
                } else if p - w * 0.5 < tstrip.left() {
                    egui::Align2::LEFT_TOP
                } else {
                    egui::Align2::CENTER_TOP
                };
                painter.text(
                    egui::pos2(p, tstrip.top() + 5.0),
                    align,
                    text,
                    font.clone(),
                    dim,
                );
            } else {
                painter.line_segment(
                    [
                        egui::pos2(tstrip.right() - 4.0, p),
                        egui::pos2(tstrip.right(), p),
                    ],
                    stroke,
                );
                let hh = measure(&text).y * 0.5;
                let py = p.clamp(tstrip.top() + hh, tstrip.bottom() - hh);
                painter.text(
                    egui::pos2(tstrip.right() - 6.0, py),
                    egui::Align2::RIGHT_CENTER,
                    text,
                    font.clone(),
                    dim,
                );
            }
        }
    }

    /// The indicator of the cursor and the state of the job, at the top left of the picture.
    #[allow(clippy::too_many_arguments)]
    fn wide_status(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        pic: egui::Rect,
        snap: &Snapshot,
        ext: &Extent,
        cursor_s: f64,
        ink: egui::Color32,
        backing: egui::Color32,
    ) {
        let font = egui::FontId::proportional(12.0);
        // the clock of the cursor is in the bar under the picture (it covered the tracks in the corner)
        let _ = (cursor_s, ext.duration_s);
        let at = pic.left_top() + egui::vec2(6.0, 6.0);
        let mut y = at.y;
        let percent = |done: u64, total: u64| (done * 100 / total.max(1)).min(100).to_string();
        let mut stop = false;
        let mut cancel_rect = None;
        let text = match &snap.phase {
            Phase::Building => Some((
                fill(
                    txt().wide_building,
                    &[&percent(snap.done_frames, snap.total_frames)],
                ),
                true,
            )),
            Phase::Cancelled => Some((
                fill(
                    txt().wide_cancelled,
                    &[&percent(snap.done_frames, snap.total_frames)],
                ),
                false,
            )),
            Phase::Failed(why) => Some((fill(txt().wide_failed, &[why]), false)),
            Phase::Done => self
                .wide
                .as_ref()
                .and_then(|w| w.wf.detail_progress())
                .map(|(d, t)| (fill(txt().wide_detail, &[&percent(d, t)]), true)),
        };
        if let Some((text, can_stop)) = text {
            let galley = painter.layout_no_wrap(text, font, ink);
            let r = egui::Rect::from_min_size(egui::pos2(at.x, y), galley.size())
                .expand2(egui::vec2(4.0, 2.0));
            painter.rect_filled(r, 3.0, backing);
            painter.galley(egui::pos2(at.x, y), galley, ink);
            if can_stop {
                let b = egui::Rect::from_min_size(
                    egui::pos2(r.right() + 6.0, r.top() - 2.0),
                    egui::vec2(80.0, 22.0),
                );
                cancel_rect = Some(b);
                if ui
                    .put(b, egui::Button::new(txt().wide_cancel))
                    .on_hover_text(txt().wide_cancel_tip)
                    .clicked()
                {
                    stop = true;
                }
            }
            y += r.height();
        }
        let _ = y;
        if let Some(w) = self.wide.as_mut() {
            w.cancel_rect = cancel_rect;
        }
        if stop {
            if let Some(w) = self.wide.as_mut() {
                if snap.phase == Phase::Building {
                    w.wf.cancel_build();
                } else {
                    w.wf.cancel_detail();
                }
            }
        }
    }

    /// The mouse on the picture: dragging moves it, the wheel moves and zooms it, a click puts the cursor, a double click shows
    /// the whole file.
    fn wide_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        geo: &Geo,
        ext: &Extent,
        now: f64,
    ) {
        let Some(w) = self.wide.as_mut() else { return };
        let mut view = w.wf.view;
        let mut stop_follow = false;
        // Shift and a drag draws the selection to decode (the stretch and the band), it does not move the picture
        // while a run goes on the choice is not changed (the frame and the fields describe that run); Shift-drag does nothing then
        let shift = ui.input(|i| i.modifiers.shift);
        let blocked = shift && w.bar.running();
        if resp.drag_started() && shift && !blocked {
            w.sel_from = resp.interact_pointer_pos();
        }
        let selecting = w.sel_from.is_some();
        if resp.drag_stopped() {
            if let (Some(a), Some(b)) = (w.sel_from.take(), resp.interact_pointer_pos()) {
                if (a - b).abs().max_elem() >= 4.0 {
                    let dur = ext.duration_s;
                    let t = (geo.t_at(a).clamp(0.0, dur), geo.t_at(b).clamp(0.0, dur));
                    let half = ext.fs_hz / 2.0;
                    let f = (
                        geo.f_at(a).clamp(-half, half),
                        geo.f_at(b).clamp(-half, half),
                    );
                    w.bar.select(t, f);
                }
            }
        }
        if resp.drag_started() && !selecting && !blocked {
            w.wf.drag = true;
        }
        if resp.drag_stopped() {
            w.wf.drag = false;
        }
        if resp.dragged() && !selecting && !blocked {
            let d = resp.drag_delta();
            let (dt, df) = if geo.horizontal {
                (
                    -f64::from(d.x) * view.span_t() / f64::from(geo.pic.width()),
                    -f64::from(d.y) * view.span_f() / f64::from(geo.pic.height()),
                )
            } else {
                (
                    f64::from(d.y) * view.span_t() / f64::from(geo.pic.height()),
                    -f64::from(d.x) * view.span_f() / f64::from(geo.pic.width()),
                )
            };
            if dt != 0.0 || df != 0.0 {
                view = WideView {
                    t0: view.t0 + dt,
                    t1: view.t1 + dt,
                    f0: view.f0 + df,
                    f1: view.f1 + df,
                }
                .clamped(ext);
                stop_follow = true;
            }
        }
        if resp.hovered() {
            let (scroll, zoom, mods) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
            let p = resp.hover_pos().unwrap_or_else(|| geo.pic.center());
            let (t_anchor, f_anchor) = if geo.horizontal {
                (
                    f64::from((p.x - geo.pic.left()) / geo.pic.width()),
                    f64::from((p.y - geo.pic.top()) / geo.pic.height()),
                )
            } else {
                (
                    f64::from((geo.pic.bottom() - p.y) / geo.pic.height()),
                    f64::from((p.x - geo.pic.left()) / geo.pic.width()),
                )
            };
            if (zoom - 1.0).abs() > 1e-4 {
                // Ctrl and the wheel: the time; with Shift as well: the frequency
                if mods.shift {
                    view = view.zoom_freq(1.0 / f64::from(zoom), f_anchor, ext);
                } else {
                    view = view.zoom_time(1.0 / f64::from(zoom), t_anchor, ext);
                }
                stop_follow = true;
            } else if mods.shift {
                let d = f64::from(scroll.x + scroll.y);
                if d != 0.0 {
                    view = view.pan_freq(d * 0.002, ext);
                    stop_follow = true;
                }
            } else if scroll.y != 0.0 {
                view = view.pan_time(f64::from(scroll.y) * 0.002, ext);
                stop_follow = true;
            }
        }
        if resp.double_clicked() {
            // one thing: the whole file in the view (the selection is removed with the cross in the row of the decoding)
            view = WideView::whole(ext);
            stop_follow = true;
            // the first click of the double click put the marker there: it goes back
            if let Some(c) = w.marker_before_click.take() {
                w.wf.cursor_s = c;
            }
        } else if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                w.marker_before_click = Some(w.wf.cursor_s);
                // a click on a decoded track puts the cursor at where the station starts (T43.4c), elsewhere at the time clicked
                let t = match geo.track_at(&w.tracks, p) {
                    Some(k) => k.t_first,
                    None => geo.t_at(p),
                };
                w.wf.cursor_s = t.clamp(0.0, ext.duration_s);
                // the same click picks the track to listen to (T43.8)
                // (the second click of a double click is the other branch above: it never ends the listening that the first began)
                if let Some(id) = geo.track_at(&w.tracks, p).map(|k| k.id) {
                    w.click_track(id);
                }
            }
        }
        if view != w.wf.view {
            w.wf.view = view;
            w.wf.view_changed(now);
        }
        if stop_follow {
            w.wf.follow = false;
        }
    }

    /// The map of the file: the whole file × the whole band, the view as a frame, the cursor and the gaps; a click or a drag moves
    /// the view there.
    fn wide_map(
        &mut self,
        ui: &mut egui::Ui,
        map: egui::Rect,
        geo: &Geo,
        ext: &Extent,
        snap: &Snapshot,
        now: f64,
    ) {
        if !map.is_positive() {
            return;
        }
        let painter = ui.painter_at(map.expand(2.0));
        let horizontal = geo.horizontal;
        let style = self.wf_style();
        painter.rect_filled(
            map,
            0.0,
            egui::Color32::from_rgb(style.bg[0], style.bg[1], style.bg[2]),
        );
        let whole = WideView::whole(ext);
        let mgeo = Geo {
            pic: map,
            horizontal,
            view: whole,
            hit_px: TRACK_HIT_PX,
        };
        if let Some(t) = self.wide.as_ref().and_then(|w| w.map_tex.as_ref()) {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(t.handle.id(), map, uv, egui::Color32::WHITE);
        }
        let (ink, _) = self.label_colours(self.theme.wf_label);
        if let Some(meta) = &snap.meta {
            let fs = f64::from(meta.geometry.sample_rate);
            for g in &meta.stats.gaps {
                // a gap is a line in the colour of warnings across the strip
                let r = mgeo.time_band(g.t_s, g.t_s + g.frames as f64 / fs);
                let m = r.center();
                let (a, b) = if horizontal {
                    (egui::pos2(m.x, map.top()), egui::pos2(m.x, map.bottom()))
                } else {
                    (egui::pos2(map.left(), m.y), egui::pos2(map.right(), m.y))
                };
                painter.line_segment([a, b], egui::Stroke::new(1.5, self.theme.warn));
            }
        }
        // the view: its span of time over the whole strip, filled so that it is seen on any picture
        let v = geo.view;
        let frame = mgeo.time_band(v.t0, v.t1);
        painter.rect_filled(frame, 0.0, ink.gamma_multiply(0.18));
        painter.rect_stroke(
            frame.expand(0.5),
            0.0,
            egui::Stroke::new(1.5, ink),
            egui::StrokeKind::Inside,
        );
        if let Some(w) = self.wide.as_ref() {
            let p = mgeo.t_px(w.wf.cursor_s);
            let (a, b) = if horizontal {
                (egui::pos2(p, map.top()), egui::pos2(p, map.bottom()))
            } else {
                (egui::pos2(map.left(), p), egui::pos2(map.right(), p))
            };
            painter.line_segment(
                [a, b],
                egui::Stroke::new(3.0, egui::Color32::from_black_alpha(130)),
            );
            painter.line_segment([a, b], egui::Stroke::new(1.5, self.theme.wf_label));
        }
        let resp = ui
            .interact(
                map,
                egui::Id::unique(("wide-map", self.wf_panel_epoch)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(txt().wide_map_tip);
        if resp.clicked() || resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                // the map moves the view in time only (the band stays where it is, as on the page)
                let t = mgeo.t_at(p).clamp(0.0, ext.duration_s);
                if let Some(w) = self.wide.as_mut() {
                    w.wf.view = w.wf.view.centred_on(t, ext);
                    w.wf.follow = false;
                    w.wf.view_changed(now);
                }
            }
        }
    }

    /// The controls under the picture: the plane, the zoom buttons, the whole file, the following of the cursor, and at the right
    /// the data of the file and the settings of the waterfall.
    fn wide_bar(&mut self, ui: &mut egui::Ui, bar: egui::Rect) {
        if bar.width() < BAR_MIN_W || bar.height() < 22.0 {
            return;
        }
        let now = ui.input(|i| i.time);
        let row_h = bar.height() - 4.0;
        // the right end: the data of the file, then the settings (which has its own place and rectangle)
        let info_rect = egui::Rect::from_min_size(
            egui::pos2(bar.right() - 96.0 - 4.0 - 92.0, bar.top() + 2.0),
            egui::vec2(92.0, row_h),
        );
        let wide_enough = bar.width() >= 520.0;
        if wide_enough {
            let open = self.wide.as_ref().is_some_and(|w| w.info_open);
            let resp = ui
                .scope_builder(egui::UiBuilder::new().max_rect(info_rect), |ui| {
                    ui.add(egui::Button::new(txt().wide_info_button).selected(open))
                        .on_hover_text(txt().wide_info_tip)
                })
                .inner;
            if resp.clicked() {
                if let Some(w) = self.wide.as_mut() {
                    w.info_open = !w.info_open;
                }
            }
        }
        self.wf_panel_button(ui, bar);
        let left_room = if wide_enough {
            info_rect.left()
        } else {
            bar.right() - 100.0
        } - bar.left()
            - 8.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(bar.left() + 4.0, bar.top() + 2.0),
            egui::vec2(left_room.max(40.0), row_h),
        );
        let mut act: Option<ViewAct> = None;
        let mut plane: Option<Plane> = None;
        let mut follow: Option<bool> = None;
        let (cur_plane, cur_follow) = match self.wide.as_ref() {
            Some(w) => (w.wf.plane, w.wf.follow),
            None => return,
        };
        let full = rect.width() >= 640.0;
        let readout = {
            let snap = self.wide.as_ref().map(|w| w.wf.snapshot());
            match (snap, self.wide.as_ref()) {
                (Some(snap), Some(w)) => self.wide_extent(&snap).map(|e| {
                    let short = format!(
                        "{} / {}",
                        length_text(w.wf.cursor_s),
                        length_text(e.duration_s)
                    );
                    (
                        format!("{} · {short}", clock_text(w.wf.cursor_s, e.start_unix)),
                        short,
                    )
                }),
                _ => None,
            }
        };
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                let items = [
                    (Plane::Mean, txt().wide_plane_mean.into()),
                    (Plane::Peak, txt().wide_plane_peak.into()),
                ];
                if full {
                    ui.label(txt().wide_plane_label)
                        .on_hover_text(txt().wide_plane_tip);
                }
                if let Some(p) = crate::group::pick(ui, &items, Some(cur_plane)) {
                    plane = Some(p);
                }
                if full {
                    for (label, tip, a) in [
                        (
                            format!("{} +", txt().wide_zoom_t),
                            txt().wide_zt_in,
                            ViewAct::ZoomTime(1.0 / ZOOM_STEP),
                        ),
                        (
                            format!("{} \u{2212}", txt().wide_zoom_t),
                            txt().wide_zt_out,
                            ViewAct::ZoomTime(ZOOM_STEP),
                        ),
                        (
                            format!("{} +", txt().wide_zoom_f),
                            txt().wide_zf_in,
                            ViewAct::ZoomFreq(1.0 / ZOOM_STEP),
                        ),
                        (
                            format!("{} \u{2212}", txt().wide_zoom_f),
                            txt().wide_zf_out,
                            ViewAct::ZoomFreq(ZOOM_STEP),
                        ),
                    ] {
                        if ui.button(label).on_hover_text(tip).clicked() {
                            act = Some(a);
                        }
                    }
                }
                if ui.button(txt().wide_whole).clicked() {
                    act = Some(ViewAct::Whole);
                }
                let mut f = cur_follow;
                // the view follows the marker of the playback (T43.8)
                let r = ui
                    .add_enabled(
                        FOLLOW_AVAILABLE,
                        egui::Checkbox::new(&mut f, txt().wide_follow),
                    )
                    .on_hover_text(txt().wide_follow_tip);
                if r.changed() {
                    follow = Some(f);
                }
                if ui.button(txt().wide_to_cursor).clicked() {
                    act = Some(ViewAct::ToCursor);
                }
                // the clock and the length where they fit, else the length alone, else nothing: they never run into the buttons at the
                // right (a narrow window)
                if let Some((long, short)) = &readout {
                    let room = ui.available_width() - 6.0;
                    let font = egui::TextStyle::Monospace.resolve(ui.style());
                    let width = |ui: &egui::Ui, t: &str| {
                        ui.painter()
                            .layout_no_wrap(t.to_string(), font.clone(), egui::Color32::WHITE)
                            .size()
                            .x
                    };
                    let pick = [long, short].into_iter().find(|t| width(ui, t) <= room);
                    if let Some(t) = pick {
                        ui.label(egui::RichText::new(t.as_str()).monospace());
                    }
                }
            },
        );
        if let Some(p) = plane {
            if let Some(w) = self.wide.as_mut() {
                w.wf.plane = p;
            }
        }
        if let Some(a) = act {
            self.wide_act(a, now);
        }
        if let Some(f) = follow {
            if let Some(w) = self.wide.as_mut() {
                w.wf.follow = f;
            }
        }
        let _ = BAR_H;
    }

    /// The row of the decoding under the bar (T43.4c): the stretch, "Decode selection" or the progress and "Stop", then the
    /// playback (play and pause, the pace, from the cursor) once there is something decoded. The clock of the playback runs here.
    fn wide_run_bar(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        use crate::iqbar::Speed;
        use crate::iqrun::RunPhase;
        if rect.width() < BAR_MIN_W {
            return;
        }
        let dt = f64::from(ui.input(|i| i.stable_dt)).min(0.25);
        let max_channels = self.extra.max_channels;
        let model = self.model_path(crate::models::DecoderChoice::NeuralSmall);
        // an IQ file keeps today's behaviour: "revise as it goes" (M48) is for the live engine only; the switch is greyed out while the
        // file is decoded (`rolling_off_reason`), and the run is given the plain context (not the one of `rolling_context`) all the same
        let context = self
            .extra
            .context_config_plain(self.exe_dir.as_deref(), &self.cwd);
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get().saturating_sub(1).clamp(1, 4));
        let listen_device = self.extra.listen_device.clone();
        let band_center = self.iq_file.as_ref().and_then(|o| o.center_hz());
        let file_dur = self
            .iq_file
            .as_ref()
            .map_or(f64::INFINITY, |o| o.info.duration_s);
        let Some(w) = self.wide.as_mut() else {
            return;
        };
        let known = w.bar.known_tracks();
        let moved = w.bar.follow_center(band_center, dt);
        if w.bar.center_waits() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }
        if w.tracks.len() != known || moved {
            w.tracks = w.bar.tracks();
        }
        let before = w.bar.t_s;
        w.bar.tick(dt, &mut self.state, max_channels);
        w.sync_listen(&listen_device);
        // the cursor goes with the playback (also with the last step of it, which ends it)
        if w.bar.t_s != before {
            // the last channel of the plan closes after the last character, which can be past the end of the file
            w.wf.cursor_s = w.bar.t_s.min(file_dur);
        }
        let running = w.bar.running();
        if running || w.bar.playing {
            ui.ctx().request_repaint();
        }
        let view = w.bar.view();
        let mut start = false;
        let mut stop = false;
        let mut play_toggle = false;
        let mut from_cursor = false;
        let mut clear = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(egui::vec2(4.0, 2.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                ui.add_enabled_ui(!running, |ui| {
                    ui.label(txt().iq_run_from);
                    ui.add(
                        egui::TextEdit::singleline(&mut w.bar.from_text)
                            .desired_width(56.0)
                            .hint_text("0:00"),
                    )
                    .on_hover_text(txt().iq_run_time_tip);
                    ui.label(txt().iq_run_to);
                    ui.add(
                        egui::TextEdit::singleline(&mut w.bar.to_text)
                            .desired_width(56.0)
                            .hint_text("\u{221e}"),
                    )
                    .on_hover_text(txt().iq_run_time_tip);
                });
                if let Some((lo, hi)) = w.bar.band_hz {
                    // the band of the selection in the kHz of the radio (baseband Hz without a centre frequency), with its way out
                    let text = match band_center {
                        Some(c) => fill(
                            txt().iq_run_band_khz,
                            &[
                                &crate::iq_file::local(&band_khz(c + lo)),
                                &crate::iq_file::local(&band_khz(c + hi)),
                            ],
                        ),
                        None => fill(
                            txt().iq_run_band_hz,
                            &[&format!("{lo:.0}"), &format!("{hi:.0}")],
                        ),
                    };
                    ui.label(text);
                    if !running
                        && ui
                            .small_button("\u{2715}")
                            .on_hover_text(txt().iq_run_band_clear)
                            .clicked()
                    {
                        clear = true;
                    }
                }
                if running {
                    let pct = w.bar.fraction().unwrap_or(0.0);
                    let label = match view.as_ref().map(|v| v.phase) {
                        Some(RunPhase::Scan) => {
                            fill(txt().iq_run_scan, &[&format!("{:.0}", pct * 200.0)])
                        }
                        Some(RunPhase::Decode) => fill(
                            txt().iq_run_decoding,
                            &[&format!("{:.0}", (pct - 0.5) * 200.0)],
                        ),
                        _ => txt().iq_run_stats.to_string(),
                    };
                    ui.add(egui::ProgressBar::new(pct).desired_width(170.0).text(label));
                    if ui.button(txt().iq_run_stop).clicked() {
                        stop = true;
                    }
                } else if ui
                    .button(txt().iq_run_decode)
                    .on_hover_text(txt().iq_run_decode_tip)
                    .clicked()
                {
                    start = true;
                }
                if let Some(v) = &view {
                    let (text, bad) = match v.phase {
                        RunPhase::Done => {
                            (fill(txt().iq_run_done, &[&v.decoding.to_string()]), false)
                        }
                        RunPhase::Aborted => (
                            fill(
                                txt().iq_run_aborted,
                                &[
                                    &cw_iq::job::tracks_done(&w.tracks, v.frontier_s).to_string(),
                                    &v.decoding.to_string(),
                                ],
                            ),
                            false,
                        ),
                        RunPhase::Failed => (
                            fill(txt().iq_run_failed, &[v.error.as_deref().unwrap_or("?")]),
                            true,
                        ),
                        _ => (String::new(), false),
                    };
                    if !text.is_empty() {
                        let mut t = egui::RichText::new(text);
                        if bad {
                            t = t.color(ui.visuals().error_fg_color);
                        }
                        ui.label(t);
                    }
                    if v.events > 0 {
                        ui.separator();
                        let label = if w.bar.playing {
                            format!("\u{23f8} {}", txt().iq_run_pause)
                        } else {
                            format!("\u{25b6} {}", txt().iq_run_play)
                        };
                        if ui
                            .button(label)
                            .on_hover_text(txt().iq_run_no_n1mm)
                            .clicked()
                        {
                            play_toggle = true;
                        }
                        let name = |s: Speed| match s {
                            Speed::X1 => "1\u{d7}".to_string(),
                            Speed::X2 => "2\u{d7}".to_string(),
                            Speed::X5 => "5\u{d7}".to_string(),
                            Speed::X10 => "10\u{d7}".to_string(),
                            Speed::Whole => txt().iq_run_whole.to_string(),
                        };
                        egui::ComboBox::from_id_salt("iq-run-speed")
                            .selected_text(name(w.bar.speed))
                            .width(64.0)
                            .show_ui(ui, |ui| {
                                for s in Speed::ALL {
                                    ui.selectable_value(&mut w.bar.speed, s, name(s));
                                }
                            })
                            .response
                            .on_hover_text(txt().iq_run_speed_tip);
                        if ui.button(txt().iq_run_from_cursor).clicked() {
                            from_cursor = true;
                        }
                        if w.bar.playing && w.bar.t_s >= w.bar.playable_until() - 1e-6 && running {
                            ui.weak(txt().iq_run_wait);
                        }
                    }
                }
                if let Some(n) = &w.run_note {
                    ui.colored_label(ui.visuals().error_fg_color, n);
                }
                if let Some(m) = &w.listen_msg {
                    ui.weak(m);
                }
            },
        );
        // a screenshot run starts the decoding by itself once the index is built, then plays all of it
        if w.auto_decode
            && w.bar.run.is_none()
            && w.wf.snapshot().phase == crate::wide_wf::Phase::Done
        {
            start = true;
        }
        if w.auto_decode
            && !running
            && w.bar.view().is_some_and(|v| v.phase == RunPhase::Done)
            && !w.bar.playing
            && w.bar.t_s <= 0.0
        {
            w.bar.speed = Speed::Whole;
            let from = w.bar.start_s();
            w.bar.play_from(from, &mut self.state);
        }
        if clear {
            w.bar.clear_selection();
        }
        if std::mem::take(&mut w.bar.toggle_requested)
            && view.as_ref().is_some_and(|v| v.events > 0)
        {
            play_toggle = true;
        }
        if stop {
            w.bar.stop();
        }
        if play_toggle {
            if w.bar.playing {
                w.bar.playing = false;
            } else if w.bar.t_s <= 0.0 || w.bar.player_finished() {
                w.bar.play_from(w.bar.start_s(), &mut self.state);
            } else if w.bar.detached {
                let t = w.bar.t_s;
                w.bar.play_from(t, &mut self.state);
            } else {
                w.bar.playing = true;
            }
        }
        if from_cursor {
            let t = w.wf.cursor_s;
            w.bar.play_from(t, &mut self.state);
        }
        // a click on a station when the playback was not running at 1x: the marker goes to the start of the station and the playback
        // starts from there at 1x, so that the station is heard
        if let Some(t) = w.pending_play.take() {
            w.bar.speed = Speed::X1;
            w.wf.cursor_s = t;
            w.bar.play_from(t, &mut self.state);
        }
        if start {
            w.run_note = None;
            let loaded = model
                .ok_or_else(|| txt().iq_run_no_model.to_string())
                .and_then(|m| cw_iq::trackdec::load_model(&m).map_err(|e| e.to_string()));
            match loaded {
                Ok(m) => {
                    let path = w.wf.path.clone();
                    let stats = w.wf.snapshot().meta.filter(|m| m.complete).map(|m| m.stats);
                    // a new run has other tracks (the same number can be another station): the listening ends with the old run
                    w.pick_listen(None);
                    self.multi_selected = None;
                    if let Err(key) = w
                        .bar
                        .start(path, m, context, stats, threads, &mut self.state)
                    {
                        w.run_note = Some(
                            if key == "iq_run_bad_time" {
                                txt().iq_run_bad_time
                            } else {
                                "?"
                            }
                            .to_string(),
                        );
                    }
                }
                Err(e) => w.run_note = Some(e),
            }
        }
    }

    /// The row of the listening to a track (T43.8) under the row of the decoding: what is heard, the volume, the tone and the filter,
    /// and the way out. It wraps on a narrow window; the message about the sound is a line of its own.
    fn wide_listen_row(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        use crate::iqbar::Speed;
        let error = self.wide.as_ref().and_then(WideUi::listen_error_text);
        let Some(w) = self.wide.as_mut() else {
            return;
        };
        let Some(k) = w
            .listen_track
            .and_then(|id| w.tracks.iter().find(|k| k.id == id))
        else {
            return;
        };
        let (rf, bb) = (k.rf_hz, k.bb_hz);
        let st = w.listen.as_ref().map(|l| l.state()).unwrap_or_default();
        let mut off = false;
        let mut set = w.listen_set;
        let mut muted = w.listen_muted;
        let mut edit = w.listen_edit.unwrap_or((set.pitch_hz, set.width_hz));
        let width_before = edit.1;
        let mut editing = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(egui::vec2(4.0, 2.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Min)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal_wrapped(|ui| {
                    // a file without a centre frequency has offsets from the centre of the band, not radio frequencies
                    let (key, hz) = match rf {
                        Some(r) => (txt().iq_listen_label, r),
                        None => (txt().iq_listen_offset, bb),
                    };
                    let khz = crate::iq_file::local(&format!("{:.3}", hz / 1000.0));
                    let mut tip = txt().iq_listen_tip.to_string();
                    if !st.device.is_empty() {
                        tip = format!("{tip}\n{}", fill(txt().iq_listen_on_device, &[&st.device]));
                    }
                    tip = format!(
                        "{tip}\n{}",
                        fill(txt().iq_listen_underruns, &[&st.underruns.to_string()])
                    );
                    ui.label(fill(key, &[&khz])).on_hover_text(tip);
                    if st.underruns > 0 {
                        ui.weak(fill(
                            txt().iq_listen_underruns,
                            &[&st.underruns.to_string()],
                        ));
                    }
                    if w.bar.playing && w.bar.speed != Speed::X1 {
                        ui.weak(txt().iq_listen_paused);
                    } else if !w.bar.playing && !w.bar.detached {
                        ui.weak(txt().iq_listen_pause_note);
                    } else if w.bar.waiting() {
                        ui.weak(txt().iq_run_wait);
                    }
                    let mute_text = if muted {
                        txt().iq_listen_unmute
                    } else {
                        txt().iq_listen_mute
                    };
                    if ui.small_button(mute_text).clicked() {
                        muted = !muted;
                    }
                    ui.label(txt().iq_listen_volume);
                    let mut vol = set.volume;
                    ui.add_enabled(
                        !muted,
                        egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false),
                    )
                    .on_hover_text(format!(
                        "{} {} %",
                        txt().iq_listen_volume,
                        (vol * 100.0).round()
                    ));
                    set.volume = vol;
                    ui.label(txt().iq_listen_pitch);
                    let lowest = crate::iqlisten::ListenSettings::lowest_pitch_hz(edit.1);
                    let pr = ui
                        .add(
                            egui::DragValue::new(&mut edit.0)
                                .range(lowest..=crate::iqlisten::PITCH_MAX_HZ)
                                .suffix(" Hz"),
                        )
                        .on_hover_text(format!(
                            "{lowest:.0}\u{2013}{:.0} Hz",
                            crate::iqlisten::PITCH_MAX_HZ
                        ));
                    ui.label(txt().iq_listen_width);
                    let wr = ui.add(
                        egui::DragValue::new(&mut edit.1)
                            .range(crate::iqlisten::WIDTH_MIN_HZ..=crate::iqlisten::WIDTH_MAX_HZ)
                            .suffix(" Hz"),
                    );
                    editing = pr.dragged() || pr.has_focus() || wr.dragged() || wr.has_focus();
                    if pr.changed() {
                        w.listen_pitch_raised = None;
                    }
                    // a wider filter needs a higher tone: the tone is raised, and the person is told (not silently)
                    let lowest = crate::iqlisten::ListenSettings::lowest_pitch_hz(edit.1);
                    if edit.1 != width_before && edit.0 < lowest {
                        edit.0 = lowest;
                        w.listen_pitch_raised = Some(lowest);
                    }
                    if let Some(p) = w.listen_pitch_raised {
                        ui.weak(fill(txt().iq_listen_pitch_raised, &[&format!("{p:.0}")]));
                    }
                    if ui.button(txt().iq_listen_off).clicked() {
                        off = true;
                    }
                    if let Some(e) = &error {
                        ui.end_row();
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                });
            },
        );
        w.listen_muted = muted;
        if editing {
            w.listen_edit = Some(edit);
        } else {
            w.listen_edit = None;
            set.pitch_hz = edit.0;
            set.width_hz = edit.1;
        }
        w.listen_set = set;
        if off {
            w.pick_listen(None);
        }
    }

    /// The window with the data of the open file (the panel of T43.2), over the view; its button is in the bar.
    pub(crate) fn wide_info_window(&mut self, ctx: &egui::Context) {
        if !self.wide_view_shown() {
            return;
        }
        let Some(open) = self.wide.as_ref().map(|w| w.info_open) else {
            return;
        };
        if !open {
            return;
        }
        let mut shown = true;
        let screen = ctx.content_rect();
        // the window sits on the picture with its bottom edge over the bar, so that the buttons of the bar (which open and close it) stay
        // in sight
        let bottom = (self.wf_anchor.y - BAR_H - 4.0).max(screen.top() + 240.0);
        egui::Window::new(txt().iq_title)
            .id(egui::Id::unique("wide-info-window"))
            .open(&mut shown)
            .resizable(true)
            .collapsible(false)
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .default_pos(egui::pos2(screen.right() - 8.0, bottom))
            .default_size([380.0, 300.0_f32.min(screen.height() * 0.5)])
            .show(ctx, |ui| self.iq_panel(ui));
        if !shown {
            if let Some(w) = self.wide.as_mut() {
                w.info_open = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    const NONE: Modifiers = Modifiers::NONE;
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };

    #[test]
    fn the_keys_of_the_vertical_view_follow_the_screen() {
        assert_eq!(
            wide_key_act(Key::ArrowUp, NONE, false),
            Some(ViewAct::PanTime(KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::ArrowDown, NONE, false),
            Some(ViewAct::PanTime(-KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::ArrowRight, NONE, false),
            Some(ViewAct::PanFreq(KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::ArrowLeft, NONE, false),
            Some(ViewAct::PanFreq(-KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::PageUp, NONE, false),
            Some(ViewAct::PanTime(PAGE_STEP))
        );
        assert_eq!(
            wide_key_act(Key::PageDown, NONE, false),
            Some(ViewAct::PanTime(-PAGE_STEP))
        );
    }

    #[test]
    fn the_keys_of_the_horizontal_view_swap_the_arrows() {
        assert_eq!(
            wide_key_act(Key::ArrowRight, NONE, true),
            Some(ViewAct::PanTime(KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::ArrowLeft, NONE, true),
            Some(ViewAct::PanTime(-KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::ArrowDown, NONE, true),
            Some(ViewAct::PanFreq(KEY_STEP))
        );
        assert_eq!(
            wide_key_act(Key::ArrowUp, NONE, true),
            Some(ViewAct::PanFreq(-KEY_STEP))
        );
    }

    #[test]
    fn plus_and_minus_zoom_the_time_and_the_brackets_the_band() {
        assert_eq!(
            wide_key_act(Key::Plus, NONE, false),
            Some(ViewAct::ZoomTime(1.0 / ZOOM_STEP))
        );
        assert_eq!(
            wide_key_act(Key::Equals, NONE, false),
            Some(ViewAct::ZoomTime(1.0 / ZOOM_STEP))
        );
        assert_eq!(
            wide_key_act(Key::Minus, NONE, false),
            Some(ViewAct::ZoomTime(ZOOM_STEP))
        );
        // Shift changes nothing: a plus is the time on a layout where it needs Shift as well as on one where it does not
        assert_eq!(
            wide_key_act(Key::Plus, SHIFT, false),
            Some(ViewAct::ZoomTime(1.0 / ZOOM_STEP))
        );
        assert_eq!(
            wide_key_act(Key::Minus, SHIFT, false),
            Some(ViewAct::ZoomTime(ZOOM_STEP))
        );
        assert_eq!(
            wide_key_act(Key::CloseBracket, NONE, false),
            Some(ViewAct::ZoomFreq(1.0 / ZOOM_STEP))
        );
        assert_eq!(
            wide_key_act(Key::OpenBracket, NONE, true),
            Some(ViewAct::ZoomFreq(ZOOM_STEP))
        );
        assert_eq!(wide_key_act(Key::Num0, NONE, false), Some(ViewAct::Whole));
        assert_eq!(wide_key_act(Key::Home, NONE, false), Some(ViewAct::Start));
        assert_eq!(wide_key_act(Key::End, NONE, false), Some(ViewAct::ToCursor));
        assert_eq!(wide_key_act(Key::A, NONE, false), None);
        // the shortcuts with Ctrl are not the view's
        assert_eq!(wide_key_act(Key::ArrowUp, Modifiers::COMMAND, false), None);
    }

    #[test]
    fn a_row_of_the_signal_table_picks_the_track_at_its_radio_frequency_and_again_ends_it() {
        let line = |id: u32, rf: f64| cw_iq::scan::TrackLine {
            ev: "track".into(),
            id,
            t_first: 0.0,
            t_last: 10.0,
            bb_hz: rf - 7_000_000.0,
            bb_min_hz: 0.0,
            bb_max_hz: 0.0,
            rf_hz: Some(rf),
            snr_db_max: 20.0,
            snr_db_mean: 18.0,
            hits: 10,
            gaps: Vec::new(),
            moves: Vec::new(),
        };
        let mut w = WideUi::building_forever(std::path::PathBuf::from("none.wav"));
        w.tracks = vec![line(1, 7_030_000.4), line(2, 7_060_000.0)];
        // a frequency that no track has picks nothing
        w.pick_listen_at_rf(7_045_000.0);
        assert_eq!(w.listen_track, None);
        w.pick_listen_at_rf(7_060_000.0);
        assert_eq!(w.listen_track, Some(2));
        // another row switches to that track, the same row again switches off
        w.pick_listen_at_rf(7_030_000.4);
        assert_eq!(w.listen_track, Some(1));
        w.pick_listen_at_rf(7_030_000.4);
        assert_eq!(w.listen_track, None);
    }

    fn track_line(id: u32, rf: Option<f64>) -> cw_iq::scan::TrackLine {
        cw_iq::scan::TrackLine {
            ev: "track".into(),
            id,
            t_first: 12.0,
            t_last: 40.0,
            bb_hz: 1000.0 * f64::from(id),
            bb_min_hz: 0.0,
            bb_max_hz: 0.0,
            rf_hz: rf,
            snr_db_max: 20.0,
            snr_db_mean: 18.0,
            hits: 10,
            gaps: Vec::new(),
            moves: Vec::new(),
        }
    }

    #[test]
    fn a_click_on_a_station_starts_the_playback_at_1x_from_its_start_unless_it_already_plays_at_1x_and_the_same_click_again_ends_it(
    ) {
        use crate::iqbar::Speed;
        let mut w = WideUi::building_forever(std::path::PathBuf::from("none.wav"));
        w.tracks = vec![
            track_line(1, Some(7_001_000.0)),
            track_line(2, Some(7_002_000.0)),
        ];
        // stopped: the sound needs the playback, from the start of the station
        w.click_track(2);
        assert_eq!(w.listen_track, Some(2));
        assert_eq!(w.pending_play, Some(12.0));
        // playing at 1x: the playback is left alone
        w.pending_play = None;
        w.bar.playing = true;
        w.bar.speed = Speed::X1;
        w.click_track(1);
        assert_eq!(w.listen_track, Some(1));
        assert_eq!(w.pending_play, None);
        // at another speed the click brings it back to 1x from the station
        w.bar.speed = Speed::X5;
        w.click_track(2);
        assert_eq!(w.pending_play, Some(12.0));
        // the same station again ends the listening and starts nothing
        w.pending_play = None;
        w.click_track(2);
        assert_eq!(w.listen_track, None);
        assert_eq!(w.pending_play, None);
    }

    #[test]
    fn the_small_window_has_a_badge_with_the_frequency_of_the_listened_track() {
        let mut w = WideUi::building_forever(std::path::PathBuf::from("none.wav"));
        w.tracks = vec![track_line(1, Some(7_030_123.0)), track_line(2, None)];
        assert_eq!(w.listen_badge(), None);
        w.listen_track = Some(1);
        let (text, tip) = w.listen_badge().unwrap();
        assert_eq!(text, format!("{} kHz", crate::iq_file::local("7030.123")));
        assert!(tip.contains("7030"));
        // a file without a centre frequency: the offset, said as one
        w.listen_track = Some(2);
        assert!(w
            .listen_badge()
            .unwrap()
            .1
            .contains(&crate::iq_file::local("2.000")));
    }

    #[test]
    fn a_row_without_a_track_says_so_instead_of_staying_silent() {
        let mut w = WideUi::building_forever(std::path::PathBuf::from("none.wav"));
        // a file without a centre frequency: the tracks have no radio frequency
        w.tracks = vec![track_line(1, None)];
        w.pick_listen_at_rf(7_030_000.0);
        assert_eq!(w.listen_track, None);
        assert_eq!(w.listen_msg.as_deref(), Some(txt().iq_listen_no_rf));
        // a pick that works clears the message
        w.tracks = vec![track_line(1, Some(7_030_000.0))];
        w.pick_listen_at_rf(7_030_000.0);
        assert_eq!(w.listen_track, Some(1));
        assert_eq!(w.listen_msg, None);
        assert_eq!(w.listened_rf_hz(), Some(7_030_000.0));
    }

    #[test]
    fn a_new_run_replaces_the_tracks_and_the_listening_to_one_of_the_old_ones_ends() {
        let mut w = WideUi::building_forever(std::path::PathBuf::from("none.wav"));
        w.listen_track = Some(7);
        // the track 7 is not among the tracks of the new run (the same number could be another station)
        w.tracks = vec![track_line(1, Some(7_001_000.0))];
        w.sync_listen(&None);
        assert_eq!(w.listen_track, None);
        assert!(w.listen.is_none(), "no thread was started for it");
    }

    #[test]
    fn the_row_of_the_listening_wraps_on_a_narrow_window_and_gives_the_message_a_line_of_its_own() {
        assert_eq!(listen_row_count(1920.0, false), 1);
        assert_eq!(listen_row_count(1366.0, false), 2);
        assert_eq!(listen_row_count(1100.0, false), 2);
        assert_eq!(listen_row_count(1024.0, false), 2);
        assert_eq!(listen_row_count(1100.0, true), 3);
        assert_eq!(listen_row_count(700.0, false), 3);
    }

    #[test]
    fn a_point_on_the_trace_of_a_track_hits_it_and_one_off_it_or_outside_its_time_does_not() {
        let line = |id: u32, t0: f64, t1: f64, f: f64| cw_iq::scan::TrackLine {
            ev: "track".into(),
            id,
            t_first: t0,
            t_last: t1,
            bb_hz: f,
            bb_min_hz: f,
            bb_max_hz: f,
            rf_hz: None,
            snr_db_max: 20.0,
            snr_db_mean: 18.0,
            hits: 10,
            gaps: Vec::new(),
            moves: Vec::new(),
        };
        let tracks = [line(1, 110.0, 150.0, 250.0), line(2, 110.0, 190.0, 400.0)];
        let view = WideView {
            t0: 100.0,
            t1: 200.0,
            f0: -1000.0,
            f1: 1000.0,
        };
        let pic = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 200.0));
        for horizontal in [false, true] {
            let g = Geo {
                pic,
                horizontal,
                view,
                hit_px: TRACK_HIT_PX,
            };
            let at = |t: f64, f: f64| g.point(t, f);
            assert_eq!(g.track_at(&tracks, at(130.0, 250.0)).map(|k| k.id), Some(1));
            // after the end of the first track: nothing at its frequency
            assert_eq!(g.track_at(&tracks, at(170.0, 250.0)).map(|k| k.id), None);
            // near the second one
            assert_eq!(g.track_at(&tracks, at(130.0, 390.0)).map(|k| k.id), Some(2));
            // far across: no track
            assert!(g.track_at(&tracks, at(130.0, 600.0)).is_none());
            // 12 points beside the trace: a mouse misses, a finger hits
            let beside = at(130.0, 250.0)
                - if horizontal {
                    egui::vec2(0.0, 12.0)
                } else {
                    egui::vec2(12.0, 0.0)
                };
            assert!(g.track_at(&tracks, beside).is_none());
            let finger = Geo {
                hit_px: TRACK_HIT_TOUCH_PX,
                ..g
            };
            assert_eq!(finger.track_at(&tracks, beside).map(|k| k.id), Some(1));
        }
    }

    #[test]
    fn the_points_of_the_picture_map_to_time_and_frequency_and_back() {
        let view = WideView {
            t0: 100.0,
            t1: 200.0,
            f0: -1000.0,
            f1: 1000.0,
        };
        let pic = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 200.0));
        let v = Geo {
            pic,
            horizontal: false,
            view,
            hit_px: TRACK_HIT_PX,
        };
        // the later time is on top, the higher frequency to the right
        assert!(v.t_px(190.0) < v.t_px(110.0));
        assert!(v.f_px(500.0) > v.f_px(-500.0));
        let p = egui::pos2(v.f_px(250.0), v.t_px(130.0));
        assert!((v.t_at(p) - 130.0).abs() < 1e-3 && (v.f_at(p) - 250.0).abs() < 1e-3);
        let h = Geo {
            horizontal: true,
            ..v
        };
        // time to the right, the lowest frequency on top
        assert!(h.t_px(190.0) > h.t_px(110.0));
        assert!(h.f_px(500.0) > h.f_px(-500.0));
        let p = egui::pos2(h.t_px(130.0), h.f_px(250.0));
        assert!((h.t_at(p) - 130.0).abs() < 1e-3 && (h.f_at(p) - 250.0).abs() < 1e-3);
        // a gap shorter than a point still shows 2 points
        assert!(v.time_band(150.0, 150.0001).height() >= 2.0 - 1e-3);
    }
}
