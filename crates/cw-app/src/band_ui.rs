//! The mode "Band" in the window (T44.11, M44): starting and stopping it, the strip (centre, bands, state), the picture of the whole
//! stream with the signals marked and the radio frequency in kHz on its axis, the table of signals with their text, and listening
//! to a signal by a click. The thread and the table are in `band.rs`; the settings and the opening of the receiver in `sdr.rs`.

use crate::app::CwApp;
use crate::band::{BandContext, BandRun, TrackEntry, TrackState, KEEP_ROWS};
use crate::band_zoom::{BinRows, Piece, BAR_H};
use crate::opening::LoadedContext;
use crate::revision::DChar;
use crate::sdr;
use crate::sdr_ui::OpenFor;
use crate::sdr_ui::{link_text, read_dial};
use crate::strings::{fill, s as txt};
use crate::textpanel::Span;
use crate::topbar::{body_width, strip_line};
use crate::wf_zoom::{ViewState, Zoomable};
use cw_iq::live::WaterRow;
use cw_iq::spectrum::USABLE_FRACTION;
use cw_lang::exchange::{is_exchange_number, is_report};
use cw_lang::words::WordKind;
use std::collections::VecDeque;

/// How long the small window stays on a signal that sends no more while another one does, seconds: a pause between words is no end.
const BAR_STAY_S: f64 = 4.0;

/// How far from the frequency that is listened to a signal is heard, Hz: half of the filter of the listening.
const HEARD_HZ: f64 = cw_iq::listen::DEFAULT_WIDTH_HZ / 2.0;

/// How far from the frequency that is listened to a decoded row is the same station on a new row, Hz: the frequency of a row is up to 32 Hz
/// behind its station ([`cw_iq::detect::TONE_MOVE_HZ`]), and two tracks of the detector are at least 25 Hz apart.
const SAME_HZ: f64 = 35.0;

/// The signal whose text the small window shows (T67.33b): the decoded one that is listened to ([`heard_row`]), else the one picked while it is decoded, else the one that
/// sent the newest character. `shown` is the one of the last frame: it stays until it has sent nothing for [`BAR_STAY_S`] while another one did,
/// because on a band with several signals the newest character is at another one many times a second.
fn bar_track(
    tracks: &[TrackEntry],
    listening: Option<f64>,
    selected: Option<u32>,
    shown: Option<u32>,
) -> Option<&TrackEntry> {
    let decoded = |t: &&TrackEntry| t.state == TrackState::Decoding;
    let with_text = || tracks.iter().filter(|t| !t.text.trim().is_empty());
    let newest = with_text().max_by(|a, b| a.t_text.total_cmp(&b.t_text));
    let stays = |t: &&TrackEntry| newest.is_some_and(|n| n.t_text - t.t_text < BAR_STAY_S);
    let by_id = |id: Option<u32>| move |t: &&TrackEntry| Some(t.id) == id;
    heard_row(tracks, listening, selected)
        .and_then(|id| tracks.iter().filter(decoded).find(by_id(Some(id))))
        .or_else(|| tracks.iter().filter(decoded).find(by_id(selected)))
        .or_else(|| with_text().find(by_id(shown)).filter(stays))
        .or(newest)
}

/// The one row of the table that is heard at `listening` (baseband, Hz): the ♪ mark, the selection, the small window and Ctrl+Shift+C all take
/// it. The frequency of a row follows its station (T70.6), the listener stays where the click was, so it is seldom the same to the hertz.
/// The first that fits:
/// - the row that was clicked (`picked`) while it is decoded and within the filter: a neighbour that it passes does not take its place;
/// - the nearest decoded row within [`SAME_HZ`]: the station came back on a new row;
/// - the clicked row without a decoder (none was free, or it ended) at that very frequency: the operator listens by ear or waits there;
/// - the nearest decoded row within the filter;
/// - the row without a decoder at that very frequency that has the newest text.
pub(crate) fn heard_row(
    tracks: &[TrackEntry],
    listening: Option<f64>,
    picked: Option<u32>,
) -> Option<u32> {
    let at = listening?;
    let away = |t: &TrackEntry| (at - t.bb_hz).abs();
    let is_picked = |t: &&TrackEntry| Some(t.id) == picked;
    let (decoded, rest): (Vec<_>, Vec<_>) =
        tracks.iter().partition(|t| t.state == TrackState::Decoding);
    let nearest = |hz: f64| {
        let within = decoded.iter().copied().filter(|t| away(t) <= hz);
        within.min_by(|a, b| away(a).total_cmp(&away(b)))
    };
    let there = || rest.iter().copied().filter(|t| away(t) < 1.0);
    let clicked = decoded.iter().copied().find(is_picked);
    clicked
        .filter(|t| away(t) <= HEARD_HZ)
        .or_else(|| nearest(SAME_HZ))
        .or_else(|| there().find(is_picked))
        .or_else(|| nearest(HEARD_HZ))
        .or_else(|| there().max_by(|a, b| a.t_text.total_cmp(&b.t_text)))
        .map(|t| t.id)
}

/// The row that looks selected in the table and in the picture: after a click on a signal the one that is heard now ([`heard_row`]), or the
/// clicked one while nothing is; none after a click on an empty place.
fn shown_pick(tracks: &[TrackEntry], listening: Option<f64>, picked: Option<u32>) -> Option<u32> {
    picked?;
    heard_row(tracks, listening, picked).or(picked)
}

/// How long the listened station has to be out of the filter before the strip says so, seconds of the stream.
const MOVED_AFTER_S: f64 = 2.0;

impl BandUi {
    /// Once per look: whether the station that had the ♪ mark drifted out of the filter and no other row took the mark.
    fn watch_station(&mut self) {
        let Some(at) = self.listening else {
            (self.mark, self.away_since) = (None, None);
            return;
        };
        if self.mark.is_some_and(|(_, was)| was != at) {
            (self.mark, self.away_since) = (None, None);
        }
        let decoded = |tracks: &[TrackEntry], id: u32| {
            let mut all = tracks.iter();
            all.find(|t| t.id == id && t.state == TrackState::Decoding)
                .map(|t| t.bb_hz)
        };
        if let Some(id) = heard_row(&self.tracks, self.listening, self.selected) {
            self.mark = decoded(&self.tracks, id).map(|_| (id, at));
            self.away_since = None;
            return;
        }
        match self.mark.and_then(|(id, _)| decoded(&self.tracks, id)) {
            Some(bb) if (bb - at).abs() > HEARD_HZ => {
                self.away_since.get_or_insert(self.time_s);
            }
            Some(_) => self.away_since = None,
            None => (self.mark, self.away_since) = (None, None),
        }
    }

    /// The listened station that is elsewhere now, once it has been for [`MOVED_AFTER_S`].
    fn moved_station(&self) -> Option<&TrackEntry> {
        let since = self.away_since?;
        let (id, _) = self.mark?;
        let row = self.tracks.iter().find(|t| t.id == id);
        row.filter(|_| self.time_s - since >= MOVED_AFTER_S)
    }
}

/// The picture is this wide or wider: a caption stands at the left end of the line of a missing piece, points.
const AWAY_CAPTION_W: f32 = 600.0;

/// A line of 2 points across the picture where sound is missing, between the last row before and the first one after, with how long at its left
/// end when there is room. It lies over the picture: no row and no colour of the picture changes.
fn away_lines(
    painter: &egui::Painter,
    theme: &crate::theme::Theme,
    picture: &BandPicture,
    image: egui::Rect,
) {
    for (newer, away_s) in picture.aways() {
        // the newest row is at the top: below the row that came first after the loss
        let y = image.top() + (newer + 1) as f32 / KEEP_ROWS as f32 * image.height();
        if y >= image.bottom() {
            continue;
        }
        painter.line_segment(
            [egui::pos2(image.left(), y), egui::pos2(image.right(), y)],
            egui::Stroke::new(2.0, theme.text_dim),
        );
        if image.width() < AWAY_CAPTION_W {
            continue;
        }
        let text = fill(txt().band_away, &[&format!("{away_s:.0}")]);
        let words = painter.layout_no_wrap(text, egui::FontId::proportional(11.0), theme.text_dim);
        let size = words.size() + egui::vec2(8.0, 0.0);
        // above the line, over the newer rows; below it when the line is at the very top
        let above = y - 1.0 - size.y;
        let top = if above >= image.top() { above } else { y + 1.0 };
        let back = egui::Rect::from_min_size(egui::pos2(image.left(), top), size);
        painter.rect_filled(back, 0.0, theme.bg_window);
        painter.galley(back.min + egui::vec2(4.0, 0.0), words, theme.text_dim);
    }
}

/// The picture of the stream: the rows the thread made, newest last, on the axis of one centre frequency.
#[derive(Default)]
pub struct BandPicture {
    rows: VecDeque<Vec<f32>>,
    /// The same rows with every bin of the spectrum, for a zoomed view (FUNC8.4).
    pub(crate) fine: BinRows,
    /// The centre frequency the rows are on.
    pub center_hz: Option<f64>,
    /// The lowest baseband frequency (the middle of the first column) and the width of a column, Hz.
    pub geometry: (f64, f64),
    /// The smoothed noise floor and peak of the newest rows, dB.
    levels: Option<(f32, f32)>,
    /// How many rows came (the picture changed when it does).
    pub version: u64,
    /// Where sound is missing: the number of the first row after it ([`BandPicture::version`] then) and for how long, seconds; the oldest first.
    breaks: VecDeque<(u64, f64)>,
}

impl BandPicture {
    /// Takes a row; a row on another centre frequency (or of another width) starts the picture again.
    pub fn push(&mut self, row: WaterRow, geometry: (f64, f64)) {
        let other = self.center_hz != row.center_hz
            || self.rows.front().is_some_and(|r| r.len() != row.db.len());
        if other {
            self.rows.clear();
            self.fine.clear();
            self.levels = None;
            self.breaks.clear();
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
        self.fine.push(row.bins);
        self.version += 1;
        while self
            .breaks
            .front()
            .is_some_and(|(n, _)| n + KEEP_ROWS as u64 <= self.version)
        {
            self.breaks.pop_front();
        }
    }

    /// Sound was missing for `away_s` seconds before the newest row.
    pub(crate) fn mark_away(&mut self, away_s: f64) {
        self.breaks.push_back((self.version, away_s));
    }

    /// The places where sound is missing that are still in the picture: how many rows are newer than each, and for how long it was.
    pub(crate) fn aways(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        let rows = self.breaks.iter();
        rows.map(|(n, away)| ((self.version - n) as usize, *away))
    }

    /// How many rows the picture has.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The columns of a row, 0 without any.
    pub(crate) fn columns(&self) -> usize {
        self.rows.front().map_or(0, Vec::len)
    }

    /// The row `age` back from the newest, dB.
    pub(crate) fn row(&self, age: usize) -> Option<&[f32]> {
        let i = self.rows.len().checked_sub(1 + age)?;
        self.rows.get(i).map(Vec::as_slice)
    }

    /// The scale of the colours, that of the whole band also in a zoomed view: the level of the darkest and the width, dB.
    pub(crate) fn scale(&self, range_db: f32) -> (f32, f32) {
        let (floor, peak) = self.levels.unwrap_or((0.0, 0.0));
        crate::waterfall::scale_of_active(floor, peak, floor, range_db, true)
    }

    /// The columns that are shown: the usable part of the band, `[from, to)`; the rest is the edge of the filter of the receiver.
    pub fn usable_columns(&self) -> (usize, usize) {
        let n = self.columns();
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
        let (lo, span) = self.scale(range_db);
        for r in 0..h {
            match self.row(r) {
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

/// How long the sentence of a computer that cannot keep up stays after it was last so, seconds.
const SLOW_HOLD_S: f64 = 10.0;

/// The sentence of a computer that cannot keep up: it comes when there are fewer decoders than the settings ask for and a row has none, and
/// stays [`SLOW_HOLD_S`] after that was last so, so that it does not blink.
#[derive(Default)]
pub struct SlowNote {
    /// The number asked for, the number in force and the second when it was last so.
    said: Option<(usize, usize, f64)>,
}

impl SlowNote {
    /// One look at the thread at the second `now_s` of the window: `most` decoders are asked for, `now` are in force and `without` says
    /// whether a row has none.
    pub fn look(&mut self, most: usize, now: usize, without: bool, now_s: f64) {
        if now < most && without {
            self.said = Some((most, now, now_s));
        } else if self
            .said
            .is_some_and(|(_, _, at)| now_s - at >= SLOW_HOLD_S)
        {
            self.said = None;
        }
    }

    /// The numbers the sentence says (asked for, in force); `None` while there is no sentence.
    pub fn says(&self) -> Option<(usize, usize)> {
        self.said.map(|(most, now, _)| (most, now))
    }
}

/// What the window keeps for the band mode.
#[derive(Default)]
pub struct BandUi {
    /// Whether the strip says that the computer cannot keep up.
    slow: SlowNote,
    /// The picture of the stream.
    pub picture: BandPicture,
    /// The table of signals at the last look.
    pub tracks: Vec<TrackEntry>,
    /// The track picked in the table (kept by number).
    pub selected: Option<u32>,
    /// The track whose text the small window shows.
    pub shown: Option<u32>,
    /// The baseband frequency listened to, as the thread reported it.
    pub listening: Option<f64>,
    /// The decoded row that had the ♪ mark last and the frequency listened to then.
    mark: Option<(u32, f64)>,
    /// Since which second of the stream that row is decoded out of the filter.
    away_since: Option<f64>,
    /// The id of the button "Follow" as drawn last (the tests give it the focus).
    #[cfg(test)]
    follow_id: Option<egui::Id>,
    /// Counters read at the last look: signals found, seconds of the stream.
    pub found: u64,
    /// See [`BandUi::found`].
    pub time_s: f64,
    /// The most decoders the settings ask for and the number in force at the last look (both 0 before the first).
    pub max_tracks: usize,
    /// See [`BandUi::max_tracks`].
    pub budget: usize,
    /// The link, overload and the lost frames at the last look.
    pub link: Option<cw_sdr::LinkState>,
    /// See [`BandUi::link`].
    pub overload: bool,
    /// See [`BandUi::link`].
    pub lost: u64,
    /// Whether holes come so often that callsigns are missing ([`crate::lost`]).
    pub lost_watch: crate::lost::LostWatch,
    pub lossy: bool,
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
    /// The version of the picture the texture shows, whether it has the one tint of the night palette, and the piece of a zoomed view.
    texture_version: (u64, bool, Option<Piece>),
    /// The zoomed view (baseband Hz) and what goes with it (FUNC8.4); never saved.
    pub(crate) wf: ViewState,
    /// The centre frequency the zoomed view is on.
    pub(crate) view_center: Option<f64>,
    /// The baseband frequency that the last click in the picture asked to hear, until the thread reports it: the view does not follow that one.
    pub(crate) asked: Option<f64>,
    /// The signal that the last click in the picture picked: the table brings its row in sight once.
    pub(crate) row_wanted: Option<u32>,
    /// The volume of the sound, 0 to 1.
    pub volume: f32,
    /// The decoders were started with the second opinion.
    pub second: bool,
    /// The area and the contest the decoders were started with ([`crate::settings::ProfileKey::in_force`]).
    pub profile: Option<crate::settings::ProfileKey>,
    /// The band was started with the decoding of RTTY.
    pub rtty: bool,
    /// The band mode was stopped and its last table stays on the screen, until the next start of a source or a Clear (T67.50a).
    pub stopped: bool,
    /// When it was stopped, Unix seconds.
    pub stopped_at: Option<f64>,
}

impl BandUi {
    /// Decides once per look at the thread whether the strip says that the computer is too slow.
    fn look_slow(&mut self, now_s: f64) {
        let without = self
            .tracks
            .iter()
            .any(|t| matches!(t.state, TrackState::Skipped | TrackState::Shed));
        self.slow.look(self.max_tracks, self.budget, without, now_s);
    }
}

impl CwApp {
    /// Opens the receiver of the settings and starts the band mode. A failure is the banner; nothing is left running.
    pub(crate) fn start_band(&mut self) {
        self.start_band_with(true);
    }

    /// [`CwApp::start_band`]; `realtime` = false lets the Demo run as fast as it is read (the tests). The receiver and the model are opened on a
    /// thread of their own; [`CwApp::start_band_opened`] goes on with them.
    pub(crate) fn start_band_with(&mut self, realtime: bool) {
        self.error_closed = None;
        self.iq_offer = None;
        let model_dir = if self.extra.sdr.band_rtty {
            None
        } else {
            let Some(dir) = self.model_path(crate::settings::DecoderChoice::NeuralSmall) else {
                self.ui_error = Some(txt().iq_run_no_model.to_string());
                return;
            };
            Some(dir)
        };
        self.open_receiver(OpenFor::Band(model_dir), realtime);
    }

    /// What the context of the decoders of the band is made from, as the settings are now; RTTY has none.
    pub(crate) fn band_context(&self) -> Option<cw_engine::ContextConfig> {
        if self.extra.sdr.band_rtty {
            return None;
        }
        let dir = self.exe_dir.as_deref();
        self.extra.context_config_band(dir, &self.cwd)
    }

    /// Goes on with the opened receiver of the band mode. What was opened decides the emission: without a model it is RTTY, whatever the
    /// settings say by now.
    pub(crate) fn start_band_opened(
        &mut self,
        rx: cw_sdr::Receiver,
        name: String,
        model: Option<std::sync::Arc<cw_decode::Model>>,
        loaded: LoadedContext,
    ) {
        let rtty = model.is_none();
        let device = self.extra.listen_device.clone();
        let now = if rtty { None } else { self.band_context() };
        let second = now.is_some();
        let same = now == loaded.of;
        let context = now.map(|now| match same {
            true => BandContext::Loaded(loaded.context),
            false => BandContext::ToLoad(Box::new(now)),
        });
        match BandRun::start(
            rx,
            name,
            model,
            self.extra.sdr.band_limit(),
            rtty,
            device,
            context,
        ) {
            Ok(run) => {
                self.wide_detach();
                self.input_name = run.name.clone();
                self.band_ui = BandUi {
                    volume: 0.5,
                    second,
                    profile: Some(crate::settings::ProfileKey::of(&self.extra).in_force()),
                    rtty,
                    ..self.band_ui.next()
                };
                run.volume(0.5);
                self.band = Some(run);
                self.sdr_ui.refused = None;
                self.ui_error = None;
            }
            Err(e) => self.ui_error = Some(e),
        }
    }

    /// What to say about the chosen contest and the band mode (T67.33b), the more important first: an RTTY contest while the mode reads (or
    /// would read after Start) CW only; another area or contest than the one the running decoders were started with. Without the second
    /// opinion the decoders have no context, so nothing of the contest reaches them.
    pub(crate) fn band_contest_notes(&self) -> Vec<&'static str> {
        use crate::settings::{ProfileChoice, ProfileKey};
        let runs = self.band.is_some();
        let rtty_read = match runs {
            true => self.band_ui.rtty,
            false => self.extra.sdr.band_rtty,
        };
        let rtty_contest = self.extra.profile == ProfileChoice::Contest
            && self
                .contest_entry()
                .is_some_and(|e| e.mode == cw_lang::contest::ContestMode::Rtty);
        let now = ProfileKey::of(&self.extra).in_force();
        let old = runs && self.band_ui.second && self.band_ui.profile.as_ref() != Some(&now);
        let mut notes = Vec::new();
        if self.band_is_meant() && rtty_contest && !rtty_read {
            notes.push(txt().band_rtty_contest);
        }
        if self.band_is_meant() && self.extra.sdr.had_both && !rtty_read {
            notes.push(txt().band_no_both);
        }
        if old {
            notes.push(txt().band_profile_old);
        }
        notes
    }

    /// Ends the band mode (the thread, the receiver and the helper with it).
    pub(crate) fn stop_band(&mut self) {
        if self.band.take().is_none() {
            return;
        }
        // a run that read CW could show that "Also decode RTTY" is gone: the note has done its work
        if !self.band_ui.rtty {
            self.extra.sdr.had_both = false;
        }
        let ui = &mut self.band_ui;
        ui.listening = None;
        // nothing is decoded any more; a word that was being sent is not whole, so it does not become a callsign
        ui.stopped = !ui.tracks.is_empty();
        ui.stopped_at = crate::app::system_unix_s();
        for t in &mut ui.tracks {
            if t.state == TrackState::Decoding {
                t.state = TrackState::Ended;
            }
        }
    }

    /// Whether the window shows the band mode: it runs, or its last table stays after Stop.
    pub(crate) fn band_shown(&self) -> bool {
        // (the Learn area has the place to itself: the table is there again when the area is left)
        let learn = self.extra.workspace_kind() == crate::workspace::Workspace::Learn;
        self.band.is_some() || (self.band_ui.stopped && !learn)
    }

    /// The last table goes when another source begins (once per frame of the window).
    pub(crate) fn end_stopped_band(&mut self) {
        if self.worker.is_some() || self.sdr.is_some() || self.band.is_some() {
            self.drop_stopped_band();
        }
    }

    /// Another source begins or a file is opened: the last table goes, and with it the one that a Clear took away a moment ago.
    pub(crate) fn drop_stopped_band(&mut self) {
        if self.band_ui.stopped {
            self.band_ui = BandUi::default();
        }
        if self.band_cleared.take().is_some() {
            self.clear_undo = None;
        }
    }

    /// The strip over the last table: that the band mode is stopped, and the button that takes the table away.
    pub(crate) fn band_stopped_strip(&mut self, ui: &mut egui::Ui) {
        // `21:14 UTC`: how old the table is
        let at = self.band_ui.stopped_at.unwrap_or_default().max(0.0) as u64;
        let date = crate::replay_ui::film_date(at);
        let words = if self.connecting() {
            txt().band_stopped_opening
        } else {
            txt().band_stopped
        };
        let said = fill(words, &[date.get(11..).unwrap_or(&date)]);
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(self.theme.warn, format!("\u{25a0} {said}"));
            if ui.button(txt().clear).clicked() {
                self.clear_text();
            }
        });
    }

    /// Once per frame: takes what the thread has made into the window's own state and asks for the next frame.
    pub(crate) fn band_tick(&mut self, ctx: &egui::Context) {
        let Some(run) = self.band.as_ref() else {
            return;
        };
        let ui = &mut self.band_ui;
        let mut error = None;
        let mut answers = Vec::new();
        let mut heard = ui.listening;
        run.with_view(|v| {
            let geometry = v.geometry;
            while let Some(row) = v.rows.pop_front() {
                let t_s = row.t_s;
                ui.picture.push(row, geometry);
                // (a break whose own row did not wait for the window goes to the next one)
                while v.breaks.front().is_some_and(|(t, _)| *t <= t_s) {
                    if let Some((_, away)) = v.breaks.pop_front() {
                        ui.picture.mark_away(away);
                    }
                }
            }
            ui.tracks = v.tracks.clone();
            ui.found = v.found;
            ui.time_s = v.time_s;
            (ui.max_tracks, ui.budget) = (v.max_tracks, v.budget);
            ui.link = v.link;
            ui.overload = v.overload;
            ui.lost = v.counters.lost_frames + v.counters.ring_drops;
            let holes = v.counters.overflows + v.counters.ring_drops;
            ui.lossy = ui.lost_watch.look(holes, v.time_s);
            ui.center_hz = v.settings.as_ref().map_or(0.0, |s| s.center_hz);
            ui.rate = v.rate;
            heard = v.listening;
            ui.sound_error = v
                .sound_error
                .as_ref()
                .map(crate::iqlisten::ListenError::text);
            error = v.error.clone();
            if v.decoder_failed.is_some() {
                self.state.decoder_failed.clone_from(&v.decoder_failed);
            }
            if let (false, Some(s)) = (v.answers.is_empty(), &v.settings) {
                answers.push((s.clone(), std::mem::take(&mut v.answers)));
            }
        });
        ui.keep_view();
        ui.hears(heard);
        ui.look_slow(ctx.input(|i| i.time));
        ui.watch_station();
        ui.go_with_the_station(ctx.input(|i| i.time));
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

    /// The signal of the small window ([`bar_track`]): its radio frequency in kHz with a tenth, and the end of its text.
    pub(crate) fn band_bar_text(&mut self) -> Option<(String, String)> {
        let ui = &mut self.band_ui;
        let t = bar_track(&ui.tracks, ui.listening, ui.selected, ui.shown);
        ui.shown = t.map(|t| t.id);
        let t = t?;
        let rf = t.rf_hz.unwrap_or(ui.center_hz + t.bb_hz);
        Some((crate::rig::khz_text(rf), t.text.clone()))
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
        let mut follow = None;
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
                    let rtty = if self.band.is_some() {
                        self.band_ui.rtty
                    } else {
                        self.extra.sdr.band_rtty
                    };
                    set = Some(sdr::band_centre(band, dial, rtty));
                }
            }
            if let Some(n) = &self.band_ui.centre_note {
                ui.colored_label(self.theme.warn, n);
            }
            let who = crate::sdr_ui::shown_name(self.band.as_ref().map_or("", |run| &run.name));
            let link = self.band_ui.link.unwrap_or(cw_sdr::LinkState::Connecting);
            let colour = crate::sdr_ui::status_colour(&self.theme, link);
            let status = fill(
                txt().sdr_status,
                &[
                    who,
                    &format!("{}", self.band_ui.rate / 1000),
                    link_text(link),
                ],
            );
            strip_line(ui, body_width(ui, &status));
            ui.colored_label(colour, status);
            if self.band_ui.overload {
                ui.colored_label(self.theme.error, txt().overload)
                    .on_hover_text(txt().sdr_overload_tip);
            }
            let decoding = self
                .band_ui
                .tracks
                .iter()
                .filter(|t| t.state == TrackState::Decoding)
                .count();
            let status = fill(
                txt().band_status,
                &[&self.band_ui.found.to_string(), &decoding.to_string()],
            );
            strip_line(ui, body_width(ui, &status));
            ui.label(status);
            // after Stop the sentence is gone with the receiver
            let slow = self.band_ui.slow.says().filter(|_| self.band.is_some());
            let warn = self.theme.warn;
            let say_slow = |ui: &mut egui::Ui, (most, now): (usize, usize)| {
                let text = fill(txt().band_slow, &[&now.to_string()]);
                strip_line(ui, body_width(ui, &text));
                ui.colored_label(warn, text).on_hover_text(fill(
                    txt().band_slow_tip,
                    &[&most.to_string(), &now.to_string()],
                ));
            };
            match self.band_ui.listening {
                Some(bb) => {
                    if let Some(slow) = slow {
                        say_slow(ui, slow);
                    }
                    let rf = self.band_ui.center_hz + bb;
                    let text = fill(txt().band_listening, &[&sdr::dial_text(rf, comma)]);
                    strip_line(ui, body_width(ui, &text));
                    ui.label(text);
                    if ui.button(txt().band_listen_stop).clicked() {
                        stop_listen = true;
                    }
                    // after the button, so that nothing before it moves when the note comes
                    let moved = self.band_ui.moved_station();
                    if let Some((id, there)) = moved.map(|t| (t.id, t.bb_hz)) {
                        let rf = sdr::dial_text(self.band_ui.center_hz + there, comma);
                        let note = fill(txt().band_moved, &[&rf]);
                        let pad = 2.0 * ui.spacing().button_padding.x;
                        let gap = ui.spacing().item_spacing.x;
                        let button = body_width(ui, txt().band_follow) + pad;
                        strip_line(ui, body_width(ui, &note) + gap + button);
                        ui.colored_label(self.theme.warn, note);
                        let resp = ui.button(txt().band_follow);
                        #[cfg(test)]
                        {
                            self.band_ui.follow_id = Some(resp.id);
                        }
                        if resp.clicked() {
                            follow = Some(id);
                        }
                    }
                }
                // in place of the hint, so that the rows of the strip do not jump
                None => match slow {
                    Some(slow) => say_slow(ui, slow),
                    None => {
                        strip_line(ui, body_width(ui, txt().band_click_tip));
                        ui.weak(txt().band_click_tip);
                    }
                },
            }
            let mut vol = self.band_ui.volume;
            // the slider does not wrap by itself: it goes to the next row together with its name
            let gap = ui.spacing().item_spacing.x;
            let volume_w = body_width(ui, txt().band_volume) + gap + ui.spacing().slider_width;
            if ui.available_size_before_wrap().x < volume_w {
                crate::topbar::strip_row(ui);
            }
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
            let notes = self.band_contest_notes();
            if let Some(n) = notes.first().filter(|_| self.band.is_some()) {
                let text = egui::RichText::new(*n).color(self.theme.warn);
                ui.add(egui::Label::new(text).wrap());
            }
            // last, so that nothing moves aside for it; a long text of a driver goes on in the next row
            if self.band_ui.lost > 0 {
                let (lost, lossy) = (self.band_ui.lost, self.band_ui.lossy);
                crate::sdr_ui::lost_part(ui, &self.theme, lost, self.band_ui.rate, lossy);
            }
            if let Some(n) = &self.sdr_ui.refused {
                let text = egui::RichText::new(n).color(self.theme.warn);
                ui.add(egui::Label::new(text).wrap());
            }
        });
        if let Some(hz) = set {
            self.band_set_centre(hz);
        }
        if stop_listen {
            (self.band_ui.mark, self.band_ui.away_since) = (None, None);
            if let Some(run) = &self.band {
                run.listen_stop();
            }
        }
        if let Some(id) = follow {
            self.band_pick(id);
        }
    }

    /// The whole window of the band mode: the picture over the table of signals.
    pub(crate) fn band_view(&mut self, ui: &mut egui::Ui) {
        self.end_copied_note();
        let h = ui.available_height();
        let picture_h = (h * 0.5).clamp(120.0, 420.0);
        egui::Panel::top("band-picture")
            .resizable(true)
            .default_size(picture_h)
            .size_range(80.0..=(h * 0.8).max(120.0))
            .show(ui, |ui| self.band_picture_ui(ui));
        egui::CentralPanel::default_margins().show(ui, |ui| self.band_table_ui(ui));
    }

    /// The picture of the band with its axis, the marks over it and the row of buttons under it.
    pub(crate) fn band_picture_ui(&mut self, ui: &mut egui::Ui) {
        let place = ui.available_rect_before_wrap();
        self.cq.top = place.bottom();
        // the row of the buttons is under the picture, as in the ordinary waterfall
        let (rect, bar) = place.split_top_bottom_at_y(place.bottom() - BAR_H);
        let marks = self.cq_marks();
        let axis_h = 18.0;
        let image_rect = egui::Rect::from_min_max(rect.min + egui::vec2(0.0, axis_h), rect.max);
        let style = self.wf_style();
        let range = self.extra.wf_range_db;
        // the night palette has one tint here too, as in the view of an IQ file (B3 of the second UX review)
        let amber = self.theme.wf_amber;
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let ui_state = &mut self.band_ui;
        ui_state.wf.on_screen = true;
        // before the picture is made, so that a gesture is seen in its own frame
        ui_state.band_gestures(ui, &response, image_rect);
        let zoom = ui_state.wf.zoom;
        let piece = zoom.map(|v| ui_state.picture.piece(v, ui_state.texture_version.2));
        let version = (ui_state.picture.version, amber.is_some(), piece);
        if version != ui_state.texture_version || ui_state.texture.is_none() {
            let (w, h, rgba) = match piece {
                Some(p) => ui_state.picture.rgba_piece(p, range, &style),
                None => ui_state.picture.rgba(range, &style),
            };
            if w > 0 {
                let image = crate::waterfall::color_image(w, h, &rgba, amber);
                let options = if self.extra.wf_smooth_image {
                    egui::TextureOptions::LINEAR
                } else {
                    egui::TextureOptions::NEAREST
                };
                ui_state.texture = Some(ui.ctx().load_texture("band-picture", image, options));
                ui_state.texture_version = version;
            }
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, self.theme.bg_window);
        let center = ui_state.picture.center_hz.unwrap_or(ui_state.center_hz);
        if let Some(tex) = &ui_state.texture {
            let (u0, u1) = match (zoom, piece) {
                (Some(v), Some(p)) => ui_state.picture.part(p, v),
                _ => (0.0, 1.0),
            };
            painter.image(
                tex.id(),
                image_rect,
                egui::Rect::from_min_max(egui::pos2(u0, 0.0), egui::pos2(u1, 1.0)),
                egui::Color32::WHITE,
            );
        }
        away_lines(&painter, &self.theme, &ui_state.picture, image_rect);
        let mut under: Option<(f64, String)> = None;
        if ui_state.picture.limits().is_some() {
            let view = ui_state.seen();
            let x_of = |bb: f64| -> f32 {
                let u = (bb - view.lo) / view.width();
                image_rect.left() + (u as f32) * image_rect.width()
            };
            let bb_at = |x: f32| -> f64 {
                let u = f64::from((x - image_rect.left()) / image_rect.width());
                view.lo + u * view.width()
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
                let text = match zoom {
                    Some(_) => crate::band_zoom::tick_text(f, step),
                    None => sdr::dial_text(f, comma)
                        .trim_end_matches('0')
                        .trim_end_matches(['.', ','])
                        .to_string(),
                };
                let ink = self.theme.text_dim;
                let label = painter.layout_no_wrap(text, egui::FontId::monospace(10.0), ink);
                let at = egui::pos2(x + 2.0, rect.top() + 1.0);
                // no half of a number at the edge of a zoomed view
                if zoom.is_none() || at.x + label.size().x <= rect.right() {
                    painter.galley(at, label, ink);
                }
                f += step;
            }
            // the signals: a line at the frequency and the number
            let picked_row = shown_pick(&ui_state.tracks, ui_state.listening, ui_state.selected);
            for t in &ui_state.tracks {
                if t.state != TrackState::Decoding {
                    continue;
                }
                let x = x_of(t.bb_hz);
                if x < image_rect.left() || x > image_rect.right() {
                    continue;
                }
                let picked = picked_row == Some(t.id);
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
            for (i, (rf, on, words)) in marks.into_iter().enumerate() {
                let half = crate::cqplace_ui::MARK_HALF_HZ;
                let (a, b) = (x_of(rf - center - half), x_of(rf - center + half));
                let mid = 0.5 * (a + b);
                let seen = match zoom {
                    // near by a place is wide: a part of it is seen when its middle is not
                    Some(_) => b > image_rect.left() && a < image_rect.right(),
                    None => mid >= image_rect.left() && mid <= image_rect.right(),
                };
                if !seen {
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
                // the number stands in the part that is seen
                let part = match zoom {
                    Some(_) => area.intersect(image_rect).center().x,
                    None => mid,
                };
                let at =
                    egui::pos2(part, area.bottom() - 3.0) - egui::vec2(0.5, 1.0) * number.size();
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
        }
        self.band_edge_sign(&painter, image_rect);
        self.band_hover(&response, image_rect, under.as_ref().map(|u| u.1.clone()));
        let clicked = response
            .interact_pointer_pos()
            .filter(|p| response.clicked() && image_rect.contains(*p));
        if let Some(pos) = clicked {
            if let Some(sign) = self.band_ui.wf.sign_at(pos) {
                // back to the station that is heard; nothing is tuned
                let width = self.band_ui.seen().width();
                self.band_ui
                    .show(self.band_ui.limits().around(sign.hz, width));
            } else {
                // near by a place is wide, and one listens before one calls: the click chooses it and listens
                let listen = under.is_none() || self.band_ui.wf.zoom.is_some();
                if let Some((rf, _)) = under {
                    self.cq_select(rf);
                }
                if listen && self.band_ui.picture.limits().is_some() {
                    self.band_click(pos, image_rect);
                }
            }
        }
        self.band_zoom_bar(ui, bar);
        ui.advance_cursor_after_rect(place);
    }

    /// A click in the picture `pic` listens at the frequency under it; the nearest signal of the table is picked with it.
    fn band_click(&mut self, pos: egui::Pos2, pic: egui::Rect) {
        let ui_state = &mut self.band_ui;
        let width = f64::from(pic.width().max(1.0));
        let bb = ui_state.hz_at((pos.x - pic.left()) / pic.width().max(1.0));
        let reach = crate::band_zoom::pick_reach_hz(ui_state.seen().width() / width);
        let near = ui_state
            .tracks
            .iter()
            .filter(|t| t.state == TrackState::Decoding || ui_state.stopped)
            .min_by(|a, b| (a.bb_hz - bb).abs().total_cmp(&(b.bb_hz - bb).abs()))
            .filter(|t| (t.bb_hz - bb).abs() <= reach)
            .map(|t| (t.id, t.bb_hz));
        let at = near.map_or(bb, |(_, f)| f);
        ui_state.selected = near.map(|(id, _)| id);
        ui_state.row_wanted = ui_state.selected;
        ui_state.asked = Some(at);
        ui_state.wf.clicked_hz = Some(at);
        if let Some(run) = &self.band {
            run.listen_bb(at);
        }
    }

    /// The table of the signals.
    pub(crate) fn band_table_ui(&mut self, ui: &mut egui::Ui) {
        let comma = crate::strings::lang().decimal_comma();
        if self.band_ui.tracks.is_empty() {
            ui.weak(txt().band_empty);
            return;
        }
        let center = self.band_ui.center_hz;
        let tracks = &self.band_ui.tracks;
        let (listening, selected) = (self.band_ui.listening, self.band_ui.selected);
        let heard = heard_row(tracks, listening, selected);
        let picked_row = shown_pick(tracks, listening, selected);
        let wanted = self.band_ui.row_wanted.take();
        let mut pick: Option<u32> = None;
        let text_pt = crate::textpanel::table_text_size(self.extra.text_size_pt);
        // the height of a row is that of its text: with that of a button half as many signals fit
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 2.0;
        let text_font = egui::FontId::monospace(text_pt);
        // whole points: only the rows in sight are drawn, and the scroll finds them by their number, so a row has to be as tall as the
        // grid makes it (a fraction of a point adds up to whole rows over some hundred of them)
        let line_h = row_h.max(ui.fonts_mut(|f| f.row_height(&text_font))).ceil();
        let spacing = ui.spacing_mut();
        spacing.interact_size.y = row_h;
        spacing.button_padding.y = 0.0;
        spacing.item_spacing.y = 2.0;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, line_h, tracks.len() + 1, |ui, rows| {
                // the stripes run to the right edge of the panel (U21)
                let right = ui.max_rect().right();
                // the picked signal is brought in sight by its place in the table: a row that is not drawn cannot scroll itself there.
                // (row 0 of the content is the header; the rows drawn begin at `rows.start`)
                if let Some(i) = wanted.and_then(|id| tracks.iter().position(|t| t.id == id)) {
                    let step = line_h + ui.spacing().item_spacing.y;
                    let top = ui.max_rect().top() + (i as f32 + 1.0 - rows.start as f32) * step;
                    // just so far that it is seen with a whole row between it and either edge (T44.45: the edge is dimmed), as far as the
                    // table and the height of its view allow
                    let around = step.min((ui.clip_rect().height() - line_h) / 2.0).max(0.0);
                    let row = egui::Rect::from_min_max(
                        egui::pos2(ui.max_rect().left(), top - around),
                        egui::pos2(right, top + line_h + around),
                    );
                    ui.scroll_to_rect(row, None);
                }
                egui::Grid::new("band-table")
                    .striped(true)
                    .num_columns(4)
                    .min_row_height(line_h)
                    .start_row(rows.start)
                    .show(ui, |ui| {
                        if rows.start == 0 {
                            ui.strong(txt().band_col_freq);
                            ui.strong(txt().band_col_snr);
                            ui.strong(txt().band_col_state);
                            crate::textpanel::fill_cell(ui, right, |ui| {
                                ui.strong(txt().band_col_text)
                            });
                            ui.end_row();
                        }
                        let on_stripe = self.theme.on_stripe();
                        for row_index in rows.start.max(1)..rows.end {
                            let i = row_index - 1;
                            let t = &tracks[i];
                            let theme = crate::textpanel::stripe_theme(i, &self.theme, &on_stripe);
                            let rf = t.rf_hz.unwrap_or(center + t.bb_hz);
                            let picked = picked_row == Some(t.id);
                            let listened = heard == Some(t.id);
                            // the whole row is the place to click (B5 of the second UX review): what is empty in it lies under the cells, whose
                            // texts can still be marked with the mouse
                            let min = ui.cursor().left_top();
                            let row =
                                egui::Rect::from_min_max(min, egui::pos2(right, min.y + line_h));
                            let under = ui
                                .interact(
                                    row,
                                    ui.scope_id().with(("row", t.id)),
                                    egui::Sense::CLICK,
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            let label = format!(
                                "{}{}",
                                if listened { "♪ " } else { "" },
                                sdr::dial_text(rf, comma)
                            );
                            let clicked = [
                                under,
                                ui.selectable_label(picked, label),
                                ui.label(format!("{:.0}", t.snr_db)),
                                ui.label(state_text(t.state)),
                                crate::textpanel::fill_cell(ui, right, |ui| {
                                    self.band_text_ui(ui, right, t, text_pt, theme)
                                }),
                            ];
                            if clicked.iter().any(egui::Response::clicked) {
                                pick = Some(t.id);
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(id) = pick {
            self.band_pick(id);
        }
    }

    /// What a click on the row of track `id` does: it is selected and listened to.
    fn band_pick(&mut self, id: u32) {
        self.band_ui.selected = Some(id);
        // at once, and also when it is heard already and the view was moved away from it
        if let Some(t) = self.band_ui.tracks.iter().find(|t| t.id == id) {
            self.band_ui.show_heard(t.bb_hz);
        }
        if let Some(run) = &self.band {
            run.listen_track(id);
        }
    }
}

impl CwApp {
    /// The decoded text of a signal in the table, in the colours and the type of the other decoded texts: its end (the newest characters) when the
    /// whole does not fit in the row, which ends at `right`; the whole is on hover then.
    fn band_text_ui(
        &self,
        ui: &mut egui::Ui,
        right: f32,
        track: &TrackEntry,
        size: f32,
        theme: &crate::theme::Theme,
    ) -> egui::Response {
        let spans = word_spans(track, &self.extra.my_call);
        let (r, _, cut) = crate::textpanel::tail_cell(ui, right, &spans, size, theme);
        if cut {
            r.on_hover_text(track.text.as_str())
        } else {
            r
        }
    }

    /// The callsign that Ctrl+Shift+C copies in the band mode: the newest one in the text of the signal listened to ([`heard_row`]), else of the one picked; with
    /// neither, of the signal that sent last. Never the operator's own.
    pub(crate) fn band_newest_call(&self) -> Option<String> {
        let ui = &self.band_ui;
        let row = heard_row(&ui.tracks, ui.listening, ui.selected).or(ui.selected);
        let chosen = ui.tracks.iter().find(|t| Some(t.id) == row);
        let mut from: Vec<&TrackEntry> = match (chosen, ui.listening) {
            (Some(t), _) => vec![t],
            // a silent place is listened to: the callsign of another station is not what the operator hears
            (None, Some(_)) => Vec::new(),
            (None, None) => ui.tracks.iter().collect(),
        };
        from.sort_by(|a, b| b.t_text.total_cmp(&a.t_text));
        let own = self.extra.my_call.trim();
        from.iter().find_map(|t| newest_call_of(t, own))
    }
}

/// The newest callsign in the text of a signal, not the operator's `own`. The number after a report (`5NN 9A5N`, `5NN NR 9A5N BK 9A5N`) is none, as in the
/// list of callsigns (`cw_lang::calltracker`, T67.46d), unless the same word was read as a callsign before it.
pub(crate) fn newest_call_of(track: &TrackEntry, own: &str) -> Option<String> {
    let mut newest = None;
    let hidden = plain_cuts(track, own);
    let mut known: Vec<&str> = Vec::new();
    // the number of the report before, empty until it comes
    let mut report: Option<String> = None;
    let marked = word_spans(track, own).into_iter();
    let calls: Vec<String> = marked
        .filter(|s| s.kind == WordKind::Call)
        .filter_map(|s| s.call)
        .collect();
    for word in track.text.split_whitespace() {
        if is_report(word) {
            report = Some(String::new());
            continue;
        }
        if report.is_some() && matches!(word, "NR" | "BK") {
            continue;
        }
        let follows = |was: &String| was.is_empty() || was == word;
        if report.as_ref().is_some_and(follows)
            && is_exchange_number(word)
            && !known.contains(&word)
        {
            report = Some(word.to_string());
            continue;
        }
        report = None;
        // (`word` is a piece of the text, so this is its place)
        let at = word.as_ptr() as usize - track.text.as_ptr() as usize;
        if hidden.iter().any(|c| c.contains(&at)) {
            continue;
        }
        if calls.iter().any(|c| c == word) && !word.eq_ignore_ascii_case(own.trim()) {
            known.push(word);
            newest = Some(word.to_string());
        }
    }
    newest
}

/// The text of a row as spans, before the words that were not heard whole are made plain.
fn row_spans(track: &TrackEntry, own: &str) -> Vec<Span> {
    let chars: Vec<DChar> = track
        .text
        .chars()
        .map(|c| DChar::plain(c.to_string(), 1.0))
        .collect();
    let cut = chars.len() >= crate::band::KEEP_TEXT;
    let policy = crate::textpanel::Policy::default();
    crate::textpanel::table_spans(&chars, &[], &policy, own, cut, track.word_open)
}

/// The words of [`TrackEntry::cut`] that stay plain: all of them, but a word that lacks only its end (the border of a decoder, a pulled cable) and
/// that stands earlier in the row whole, with the colour of a callsign (T44.45).
fn plain_cuts(track: &TrackEntry, own: &str) -> Vec<std::ops::Range<usize>> {
    // nearly every row has no cut word, and this is asked twice a frame for each row that is seen
    if track.cut.is_empty() {
        return Vec::new();
    }
    let overlaps = |list: &[std::ops::Range<usize>], from: usize, to: usize| {
        list.iter().any(|c| c.start < to && from < c.end)
    };
    let mut plain = track.cut.clone();
    let spans = row_spans(track, own);
    let mut at = 0;
    let whole: Vec<(usize, &str)> = spans
        .iter()
        .filter_map(|s| {
            let from = at;
            at += s.text.len();
            (s.kind == WordKind::Call && !overlaps(&track.cut, from, at))
                .then_some((from, s.text.trim()))
        })
        .collect();
    plain.retain(|r| {
        let word = track.text.get(r.clone()).map(str::trim);
        let heard_whole = word.is_some_and(|w| {
            whole
                .iter()
                .any(|(from, before)| *from < r.start && *before == w)
        });
        overlaps(&track.no_start, r.start, r.end) || !heard_whole
    });
    plain
}

/// The text of a signal with its callsigns marked ([`crate::textpanel::table_spans`]). The first word is plain when the beginning of the text was
/// dropped: it may be the rest of a word. So is a word whose beginning or end the program could not hear ([`TrackEntry::cut`], T67.69), also when it
/// looks like the operator's `own`, but see [`plain_cuts`].
fn word_spans(track: &TrackEntry, own: &str) -> Vec<Span> {
    let plain = plain_cuts(track, own);
    let mut spans = row_spans(track, own);
    let mut at = 0;
    for s in &mut spans {
        let (from, to) = (at, at + s.text.len());
        at = to;
        if plain.iter().any(|c| c.start < to && from < c.end) && s.kind == WordKind::Call {
            s.kind = WordKind::Plain;
            s.call = None;
            s.alarm = None;
        }
    }
    spans
}

/// The words of a row that have the look of a callsign, each with its place in the text.
#[cfg(test)]
pub(crate) fn called_words(track: &TrackEntry) -> Vec<(usize, String)> {
    let mut at = 0;
    let mut out = Vec::new();
    for s in word_spans(track, "") {
        if s.kind == WordKind::Call {
            out.push((at, s.text.clone()));
        }
        at += s.text.len();
    }
    out
}

/// The word for the state of a track.
pub fn state_text(s: TrackState) -> &'static str {
    match s {
        TrackState::Decoding => txt().band_state_decoding,
        TrackState::Ended => txt().band_state_ended,
        // a row that lost its decoder and a row that never had one are the same thing to the one who looks
        TrackState::Skipped | TrackState::Shed => txt().band_state_skipped,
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

/// The texts that `add` draws in a window `width` points wide.
#[cfg(test)]
pub(crate) fn texts_of(width: f32, add: impl FnMut(&mut egui::Ui)) -> Vec<String> {
    let shapes = text_shapes_of(width, add);
    shapes.iter().map(|t| t.galley.text().into()).collect()
}

/// [`texts_of`] with the place and the look of each text.
#[cfg(test)]
pub(crate) fn text_shapes_of(
    width: f32,
    mut add: impl FnMut(&mut egui::Ui),
) -> Vec<egui::epaint::TextShape> {
    let ctx = egui::Context::default();
    crate::glyphs::install(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0));
    let input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    // (a table takes the widths of its columns from the frame before)
    ctx.run_ui(input.clone(), &mut add).textures_delta.clear();
    let mut out = ctx.run_ui(input, add);
    out.textures_delta.clear();
    let text = |s: &egui::epaint::ClippedShape| match &s.shape {
        egui::Shape::Text(t) => Some(t.clone()),
        _ => None,
    };
    out.shapes.iter().filter_map(text).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::strings::{with_lang, Lang};

    /// What a strip draws in a window `width` points wide: its texts, its upright lines (x and y) and the right end of everything.
    fn drawn(
        width: f32,
        mut add: impl FnMut(&mut egui::Ui),
    ) -> (Vec<(String, egui::Rect)>, Vec<egui::Pos2>, f32) {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 400.0),
            )),
            ..Default::default()
        };
        let mut right = 0.0f32;
        let mut out = ctx.run_ui(input, |ui| {
            let r = ui.scope(|ui| add(ui)).response.rect;
            right = r.right();
        });
        out.textures_delta.clear();
        let (mut texts, mut lines) = (Vec::new(), Vec::new());
        for s in &out.shapes {
            match &s.shape {
                egui::Shape::Text(t) => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    assert!(
                        s.clip_rect.right() >= r.right() - 0.5,
                        "{width}: cut: {}",
                        t.galley.text()
                    );
                    texts.push((t.galley.text().to_string(), r));
                }
                egui::Shape::LineSegment { points, .. } if points[0].x == points[1].x => {
                    lines.push(points[0].lerp(points[1], 0.5));
                }
                _ => {}
            }
        }
        (texts, lines, right)
    }

    /// T44.36: the strip says that the computer cannot keep up only when there are fewer decoders than asked for and a row has none, keeps
    /// it for ten seconds after that was last so, puts it in place of the hint while nothing is listened to and beside what is listened to
    /// otherwise, and says nothing after Stop.
    #[test]
    fn the_strip_says_when_the_computer_is_too_slow() {
        let mut app = band_app("slow");
        app.start_band_with(false);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let strip = |app: &mut CwApp| texts_of(1600.0, |ui| app.band_strip(ui));
        let slow = fill(txt().band_slow, &["128"]);
        let says = |texts: &[String]| texts.contains(&slow);
        let hint = |texts: &[String]| texts.iter().any(|t| t == txt().band_click_tip);
        let row = |id: u32, state: TrackState| {
            let mut t = signal(id, 5_000.0, "", 0.0);
            t.state = state;
            t
        };
        // fewer decoders than asked for, but every row has one
        app.band_ui.tracks = vec![row(1, TrackState::Decoding)];
        (app.band_ui.max_tracks, app.band_ui.budget) = (384, 128);
        app.band_ui.look_slow(100.0);
        assert!(!says(&strip(&mut app)) && hint(&strip(&mut app)));
        // a row without one, but all the decoders asked for
        app.band_ui.tracks.push(row(2, TrackState::Skipped));
        app.band_ui.max_tracks = 128;
        app.band_ui.look_slow(101.0);
        assert!(!says(&strip(&mut app)));
        for state in [TrackState::Skipped, TrackState::Shed] {
            app.band_ui.slow = SlowNote::default();
            app.band_ui.tracks = vec![row(2, state)];
            app.band_ui.max_tracks = 384;
            app.band_ui.look_slow(102.0);
            let texts = strip(&mut app);
            assert!(says(&texts) && !hint(&texts), "{state:?}: {texts:?}");
        }
        // it stays ten seconds, also when the number is back, and with the number it was said for
        (app.band_ui.budget, app.band_ui.tracks) = (384, Vec::new());
        app.band_ui.look_slow(111.9);
        assert!(says(&strip(&mut app)));
        app.band_ui.look_slow(112.0);
        let texts = strip(&mut app);
        assert!(!says(&texts) && hint(&texts), "{texts:?}");
        // listened to: beside it
        app.band_ui.tracks = vec![row(2, TrackState::Skipped)];
        app.band_ui.budget = 128;
        app.band_ui.look_slow(120.0);
        app.band_ui.listening = Some(5_000.0);
        let texts = strip(&mut app);
        let stop = texts.iter().any(|t| t == txt().band_listen_stop);
        assert!(says(&texts) && stop && !hint(&texts), "{texts:?}");
        app.stop_band();
        assert!(!says(&strip(&mut app)));
    }

    /// T44.36: a row that lost its decoder says the same as one that never had it.
    #[test]
    fn a_replaced_row_says_that_there_is_no_free_decoder() {
        for lang in Lang::ALL {
            with_lang(lang, || {
                let none = txt().band_state_skipped;
                assert_eq!(state_text(TrackState::Skipped), none, "{lang:?}");
                assert_eq!(state_text(TrackState::Shed), none, "{lang:?}");
            });
        }
    }

    /// T44.45 h: the strip says how long the sound was lost, not how many frames, and with many holes that callsigns are missing; nothing that stood
    /// there moves when that comes.
    #[test]
    fn the_strip_says_lost_sound_in_seconds_and_moves_nothing() {
        let mut app = band_app("lost");
        app.start_band_with(false);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let strip = |app: &mut CwApp, width: f32| drawn(width, |ui| app.band_strip(ui)).0;
        let found = |texts: &[(String, egui::Rect)], what: &str| {
            texts.iter().find(|(t, _)| t == what).map(|(_, r)| *r)
        };
        app.band_ui.rate = 96_000;
        for width in [360.0, 1024.0, 1600.0] {
            (app.band_ui.lost, app.band_ui.lossy) = (0, false);
            let before = strip(&mut app, width);
            (app.band_ui.lost, app.band_ui.lossy) = (501_120, true);
            let after = strip(&mut app, width);
            let comma = crate::strings::lang().decimal_comma();
            let lost = crate::lost::lost_text(501_120, 96_000, comma);
            assert!(found(&before, &lost).is_none());
            assert!(found(&after, &lost).is_some(), "{width}: {after:?}");
            let lossy = found(&after, txt().sdr_lossy).expect("the sentence");
            assert!(lossy.right() <= width + 0.5, "{width}: {lossy:?}");
            for (text, rect) in &before {
                // the status of the receiver and what was found change by themselves
                if let Some(now) = found(&after, text) {
                    assert_eq!(now.min, rect.min, "{width}: {text}");
                }
            }
        }
        app.stop_band();
    }

    /// T67.33b: in the strip of the band and in the one of the receiver no line is left at the end of a row, and nothing, the volume
    /// included, goes over the right edge, whatever the width of the window.
    #[test]
    fn the_strips_wrap_without_a_line_at_the_end_of_a_row_or_a_part_over_the_edge() {
        let mut app = band_app("wrap");
        app.start_band_with(false);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let check =
            |width: f32,
             (texts, lines, right): (Vec<(String, egui::Rect)>, Vec<egui::Pos2>, f32)| {
                assert!(right <= width + 0.5, "{width}: {right}");
                for l in lines {
                    let after = |(_, r): &(String, egui::Rect)| {
                        r.left() > l.x && r.top() < l.y && r.bottom() > l.y
                    };
                    assert!(
                        texts.iter().any(after),
                        "{width}: a line at {l:?} ends its row"
                    );
                }
            };
        for width in (600..1700).step_by(20) {
            let width = width as f32;
            check(width, drawn(width, |ui| app.band_strip(ui)));
            // and with the line of a computer that cannot keep up (T44.36)
            (app.band_ui.max_tracks, app.band_ui.budget) = (384, 128);
            check(width, drawn(width, |ui| app.band_strip(ui)));
            (app.band_ui.max_tracks, app.band_ui.budget) = (0, 0);
        }
        app.stop();
        app.extra.sdr.mode = Default::default();
        app.start_sdr();
        app.wait_for_start();
        assert!(app.sdr.is_some(), "{:?}", app.ui_error);
        for width in (600..1700).step_by(20) {
            let width = width as f32;
            check(width, drawn(width, |ui| app.sdr_strip(ui)));
        }
        app.stop();
    }

    /// T67.33b: what does not fit in one row of the status bar goes on in the next one, whole; the time stays in the first row.
    #[test]
    fn the_status_bar_goes_on_in_a_second_row_instead_of_losing_its_end() {
        let mut app = band_app("two-rows");
        app.extra.rtty_enabled = true;
        app.extra.spots_enabled = true;
        app.extra.my_call = "SP0XXX".into();
        let wide = drawn(2400.0, |ui| {
            app.status_bar(ui);
        });
        for width in [600.0, 768.0, 1000.0] {
            // (that no text is cut is checked in `drawn`)
            let narrow = drawn(width, |ui| {
                app.status_bar(ui);
            });
            assert_eq!(narrow.0.len(), wide.0.len(), "{width}");
            let time = app.time_status_text();
            let top = narrow
                .0
                .iter()
                .map(|(_, r)| r.top())
                .fold(f32::MAX, f32::min);
            let r = narrow.0.iter().find(|(t, _)| *t == time).unwrap().1;
            assert!(r.top() < top + 6.0, "{width}: {r:?} {top}");
        }
        assert!(app.time_status_text().len() > 3);
    }

    fn row(center: Option<f64>, n: usize, hot: usize) -> WaterRow {
        let mut db = vec![-90.0f32; n];
        db[hot] = -30.0;
        WaterRow {
            t_s: 0.0,
            center_hz: center,
            db,
            bins: None,
        }
    }

    fn band_app(dir: &str) -> CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-band-{}-{dir}", std::process::id()));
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
        app.wait_for_start();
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
        app.wait_for_start();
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
        let (id, bb) = (app.band_ui.tracks[0].id, app.band_ui.tracks[0].bb_hz);
        // the window asked for the bins of the rows; a zoomed view goes to what the thread listens to
        assert_eq!(app.band_ui.picture.fine.bins(), 16_384);
        let away = app.band_ui.limits().around(-bb.signum() * 20_000.0, 2000.0);
        app.band_ui.show(away);
        app.band.as_ref().unwrap().listen_track(id);
        let t1 = std::time::Instant::now();
        while app.band_ui.listening.is_none() && t1.elapsed() < std::time::Duration::from_secs(10) {
            frame(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(app.band_ui.listening.is_some());
        let seen = app.band_ui.seen();
        assert!((seen.lo..=seen.hi).contains(&bb), "{seen:?} {bb}");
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
        app.wait_for_start();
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

    /// T67.33b: a click in the picture beside a station that is silent listens at the frequency of the pixel; when the station sends again, on
    /// its own frequency, the small window shows it and not the station that sent the newest character. The nearest one that is heard counts.
    #[test]
    fn the_bar_shows_the_station_heard_beside_the_place_of_the_click() {
        let track = |id: u32, bb_hz: f64, t_text: f64| TrackEntry {
            id,
            bb_hz,
            rf_hz: None,
            snr_db: 20.0,
            t_first: 0.0,
            state: TrackState::Decoding,
            text: "CQ".into(),
            t_text,
            word_open: true,
            cut: Vec::new(),
            no_start: Vec::new(),
        };
        let tracks = [
            track(1, 5_000.0, 10.0),
            track(2, 5_170.0, 11.0),
            track(3, 9_000.0, 99.0),
        ];
        let shown = |at: f64| bar_track(&tracks, Some(at), None, None).map(|t| t.id);
        assert_eq!(shown(5_000.0), Some(1));
        assert_eq!(shown(4_955.0), Some(1));
        assert_eq!(shown(5_060.0), Some(1));
        assert_eq!(shown(5_120.0), Some(2));
        // outside the filter nothing of it is heard
        assert_eq!(shown(5_400.0), Some(3));
        assert_eq!(bar_track(&tracks, None, None, None).map(|t| t.id), Some(3));
    }

    /// T70.6: the frequency of a station that is listened to follows the station, its row keeps the mark; a neighbour never gets it as well.
    #[test]
    fn the_row_of_the_station_that_is_heard_keeps_its_mark_when_the_station_moves() {
        let mut app = band_app("mark");
        app.band_ui.tracks = vec![
            signal(1, 5_000.0, "CQ DE DL1ABC K ", 1.0),
            signal(2, 5_150.0, "CQ DE G4ABC K ", 1.0),
        ];
        app.band_ui.center_hz = 7_000_000.0;
        app.band_ui.listening = Some(5_000.0);
        let marked = |app: &mut CwApp| -> Vec<String> {
            let shapes = text_shapes_of(1000.0, |ui| app.band_table_ui(ui));
            let texts = shapes.iter().map(|s| s.galley.text().to_string());
            texts.filter(|t| t.starts_with('♪')).collect()
        };
        assert_eq!(marked(&mut app).len(), 1);
        app.band_ui.tracks[0].bb_hz = 5_034.0;
        let now = marked(&mut app);
        assert_eq!(now.len(), 1, "{now:?}");
        assert!(now[0].contains("7005") && now[0].contains("03"), "{now:?}");
        // out of the filter nothing of it is heard, and with nothing listened to there is no mark
        app.band_ui.tracks.truncate(1);
        app.band_ui.tracks[0].bb_hz = 5_400.0;
        assert_eq!(heard_row(&app.band_ui.tracks, Some(5_000.0), None), None);
        assert_eq!(heard_row(&app.band_ui.tracks, None, None), None);
        app.stop();
    }

    /// T44.45 no. 8: the listened station drifts away. After 2 s the strip says where it is and offers "Follow", which the keyboard reaches and which
    /// does what a click on its row does; nothing to the left of it moves. No note when another row took the mark, when the row ends, when the station
    /// is back, or after another place is listened to.
    #[test]
    fn a_listened_station_that_drifts_away_is_named_with_a_button_that_follows_it() {
        let mut app = band_app("drift");
        app.band_ui.center_hz = 7_000_000.0;
        app.band_ui.tracks = vec![signal(1, 25_228.0, "CQ DE DL1ABC K ", 1.0)];
        app.band_ui.listening = Some(25_228.0);
        app.band_ui.selected = Some(1);
        let at = |app: &mut CwApp, bb: f64, time_s: f64| {
            app.band_ui.tracks[0].bb_hz = bb;
            app.band_ui.time_s = time_s;
            app.band_ui.watch_station();
        };
        let strip = |app: &mut CwApp| drawn(1600.0, |ui| app.band_strip(ui)).0;
        let note = |texts: &[(String, egui::Rect)]| {
            let head = txt().band_moved.split("{}").next().unwrap().to_string();
            texts.iter().find(|(t, _)| t.starts_with(&head)).cloned()
        };
        at(&mut app, 25_228.0, 10.0);
        let before = strip(&mut app);
        assert!(note(&before).is_none());
        at(&mut app, 25_528.0, 11.0);
        at(&mut app, 25_528.0, 12.9);
        assert!(note(&strip(&mut app)).is_none(), "not yet 2 s");
        at(&mut app, 25_528.0, 13.0);
        let after = strip(&mut app);
        let (text, rect) = note(&after).expect("the note");
        let comma = crate::strings::lang().decimal_comma();
        assert!(text.contains(&sdr::dial_text(7_025_528.0, comma)), "{text}");
        let stop = |texts: &[(String, egui::Rect)]| {
            let found = texts.iter().find(|(t, _)| t == txt().band_listen_stop);
            found.expect("the button").1
        };
        assert_eq!(stop(&after), stop(&before));
        assert!(rect.min.x > stop(&after).max.x || rect.min.y > stop(&after).max.y);
        // back within reach: gone at once; away again: only after 2 s, so it does not flicker
        at(&mut app, 25_300.0, 14.0);
        assert!(note(&strip(&mut app)).is_none());
        at(&mut app, 25_528.0, 14.1);
        assert!(note(&strip(&mut app)).is_none());
        at(&mut app, 25_528.0, 16.1);
        assert!(note(&strip(&mut app)).is_some());
        // another row takes the mark
        app.band_ui
            .tracks
            .push(signal(2, 25_230.0, "CQ DE G4ABC K ", 16.0));
        at(&mut app, 25_528.0, 20.0);
        assert!(note(&strip(&mut app)).is_none());
        app.band_ui.tracks.truncate(1);
        // the row ends
        at(&mut app, 25_228.0, 30.0);
        at(&mut app, 25_528.0, 31.0);
        at(&mut app, 25_528.0, 34.0);
        assert!(note(&strip(&mut app)).is_some());
        app.band_ui.tracks[0].state = TrackState::Ended;
        at(&mut app, 25_528.0, 34.5);
        assert!(note(&strip(&mut app)).is_none());
        // listening elsewhere
        app.band_ui.tracks[0].state = TrackState::Decoding;
        at(&mut app, 25_228.0, 40.0);
        at(&mut app, 25_528.0, 41.0);
        at(&mut app, 25_528.0, 44.0);
        app.band_ui.listening = Some(-3_000.0);
        at(&mut app, 25_528.0, 45.0);
        assert!(note(&strip(&mut app)).is_none());
        // the keyboard: "Follow" takes the focus and Enter does what a click on the row does
        app.band_ui.listening = Some(25_228.0);
        at(&mut app, 25_228.0, 50.0);
        at(&mut app, 25_528.0, 51.0);
        at(&mut app, 25_528.0, 54.0);
        app.band_ui.selected = None;
        let ctx = egui::Context::default();
        let frame = |app: &mut CwApp, keys: &[egui::Key]| {
            let events = keys.iter().map(|k| egui::Event::Key {
                key: *k,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 200.0),
                )),
                events: events.collect(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.band_strip(ui));
            out.textures_delta.clear();
        };
        frame(&mut app, &[]);
        let button = app.band_ui.follow_id.expect("drawn");
        let mut reached = false;
        for _ in 0..60 {
            frame(&mut app, &[egui::Key::Tab]);
            frame(&mut app, &[]);
            if ctx.memory(|m| m.focused()) == Some(button) {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab reaches the button");
        frame(&mut app, &[egui::Key::Enter]);
        assert_eq!(app.band_ui.selected, Some(1));
    }

    /// T44.45 no. 13: where the receiver was away the picture has a line of 2 points in the dim colour, which goes on with the rows, in the whole band
    /// and in a zoomed view; the caption stands where the picture is 600 points wide.
    #[test]
    fn the_picture_has_a_line_where_the_receiver_was_away() {
        let mut app = band_app("away");
        let push = |app: &mut CwApp| {
            let r = row(Some(7_000_000.0), 512, 100);
            app.band_ui.picture.push(r, (-48_000.0, 187.5));
        };
        (0..30).for_each(|_| push(&mut app));
        app.band_ui.picture.mark_away(12.4);
        (0..60).for_each(|_| push(&mut app));
        let ctx = egui::Context::default();
        // the lines (their heights) and the texts
        let drawn = |app: &mut CwApp, width: f32| -> (Vec<f32>, Vec<String>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 400.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.band_picture_ui(ui));
            out.textures_delta.clear();
            let dim = app.theme.text_dim;
            let (mut lines, mut texts) = (Vec::new(), Vec::new());
            for s in &out.shapes {
                match &s.shape {
                    egui::Shape::LineSegment { points, stroke }
                        if stroke.width == 2.0 && stroke.color == dim =>
                    {
                        assert_eq!(points[0].y, points[1].y);
                        lines.push(points[0].y);
                    }
                    egui::Shape::Text(t) => texts.push(t.galley.text().to_string()),
                    _ => {}
                }
            }
            (lines, texts)
        };
        let caption = fill(txt().band_away, &["12"]);
        let (lines, texts) = drawn(&mut app, 1000.0);
        assert_eq!(lines.len(), 1);
        assert!(texts.contains(&caption), "{texts:?}");
        // it goes on with the picture, and stays in a zoomed view
        (0..60).for_each(|_| push(&mut app));
        let (later, _) = drawn(&mut app, 1000.0);
        assert!(later[0] > lines[0], "{later:?} {lines:?}");
        let near = app.band_ui.limits().around(0.0, 4_000.0);
        app.band_ui.show(near);
        assert_eq!(drawn(&mut app, 1000.0).0, later);
        // a narrow picture has the line without the words
        let (narrow, texts) = drawn(&mut app, 500.0);
        assert_eq!(narrow.len(), 1);
        assert!(!texts.contains(&caption), "{texts:?}");
        // it goes with its rows
        (0..KEEP_ROWS).for_each(|_| push(&mut app));
        assert!(drawn(&mut app, 1000.0).0.is_empty());
        assert_eq!(app.band_ui.picture.aways().count(), 0);
    }

    /// The receiver of a running band is pulled out and comes back after more than a second: the thread and the window make the line of it.
    #[test]
    fn a_receiver_that_was_away_leaves_its_mark_in_the_picture() {
        let mut app = band_app("unplugged");
        let mut opened = 0;
        let factory: cw_sdr::DeviceFactory = Box::new(move || {
            opened += 1;
            let scene = cw_sdr::SimScene {
                seed: 1,
                noise: 0.001,
                tones: vec![cw_sdr::SimTone {
                    rf_hz: 7_052_000.0,
                    amp: 0.1,
                    on_frames: 9_600,
                    off_frames: 9_600,
                    runs: Vec::new(),
                }],
                rates: vec![96_000],
            };
            let faults = cw_sdr::SimFaults {
                disconnect_at: (opened == 1).then_some(96_000 * 2),
                ..Default::default()
            };
            Ok(Box::new(
                cw_sdr::SimDevice::new(scene, faults).realtime(true),
            ))
        });
        let settings = cw_sdr::Settings {
            center_hz: 7_048_000.0,
            sample_rate: 96_000,
            gain_db: None,
            agc: false,
            antenna: None,
        };
        let cfg = cw_sdr::ReceiverConfig {
            reconnect_min: std::time::Duration::from_millis(1500),
            reconnect_max: std::time::Duration::from_millis(1500),
            ..Default::default()
        };
        let rx = cw_sdr::Receiver::spawn(factory, settings, cfg).unwrap();
        let nothing = LoadedContext {
            of: None,
            context: None,
        };
        app.start_band_opened(rx, "sim".into(), None, nothing);
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let ctx = egui::Context::default();
        let t0 = std::time::Instant::now();
        while app.band_ui.picture.aways().count() == 0
            && t0.elapsed() < std::time::Duration::from_secs(30)
        {
            app.drain_while_hidden(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let aways: Vec<(usize, f64)> = app.band_ui.picture.aways().collect();
        assert_eq!(aways.len(), 1);
        assert!((1.0..10.0).contains(&aways[0].1), "{aways:?}");
        app.stop();
    }

    fn ended(id: u32, bb_hz: f64, text: &str, t_text: f64) -> TrackEntry {
        TrackEntry {
            state: TrackState::Ended,
            ..signal(id, bb_hz, text, t_text)
        }
    }

    /// The rows that the four places take: the ♪ mark, the selection, Ctrl+Shift+C (its callsign) and the small window.
    fn four(
        app: &mut CwApp,
        tracks: Vec<TrackEntry>,
        listening: Option<f64>,
        picked: Option<u32>,
    ) -> (Option<u32>, Option<u32>, Option<String>, Option<u32>) {
        app.band_ui.tracks = tracks;
        (app.band_ui.listening, app.band_ui.selected) = (listening, picked);
        app.band_ui.shown = None;
        let row = heard_row(&app.band_ui.tracks, listening, picked);
        // the table draws the mark at this row and at no other
        let shapes = text_shapes_of(1000.0, |ui| app.band_table_ui(ui));
        let marks = shapes.iter().filter(|s| s.galley.text().starts_with('♪'));
        assert_eq!(marks.count(), usize::from(row.is_some()));
        let look = shown_pick(&app.band_ui.tracks, listening, picked);
        let call = app.band_newest_call();
        app.band_bar_text();
        (row, look, call, app.band_ui.shown)
    }

    /// The UX review of T70.6: one row is heard, and the ♪ mark, the selection, the shortcut and the small window agree on it.
    #[test]
    fn the_mark_the_selection_the_shortcut_and_the_small_window_take_the_same_row() {
        let mut app = band_app("heard");
        let (a, b, far) = ("CQ DE DL1ABC K ", "CQ DE G4ABC K ", "CQ DE EA3XYZ K ");
        let call = |c: &str| Some(c.to_string());
        let other = || signal(9, 9_000.0, far, 99.0);
        let at = Some(5_000.0);
        // the station was silent and comes back on a new row, 12 Hz higher or on the same frequency
        for hz in [5_012.0, 5_000.0] {
            let rows = vec![ended(1, 5_000.0, a, 1.0), signal(3, hz, a, 30.0), other()];
            let want = (Some(3), Some(3), call("DL1ABC"), Some(3));
            assert_eq!(four(&mut app, rows, at, Some(1)), want, "{hz}");
        }
        // the clicked station passes a neighbour that stands 90 Hz higher: it stays the one, also when the neighbour is nearer to the click
        for hz in [5_000.0, 5_080.0, 5_100.0, 5_195.0] {
            let rows = vec![signal(1, hz, a, 1.0), signal(2, 5_090.0, b, 2.0), other()];
            let want = (Some(1), Some(1), call("DL1ABC"), Some(1));
            assert_eq!(four(&mut app, rows, at, Some(1)), want, "{hz}");
        }
        // its row ends: all four go to the neighbour that is heard
        let rows = vec![
            ended(1, 5_060.0, a, 1.0),
            signal(2, 5_090.0, b, 2.0),
            other(),
        ];
        let want = (Some(2), Some(2), call("G4ABC"), Some(2));
        assert_eq!(four(&mut app, rows, at, Some(1)), want);
        // a clicked row without a decoder is listened to by ear, or its station is waited for: the neighbour does not take its place
        for state in [TrackState::Skipped, TrackState::Shed] {
            let mut clicked = signal(1, 5_000.0, "", 0.0);
            clicked.state = state;
            let rows = vec![clicked, signal(2, 5_090.0, b, 2.0), other()];
            let want = (Some(1), Some(1), None, Some(9));
            assert_eq!(four(&mut app, rows, at, Some(1)), want, "{state:?}");
        }
        let rows = vec![
            ended(1, 5_000.0, a, 1.0),
            signal(2, 5_090.0, b, 2.0),
            other(),
        ];
        let want = (Some(1), Some(1), call("DL1ABC"), Some(9));
        assert_eq!(four(&mut app, rows, at, Some(1)), want);
        // nothing is decoded there: one of the two rows that ended, the clicked one or else that with the newest text; the small window goes on
        let rows = || {
            vec![
                ended(1, 5_000.0, a, 1.0),
                ended(2, 5_000.4, b, 2.0),
                other(),
            ]
        };
        let want = (Some(1), Some(1), call("DL1ABC"), Some(9));
        assert_eq!(four(&mut app, rows(), at, Some(1)), want);
        let want = (Some(2), Some(2), call("G4ABC"), Some(9));
        assert_eq!(four(&mut app, rows(), at, Some(7)), want);
        // nothing is heard: the selection stays at the clicked row
        let rows = vec![ended(1, 5_060.0, a, 1.0), other()];
        let want = (None, Some(1), call("DL1ABC"), Some(9));
        assert_eq!(four(&mut app, rows, at, Some(1)), want);
        // an empty place: no selection, and no callsign of another station; a station that comes up there is heard and has the mark
        let want = (None, None, None, Some(9));
        assert_eq!(four(&mut app, vec![other()], at, None), want);
        let rows = vec![signal(4, 5_050.0, b, 3.0), other()];
        let want = (Some(4), None, call("G4ABC"), Some(4));
        assert_eq!(four(&mut app, rows, at, None), want);
        app.stop();
    }

    fn signal(id: u32, bb_hz: f64, text: &str, t_text: f64) -> TrackEntry {
        TrackEntry {
            id,
            bb_hz,
            rf_hz: None,
            snr_db: 20.0,
            t_first: 0.0,
            state: TrackState::Decoding,
            text: text.into(),
            t_text,
            word_open: !text.ends_with(' '),
            cut: Vec::new(),
            no_start: Vec::new(),
        }
    }

    /// B4 of the second UX review: a callsign has its look in the table when its word is over, and the rest of a dropped word never has.
    #[test]
    fn the_callsigns_of_the_table_stand_out_when_their_word_is_over() {
        let calls = |t: &TrackEntry| -> Vec<String> {
            let spans = word_spans(t, "SP9XYZ");
            let all: String = spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(all, t.text, "the text is the same");
            let call = |s: Span| (s.kind == WordKind::Call).then_some(s.text);
            spans.into_iter().filter_map(call).collect()
        };
        let mut t = signal(1, 0.0, "CQ DE  SP9ABC SP9AB", 1.0);
        assert_eq!(calls(&t), ["SP9ABC"]);
        // a silence ends the word as a space does
        t.word_open = false;
        assert_eq!(calls(&t), ["SP9ABC", "SP9AB"]);
        // the own callsign has its own look, another one has not
        let own = signal(1, 0.0, "SP9XYZ DE G4ABC K ", 1.0);
        let marked: Vec<String> = word_spans(&own, " sp9xyz")
            .into_iter()
            .filter_map(|s| s.alarm.map(|_| s.text))
            .collect();
        assert_eq!(marked, ["SP9XYZ"]);
        t.text = format!("P9ABC {}", "CQ ".repeat(78));
        assert_eq!(t.text.len(), crate::band::KEEP_TEXT);
        assert!(calls(&t).is_empty());
    }

    /// T67.69c: a word without its beginning is plain, also as the operator's own, and is not copied; the same word sent whole is a callsign.
    #[test]
    fn a_word_without_its_beginning_is_no_callsign_in_the_table() {
        let text = "K1ABC TEST 9A5N DE DL1ABC K1ABC ";
        let mut t = signal(1, 0.0, text, 1.0);
        assert_eq!(called_words(&t).len(), 4);
        t.cut = vec![0..5, 11..15];
        assert_eq!(
            called_words(&t),
            [(19, "DL1ABC".to_string()), (26, "K1ABC".to_string())]
        );
        let all: String = word_spans(&t, "K1ABC")
            .iter()
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(all, text, "the text is the same");
        let own: Vec<bool> = word_spans(&t, "K1ABC")
            .iter()
            .filter(|s| s.text == "K1ABC")
            .map(|s| s.alarm.is_some())
            .collect();
        assert_eq!(own, [false, true]);
        assert_eq!(newest_call_of(&t, "").as_deref(), Some("K1ABC"));
        assert_eq!(newest_call_of(&t, "K1ABC").as_deref(), Some("DL1ABC"));
        // only the cut word looks like a callsign: nothing to copy
        let mut t = signal(1, 0.0, "1ABC TEST ", 1.0);
        assert_eq!(newest_call_of(&t, "").as_deref(), Some("1ABC"));
        t.cut.push(0..4);
        assert_eq!(newest_call_of(&t, ""), None);
    }

    /// B4: Ctrl+Shift+C takes the callsign of the signal that is heard or picked, else the newest one, never the own; without one it says so.
    #[test]
    fn the_shortcut_copies_the_callsign_of_the_signal_that_is_meant() {
        let mut app = band_app("copy");
        app.extra.my_call = "SP9XYZ".into();
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let ctx = egui::Context::default();
        app.band_ui.tracks.clear();
        app.copy_newest_call(&ctx);
        assert!(status_texts(&app).contains(&txt().copied_none.to_string()));
        app.band_ui.tracks = vec![
            signal(1, 5_000.0, "CQ DE DL1ABC DL1ABC K ", 10.0),
            signal(2, 9_000.0, "SP9XYZ DE G4ABC G4ABC SP9XYZ ", 20.0),
            signal(3, 12_000.0, "TEST ", 30.0),
        ];
        assert_eq!(app.band_newest_call().as_deref(), Some("G4ABC"));
        app.band_ui.selected = Some(1);
        assert_eq!(app.band_newest_call().as_deref(), Some("DL1ABC"));
        app.band_ui.listening = Some(9_010.0);
        assert_eq!(app.band_newest_call().as_deref(), Some("G4ABC"));
        app.band_ui.selected = None;
        app.band_ui.listening = Some(12_000.0);
        assert_eq!(app.band_newest_call(), None);
        app.band_ui.listening = None;
        app.copy_newest_call(&ctx);
        let said = fill(txt().copied_call, &["G4ABC"]);
        assert!(status_texts(&app).contains(&said));
        app.stop();
    }

    /// T67.46c with T67.46d: what the list of callsigns takes for the number of an exchange is not copied as a callsign from the table either.
    #[test]
    fn the_number_after_a_report_is_not_copied_as_a_callsign() {
        for (text, call) in [
            ("DL1ABC 5NN 9A5N ", Some("DL1ABC")),
            ("DL1ABC 5NN NR A6T3 BK A6T3 TU ", Some("DL1ABC")),
            ("DL1ABC 5NN 9A5N G4ABC ", Some("G4ABC")),
            ("5NN 9A5N ", None),
            // a callsign: read before the report, or not right after it
            ("CQ 9A5N 9A5N TEST DL1ABC 5NN 9A5N ", Some("9A5N")),
            ("DL1ABC 5NN TU 9A5N ", Some("9A5N")),
            ("DL1ABC 5NN K1T ", Some("K1T")),
        ] {
            let t = signal(1, 0.0, text, 1.0);
            assert_eq!(newest_call_of(&t, "SP9XYZ").as_deref(), call, "{text}");
        }
    }

    /// B5: a click anywhere in a row, on a text or beside it, picks the signal.
    #[test]
    fn a_click_anywhere_in_a_row_of_the_table_picks_its_signal() {
        let mut app = band_app("row");
        app.band_ui.tracks = vec![
            signal(1, 5_000.0, "CQ DE DL1ABC ", 1.0),
            signal(2, 9_000.0, "CQ DE G4ABC ", 2.0),
        ];
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let show = |app: &mut CwApp, events: Vec<egui::Event>| {
            let size = egui::vec2(900.0, 300.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.band_table_ui(ui));
            out.textures_delta.clear();
            let place = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains("G4ABC") => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            };
            out.shapes.iter().find_map(place)
        };
        show(&mut app, vec![]);
        let text = show(&mut app, vec![]).expect("the row is drawn");
        for x in [
            12.0,
            130.0,
            200.0,
            text.center().x,
            text.right() + 80.0,
            880.0,
        ] {
            app.band_ui.selected = Some(1);
            let pos = egui::pos2(x, text.center().y);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            show(&mut app, vec![egui::Event::PointerMoved(pos)]);
            show(&mut app, vec![button(true)]);
            show(&mut app, vec![button(false)]);
            assert_eq!(app.band_ui.selected, Some(2), "a click at {x}");
        }
    }

    #[test]
    fn a_scrolled_table_draws_and_selects_the_correct_track() {
        let mut app = band_app("row-scroll");
        app.band_ui.tracks = (0..512)
            .map(|id| signal(id, f64::from(id) * 100.0, &format!("SIGNAL {id:04}"), 1.0))
            .collect();
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let show = |app: &mut CwApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 300.0),
                )),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.band_table_ui(ui));
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|s| {
                    let egui::Shape::Text(t) = &s.shape else {
                        return None;
                    };
                    let id = t
                        .galley
                        .text()
                        .strip_prefix("SIGNAL ")?
                        .parse::<u32>()
                        .ok()?;
                    let pos = t.galley.rect.translate(t.pos.to_vec2()).center();
                    (id > 100 && (10.0..280.0).contains(&pos.y)).then_some((id, pos))
                })
                .collect::<Vec<_>>()
        };
        show(&mut app, vec![]);
        show(
            &mut app,
            vec![
                egui::Event::PointerMoved(egui::pos2(430.0, 140.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -6000.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let mut visible = Vec::new();
        for _ in 0..24 {
            visible = show(&mut app, vec![]);
        }
        let (id, pos) = visible.first().copied().expect("a deep row is visible");
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        show(&mut app, vec![egui::Event::PointerMoved(pos), button(true)]);
        show(&mut app, vec![button(false)]);
        assert_eq!(app.band_ui.selected, Some(id));
    }

    #[test]
    #[ignore = "CPU measurement of the band table"]
    fn measure_band_table_frames() {
        use std::time::Instant;

        let mut app = band_app("table-time");
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let repaint_table = |app: &mut CwApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 650.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.band_table_ui(ui));
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            out.textures_delta.clear();
        };
        for rows in [128, 512, 1024] {
            app.band_ui.tracks = (0..rows)
                .map(|id| signal(id, f64::from(id) * 100.0, "CQ TEST DL1ABC 5NN 14 ", 1.0))
                .collect();
            app.band_ui.selected = Some(rows / 2);
            for _ in 0..5 {
                repaint_table(&mut app);
            }
            let mut times = Vec::with_capacity(100);
            for _ in 0..100 {
                let start = Instant::now();
                repaint_table(&mut app);
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_unstable_by(f64::total_cmp);
            println!(
                "BAND_TABLE rows={rows} median_ms={:.3} p95_ms={:.3}",
                (times[49] + times[50]) / 2.0,
                times[94],
            );
        }
    }

    /// B3: in the night palette nothing of the picture of the band is blue.
    #[test]
    fn the_picture_of_the_band_is_amber_at_night() {
        let mut p = BandPicture::default();
        p.push(row(Some(7.0e6), 64, 30), (-48_000.0, 1500.0));
        let style = crate::waterfall_look::Style::of("classic", 0);
        let (w, h, rgba) = p.rgba(40.0, &style);
        let blue = |t: &crate::theme::Theme| {
            let image = crate::waterfall::color_image(w, h, &rgba, t.wf_amber);
            image.pixels.iter().any(|c| c.b() > c.r())
        };
        let night = crate::theme::Theme::resolve(crate::theme::ThemeChoice::Night, None);
        let dark = crate::theme::Theme::resolve(crate::theme::ThemeChoice::Dark, None);
        assert!(blue(&dark) && !blue(&night));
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

    fn bar_texts(app: &mut CwApp) -> Vec<String> {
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
            app.top_bar(ui);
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
                assert!(
                    !app.contest_label("one").contains("[CW]"),
                    "the configured Band receiver is CW"
                );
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
            app.wait_for_start();
            assert!(app.band.is_some(), "{:?}", app.ui_error);
            let ctx = egui::Context::default();
            let t0 = std::time::Instant::now();
            while (app.band_ui.time_s < 3.0 || app.band_ui.tracks.is_empty())
                && t0.elapsed() < std::time::Duration::from_secs(60)
            {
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
            // the last table is still that of the band, and one of the three modes can be chosen again (T67.50c)
            assert!(app.band_shown() && !app.mode_is_fixed());
            let texts = status_texts(&app);
            assert!(has(&texts, &mode(txt().sdr_mode_band)), "{texts:?}");
            // nothing of one signal in the status bar: the time and the model of the band, no AFC, no RTTY
            let time = crate::settings_ui::decimal_text(app.band_ui.time_s, 1);
            assert!(has(&texts, &fill(txt().time, &[&time])), "{texts:?}");
            assert!(texts.iter().any(|t| t.contains(&model)), "{texts:?}");
            assert!(!has(&texts, txt().afc_on) && !has(&texts, &app.rtty_status()));
            assert!(has(&bar_texts(&mut app), "Pasmo"), "the bar at the top too");
            app.clear_text();
            check_one_signal(&app);
            assert!(!has(&bar_texts(&mut app), "Pasmo"));
        }
    }

    #[test]
    fn an_rtty_band_uses_the_rtty_contest_and_needs_no_cw_model() {
        let mut app = band_app("rtty-mode");
        app.extra.sdr.band_rtty = true;
        app.model = None;
        app.cwd = app.cwd.join("no-cw-model");
        assert!(app.contest_uses_rtty());
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        assert!(app.contest_uses_rtty());
        assert!(!app.assisted_tag_shown());
        let status = status_texts(&app);
        assert!(
            status.iter().any(|label| label == txt().mode_rtty),
            "{status:?}"
        );
        assert!(
            !status.iter().any(|label| label.contains("cw-v1")),
            "{status:?}"
        );
        app.stop_band();
    }

    /// T67.50a, a4: after Stop the last table stays, marked as stopped; its callsigns can still be copied, nothing goes to the spots; a Clear, another
    /// source and a new Start take it away.
    #[test]
    fn the_last_table_stays_after_stop_until_a_clear_or_the_next_start() {
        let mut app = band_app("stopped");
        // 2026-12-28 21:14:30 UTC
        crate::app::TEST_NOW.with(|t| t.set(Some(1_798_492_470.0)));
        let said = fill(txt().band_stopped, &["21:14 UTC"]);
        let ctx = egui::Context::default();
        let table = || {
            vec![
                signal(1, 700.0, "CQ DE SP9ABC K ", 1.0),
                signal(2, 5_100.0, "CQ DE DL1AB", 3.0),
            ]
        };
        let texts = |app: &mut CwApp| -> String {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 760.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                app.drain_while_hidden(ui.ctx());
                app.main_layout(ui, app.effective_decoder());
            });
            out.textures_delta.clear();
            let text = |c: &egui::epaint::ClippedShape| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            };
            let all: Vec<String> = out.shapes.iter().filter_map(text).collect();
            all.join("\n")
        };
        // nothing found yet: nothing to keep
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        app.band_ui.tracks.clear();
        app.stop_band();
        assert!(!app.band_shown());
        for by_start in [false, true] {
            app.start_band_with(true);
            app.wait_for_start();
            assert!(app.band_ui.tracks.is_empty() && !app.band_ui.stopped);
            app.band_ui.tracks = table();
            app.stop_band();
            assert!(app.band.is_none() && app.band_shown() && !app.receiving());
            let shown = texts(&mut app);
            for want in ["CQ DE SP9ABC K", "CQ DE DL1AB", said.as_str()] {
                assert!(shown.contains(want), "{want}: {shown}");
            }
            assert!(
                !shown.lines().any(|l| l == txt().band_state_decoding),
                "{shown}"
            );
            // the word that was cut by Stop is no callsign
            app.copy_newest_call(&ctx);
            let copied = &app.copied.as_ref().unwrap().0;
            assert!(copied.contains("SP9ABC"), "{copied}");
            // a second Stop changes nothing
            app.stop_band();
            assert_eq!(app.band_ui.tracks.len(), 2);
            if by_start {
                app.start_band_with(true);
                app.wait_for_start();
                assert!(app.band.is_some() && app.band_ui.tracks.is_empty());
                assert!(!app.band_ui.stopped);
                app.stop_band();
            } else {
                // the Learn area has the place to itself, and the table waits
                let area = app.extra.workspace_kind();
                app.switch_workspace(crate::workspace::Workspace::Learn);
                assert!(!app.band_shown() && !texts(&mut app).contains(&said));
                app.switch_workspace(area);
                assert!(app.band_shown());
                app.clear_text();
                assert!(!app.band_shown() && app.band_ui.tracks.is_empty());
                // a Clear is taken back, and so is the choice of another mode
                assert!(texts(&mut app).contains(txt().undo));
                app.undo_clear_text();
                assert!(app.band_shown() && app.band_ui.tracks.len() == 2);
                app.set_mode(crate::settings::ModeChoice::Single);
                assert!(!app.band_shown());
                app.undo_clear_text();
                assert!(app.band_shown());
                app.clear_text();
                app.undo_clear_text();
                // an IQ file that stayed open waits behind the table; one that is opened takes its place
                app.iq_file = Some(crate::iq_file::IqOpen::new(crate::iq_file::tests::info(
                    None,
                )));
                assert!(app.band_shown() && !app.iq_panel_shown());
                assert!(texts(&mut app).contains("CQ DE SP9ABC K"));
                app.clear_text();
                assert!(app.iq_panel_shown());
                // (the view of the file asks for the mode "All" while it is shown, and gives the mode of before back)
                if let Some(open) = app.iq_file.as_mut() {
                    open.path = Some("no-such-file.wav".into());
                }
                app.wide_sync();
                assert!(app.wide_view_shown());
                app.undo_clear_text();
                app.wide_sync();
                texts(&mut app);
                assert!(
                    app.band_shown(),
                    "the undo holds with the file behind the table"
                );
                app.drop_stopped_band();
                assert!(!app.band_shown() && app.band_ui.tracks.is_empty());
                app.undo_clear_text();
                assert!(!app.band_shown(), "the undo went with it");
                app.iq_file = None;
            }
        }
    }

    #[test]
    fn a_refused_centre_is_said_and_the_window_shows_the_one_received() {
        let mut app = band_app("refused");
        app.start_band_with(true);
        app.wait_for_start();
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
        app.wait_for_start();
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
        app.wait_for_start();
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
        app.wait_for_start();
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

    /// A table of the band: every signal (its frequency in the baseband, the time of its first character, its text).
    fn table_of(signals: &[(f64, f64, &str)]) -> Vec<TrackEntry> {
        use cw_core::token::{encode, SPACE};
        use cw_engine::EngineEvent;
        use cw_iq::live::LiveEvent;
        let mut table = crate::band::TrackTable::default();
        for (track, (bb, from_s, text)) in (1u32..).zip(signals) {
            table.apply(&LiveEvent::Opened {
                track,
                bb_hz: *bb,
                rf_hz: Some(7_030_000.0 + bb),
                t_first: *from_s,
                snr_db: 20.0,
            });
            for (i, c) in text.chars().enumerate() {
                let token = match c {
                    ' ' => SPACE,
                    c => encode(&c.to_string()).unwrap()[0],
                };
                let time_s = from_s + 0.1 * i as f64;
                table.apply(&LiveEvent::Engine(cw_iq::decode::TrackEvent {
                    track,
                    time_s,
                    event: EngineEvent::Char {
                        channel: track,
                        ch: cw_core::decoder::DecodedChar::new(token, time_s, 0.9),
                    },
                }));
            }
        }
        table.list()
    }

    /// T67.33b: the decoded text of the table looks as the decoded text of the other tables does, the rows are low, and of a long text the end
    /// is seen (the newest characters), inside the window.
    #[test]
    fn the_text_of_the_table_is_as_visible_as_the_other_decoded_texts() {
        let mut app = band_app("table");
        let long = format!("{} TU SP9ABC", "CQ TEST DE SP9ABC ".repeat(13).trim_end());
        let mut signals = vec![(-100.0, 1.0, long.as_str())];
        for k in 0..9 {
            signals.push((1_000.0 * f64::from(k), 1.0, "CQ DE DL1ABC K"));
        }
        app.band_ui.tracks = table_of(&signals);
        for width in [600.0, 1000.0] {
            let shapes = text_shapes_of(width, |ui| app.band_table_ui(ui));
            let texts: Vec<_> = shapes
                .iter()
                .filter(|s| s.galley.text().contains("DL1ABC"))
                .collect();
            assert_eq!(texts.len(), 9);
            let format = &texts[0].galley.job.sections[0].format;
            let size = crate::textpanel::table_text_size(app.extra.text_size_pt);
            assert_eq!(format.font_id, egui::FontId::monospace(size));
            assert_eq!(format.color, app.theme.text);
            for two in texts.windows(2) {
                let row = two[1].pos.y - two[0].pos.y;
                assert!((size..=26.0).contains(&row), "a row of {row} points");
            }
            let end = shapes
                .iter()
                .find(|s| s.galley.text().ends_with("TU SP9ABC"))
                .expect("the newest characters are drawn");
            let right = end.pos.x + end.galley.rect.right();
            assert!(right <= width, "{width}: {right}");
        }
    }

    /// The text of the small window, one row or two.
    fn bar_text(app: &mut CwApp, height: f32) -> String {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let size = egui::vec2(900.0, height);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.compact_ui(ui));
        out.textures_delta.clear();
        let tail = ctx.data(|d| d.get_temp::<String>(crate::compact::bar_tail_id()));
        tail.unwrap_or_default()
    }

    /// T67.33b: the small window shows the text of one signal with its radio frequency: the one listened to, else the one picked, else the one
    /// that sent last, and it stays on it while that one goes on.
    #[test]
    fn the_small_window_shows_the_newest_text_of_the_band_with_its_frequency() {
        let mut app = band_app("bar");
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let b = "CQ DE DL1ABC";
        let at = |hz: f64, text: &str| format!("{} {text}", crate::rig::khz_text(hz));
        let (first, second) = (7_030_700.0, 7_035_100.0);
        for height in [80.0, 110.0] {
            app.band_ui.shown = None;
            app.band_ui.tracks = Vec::new();
            assert_eq!(bar_text(&mut app, height), "");
            app.band_ui.tracks = table_of(&[(700.0, 1.0, "CQ DE SP9ABC"), (5_100.0, 3.0, b)]);
            assert_eq!(bar_text(&mut app, height), at(second, b));
            // the other one sends a character later: the text does not jump
            let a = "CQ DE SP9ABC SP9ABC K";
            app.band_ui.tracks = table_of(&[(700.0, 3.0, a), (5_100.0, 3.0, b)]);
            assert_eq!(bar_text(&mut app, height), at(second, b));
            // it goes on while the first one is silent
            app.band_ui.tracks = table_of(&[(700.0, 9.0, a), (5_100.0, 3.0, b)]);
            assert_eq!(bar_text(&mut app, height), at(first, a));
            // the one picked in the table, then the one listened to
            app.band_ui.selected = Some(2);
            assert_eq!(bar_text(&mut app, height), at(second, b));
            app.band_ui.listening = Some(700.0);
            assert_eq!(bar_text(&mut app, height), at(first, a));
            (app.band_ui.selected, app.band_ui.listening) = (None, None);
        }
        app.stop();
    }

    /// T67.33b: in the smallest bar the frequency and a callsign still fit, and nothing lies on anything else.
    #[test]
    fn a_callsign_fits_in_the_narrowest_bar_of_the_band() {
        let mut app = band_app("narrow-bar");
        app.extra.my_call = "SP9XYZ".into();
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        app.band_ui.tracks = table_of(&[(700.0, 1.0, "CQ CQ DE SP9ABC")]);
        (app.band_ui.link, app.band_ui.found) = (Some(cw_sdr::LinkState::Running), 26);
        for width in [crate::compact::MIN_COMPACT.0, 560.0, 640.0, 900.0] {
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 80.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            for _ in 0..4 {
                ctx.data_mut(|d| {
                    d.remove::<Vec<(&'static str, egui::Rect)>>(crate::topbar::rects_id())
                });
                let mut out = ctx.run_ui(input.clone(), |ui| app.compact_ui(ui));
                out.textures_delta.clear();
            }
            let rects: Vec<(&'static str, egui::Rect)> = ctx
                .data(|d| d.get_temp(crate::topbar::rects_id()))
                .unwrap_or_default();
            let tail = ctx.data(|d| d.get_temp::<String>(crate::compact::bar_tail_id()));
            let tail = tail.unwrap_or_default();
            let at = crate::rig::khz_text(7_030_700.0);
            assert!(tail.starts_with(&at) && tail.ends_with("SP9ABC"), "{tail}");
            assert!(rects.iter().any(|(n, _)| *n == "tail"));
            for (i, (a, ra)) in rects.iter().enumerate() {
                assert!(screen.expand(0.5).contains_rect(*ra), "{width}: {a} {ra:?}");
                for (b, rb) in &rects[i + 1..] {
                    let both = ra.intersect(*rb);
                    let apart = both.width() <= 0.1 || both.height() <= 0.1;
                    assert!(apart, "{width}: {a} {ra:?} on {b} {rb:?}");
                }
            }
        }
        app.stop();
    }
}
