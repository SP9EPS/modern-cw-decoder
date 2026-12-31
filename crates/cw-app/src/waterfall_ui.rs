//! The waterfall panel (T15.11, T39.2): the image, the tuning by mouse
//! and wheel, the axis, the level meter of the top bar.
//! Two directions (T39.2): vertical (time runs down, frequency across, the labels of the stations at the axis under the picture: the usual one)
//! and horizontal (time runs to the right, the newest at the right edge; frequency runs down, the lowest at the top; each station's callsign stands
//! at the right edge at the height of its tone, as in CW Skimmer). The arithmetic is in `waterfall.rs`.

use crate::app::CwApp;
use crate::settings::ModeChoice;
use crate::strings::{fill, s as txt};
use crate::waterfall::{
    click_freq_in_range, hover_freq, hz_to_frac, outside_tune_range, place_labels, segments_for,
    time_ticks, wheel_to_freq_by, LabelSpans, Style, ROWS,
};
use crate::waterfall_look::{look_of, Kind};
use crate::wf_zoom::EdgeSign;
use cw_engine::zoom::{self, View};
use cw_lang::wf_label::LabelLevel;
use cw_lang::wf_letters::LINE_H;

/// The horizontal span that a label of the vertical view takes at `x`, as `wf_label` draws it (its side rule and its backing), points (S-1).
fn label_span(x: f32, left: bool, w: f32, rect: egui::Rect) -> (f32, f32) {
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
pub(crate) fn off_view_text(view: View, hz: f64, horizontal: bool) -> Option<String> {
    let v = view.frac_of(hz);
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

/// The least distance between two ticks of the frequency axis of a zoomed view, points: under the vertical picture and beside the horizontal one.
const TICK_GAP_V: f64 = 58.0;
const TICK_GAP_H: f64 = 18.0;
/// The room between two labels of an axis in the radio's kHz, points.
const KHZ_GAP: f64 = 6.0;

/// A label to place: the line's x, the side it wants, the full text, the short text, the channel it belongs to, the ground of the
/// chosen station.
type LabelItem = (
    f32,
    bool,
    String,
    Option<String>,
    Option<u32>,
    Option<egui::Color32>,
);

/// One line on the vertical view with its label (M66, T66.4).
struct VMarker {
    hz: f64,
    colour: egui::Color32,
    full: Option<String>,
    short: Option<String>,
    dashed: bool,
    /// A heavier line (the DX station that is free, M66, T66.7).
    heavy: bool,
    channel: Option<u32>,
    /// The ground of the label of the station the Radar card shows: the colour of its group, as its pin.
    fill: Option<egui::Color32>,
}

/// The state of a station for its label (from the Radar of the frame): the callsign, the seconds left of the window, the group
/// (`None` outside the scoring).
#[derive(Clone, Debug, Default)]
pub(crate) struct WfStation {
    pub channel: u32,
    pub call: Option<String>,
    pub left_s: Option<u32>,
    pub group: Option<cw_lang::sap::Group>,
    /// The role of the station on the exchange card (M66, T66.6): known only for a sure callsign of one of the two areas.
    pub role: Option<cw_lang::exch_card::StationRole>,
    /// The station is the DX station of the DX card (M66, T66.7): `Some(true)` while it is free to call now.
    pub dx: Option<bool>,
    /// The station was worked on this band (N1MM, FUNC2.4).
    pub worked: bool,
}

/// The height of one floor of labels at the axis of the vertical view, points (M66, T66.4).
pub(crate) const LABEL_FLOOR_H: f32 = 16.0;
/// Length of the triangle of a listening place, points (the page: `PLACE_LEN`).
const PLACE_LEN: f32 = 11.0;
/// Half of its base.
const PLACE_HALF: f32 = 6.0;

/// The triangle of a listening place of the DX station, as it is drawn.
struct DxPlace {
    points: [egui::Pos2; 3],
    /// How bright it is, `0..=1`.
    dim: f32,
}

/// The triangle of a listening place at `frac` of the frequency axis: it points at the axis (under the picture, or at its left in the
/// horizontal view). Outside the picture the newest one points over the edge it is beyond, the others are left out.
fn place_triangle(
    rect: egui::Rect,
    horizontal: bool,
    frac: f32,
    newest: bool,
) -> Option<[egui::Pos2; 3]> {
    // along the frequency axis, and away from the axis into the picture
    let len = if horizontal {
        rect.height()
    } else {
        rect.width()
    };
    let at = |along: f32, away: f32| {
        if horizontal {
            egui::pos2(rect.left() + away, rect.top() + along)
        } else {
            egui::pos2(rect.left() + along, rect.bottom() - away)
        }
    };
    if (0.0..=1.0).contains(&frac) {
        let x = frac * len;
        return Some([
            at(x, 0.0),
            at(x - PLACE_HALF, PLACE_LEN),
            at(x + PLACE_HALF, PLACE_LEN),
        ]);
    }
    let (tip, base) = if frac < 0.0 {
        (0.0, PLACE_LEN)
    } else {
        (len, len - PLACE_LEN)
    };
    newest.then(|| {
        [
            at(tip, PLACE_HALF + 1.0),
            at(base, 1.0),
            at(base, 2.0 * PLACE_HALF + 1.0),
        ]
    })
}

/// Distance of the label of a marker from its line, points.
pub(crate) const LABEL_GAP: f32 = 5.0;
/// The height of the text at the cursor with its backing, points.
pub(crate) const CURSOR_TEXT_H: f32 = 16.0;
/// A pointer at the top of the vertical picture has its text so far below it, points: clear of the word it is on and of the arrow of the mouse.
pub(crate) const CURSOR_TEXT_BELOW: f32 = 20.0;

/// Where the text at the cursor of the vertical view begins, `w` points wide in a picture between `edges`: on the `left` of the cursor's line `at` and of
/// the `trace` of the station it is on, else on the right of both, also where there is no room on the left, but always inside the picture.
pub(crate) fn note_from(at: f32, trace: f32, left: bool, w: f32, edges: (f32, f32)) -> f32 {
    let (before, after) = (at.min(trace) - LABEL_GAP - w, at.max(trace) + LABEL_GAP);
    // its backing is 2 points wider on each side
    let (first, last) = (edges.0 + 2.0, edges.1 - w - 2.0);
    if left && before >= first {
        before
    } else {
        after.min(last).max(first)
    }
}

/// The text of the label of a station whose callsign is known: the mark of the queue, `DX` for the DX station, the role where it is known (M66, T66.6),
/// the callsign and, at the full level, the seconds left. The page has the same order (`[1] CQ DL1ABC`, T67.50c).
fn station_label(
    level: LabelLevel,
    tag: Option<&str>,
    dx: bool,
    role: Option<&str>,
    call: &str,
    left_s: Option<u32>,
) -> String {
    let words = [dx.then_some("DX"), role, Some(call)];
    let who: Vec<&str> = words.into_iter().flatten().collect();
    // no points: they order the queue and are not shown (T66.12b)
    cw_lang::wf_label::label_text(level, tag, &who.join(" "), left_s)
}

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
/// The profile lines of the ridge look; they stand 1/(`RIDGE_ROWS` - 4) of the picture apart.
const RIDGE_ROWS: usize = 46;
/// The swing of a ridge line in the horizontal view, in rows (the vertical view swings by 3.2 rows; T39.26).
const RIDGE_SWING_H: f32 = 0.6;
/// Half the height of a label of the frequency axis of the horizontal view, points.
const AXIS_LABEL_HALF: f32 = 5.5;
/// Height of the strip with the seconds under the picture of the horizontal view, points (FUNC6.3): on the picture they covered the trace of the
/// lowest station.
const SECONDS_H: f32 = 13.0;
/// The lowest view that has the strip of the seconds, points; a lower one is the picture alone.
const SECONDS_FROM: f32 = 60.0;
/// The smallest bar that holds the buttons (their height is 22 points).
const BAR_MIN_H: f32 = 22.0;
/// Smallest distance between two labels of the horizontal view, points: one line of the 12-point font without a gap (17 before FUNC6.3), so that
/// two close stations keep their labels beside the picture that gave 13 points to the seconds.
const LABEL_ROW_H: f32 = 15.0;
/// Length of the short tone mark at each edge of the horizontal picture, points: the keying in the middle stays visible (T39.12).
const TONE_MARK_LEN: f32 = 10.0;
/// Size of the edge flash of the vertical view, points: across the picture and along it (UX38-2).
const FLASH_V: egui::Vec2 = egui::vec2(16.0, 6.0);
/// Distance of the vertical flash from the top of the picture, points: it stands on the newest rows (the labels, which it must not cover, are at the
/// axis since FUNC6.4).
pub(crate) const FLASH_V_TOP: f32 = 2.0;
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

/// The split of the horizontal view `h` points high into the picture and the strip of the seconds under it (FUNC6.3; as `pictureHeight` of the
/// page).
pub fn picture_and_seconds(h: f32) -> (f32, f32) {
    let strip = if h >= SECONDS_FROM { SECONDS_H } else { 0.0 };
    (h - strip, strip)
}

/// The split of a waterfall panel `h` points high into the picture and the bar under it (T39.25). The bar is the whole of
/// its height when the panel is very short, and never more than `BAR_H`.
pub fn picture_and_bar(h: f32) -> (f32, f32) {
    let h = h.max(0.0);
    let bar = BAR_H.min(h);
    (h - bar, bar)
}

/// Where the middle of each label of the frequency axis stands in a horizontal view `h` points high, from its top; `None`: there is no
/// room for it. `ticks`: the tone and its place. The labels at the ends stand whole inside the view, and the others give way to them and to
/// the thousands (as `pickAxisLabels` of the page).
fn axis_label_places(ticks: &[(f64, f32)], h: f32) -> Vec<Option<f32>> {
    let at = |i: usize| ticks[i].1.min(h - AXIS_LABEL_HALF).max(AXIS_LABEL_HALF);
    let rank = |i: usize| match ticks[i].0.round() as i64 % 1000 {
        _ if i == 0 || i + 1 == ticks.len() => 0,
        0 => 1,
        _ => 2,
    };
    let mut order: Vec<usize> = (0..ticks.len()).collect();
    order.sort_by_key(|&i| (rank(i), i));
    let mut out = vec![None; ticks.len()];
    for i in order {
        let free = |o: &f32| (o - at(i)).abs() >= 2.0 * AXIS_LABEL_HALF - 1e-3;
        if rank(i) == 0 || out.iter().flatten().all(free) {
            out[i] = Some(at(i));
        }
    }
    out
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
    /// The channel of the tone (`None`: an RTTY tone), for the list of the screen reader (T66.11).
    channel: Option<u32>,
    /// The ground of the label of the station the Radar card shows: the colour of its group, as its pin.
    fill: Option<egui::Color32>,
}

/// Text of the status bar as a sentence of its own: it begins with a capital letter.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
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

    /// The line of the empty text area when a clear signal is somewhere else than where the decoder listens (T67.38a): in the one-signal view of
    /// CW with a live input or a sound file that plays, when nothing was decoded for [`crate::rxstate::WAIT_S`] and no text is there.
    pub(crate) fn elsewhere_line(&mut self) -> Option<String> {
        let single = self.mode == ModeChoice::Single && !self.extra.rtty_enabled;
        let here = self.band.is_none() && !self.wide_view_shown() && self.worker.is_some();
        let rx = self.rx_inputs();
        // (for the state a file is "playing", whatever it has; the operator looks at the same empty text, T67.46b)
        let waits = match crate::rxstate::rx_state(&rx) {
            crate::rxstate::RxState::File => rx.quiet_s >= crate::rxstate::WAIT_S,
            state => state == crate::rxstate::RxState::Waiting,
        };
        let lost = self.link_lost().is_some();
        if !(single && here && waits && !lost && self.state.session_begun())
            || !self.state.copy_is_empty(self.revised_shown())
        {
            return None;
        }
        // the operator is told to click it: only what the picture shows
        let shown = self.shown_view();
        let shown = (shown.hz_at(0.0), shown.hz_at(1.0));
        let hz = self
            .state
            .tracks
            .elsewhere(self.sent_freq_hz, self.extra.capture_hz, shown)?;
        let tens = format!("{:.0}", (hz / 10.0).round() * 10.0);
        Some(crate::strings::fill(txt().tone_elsewhere, &[&tens]))
    }

    /// What the empty text area of one CW signal says (T67.46b), the first that is true: where a signal is that nobody listens to ([`Self::elsewhere_line`]),
    /// that the input is silent or too quiet, and before the first start how to begin. While a receiver opens or a long file is read it says that, in every mode.
    pub(crate) fn empty_text_line(&mut self) -> Option<String> {
        use crate::statusbar::{level_place_text, LevelWord};
        if self.connecting() {
            let empty = self.state.copy_is_empty(self.revised_shown());
            return empty.then(|| txt().sdr_opening.to_string());
        }
        if let Some(name) = self.loading() {
            let empty = self.state.copy_is_empty(self.revised_shown());
            return empty.then(|| fill(txt().file_loading_text, &[&name]));
        }
        let elsewhere = self.elsewhere_line();
        if elsewhere.is_some() {
            return elsewhere;
        }
        let single = self.mode == ModeChoice::Single;
        if !single || self.band.is_some() || !self.state.copy_is_empty(self.revised_shown()) {
            return None;
        }
        match self.level_word_now() {
            Some(LevelWord::Silent) => Some(sentence(txt().level_silent)),
            Some(LevelWord::Quiet) => {
                let word = sentence(&level_place_text(LevelWord::Quiet));
                Some(format!("{word}. {}", txt().level_quiet_tip))
            }
            // (after the click on Start there is nothing to begin with any more)
            _ => (self.worker.is_none()
                && !self.starting()
                && !self.state.session_begun()
                && !self.extra.rtty_enabled)
                .then(|| txt().tut_begin_text.to_string()),
        }
    }

    /// Whether [`Self::empty_text_line`] names a fault of the input, which is in the colour of a warning, as in the status bar.
    pub(crate) fn empty_text_warns(&mut self) -> bool {
        use crate::statusbar::LevelWord;
        let level = self.level_word_now();
        self.loading().is_none()
            && self.elsewhere_line().is_none()
            && matches!(level, Some(LevelWord::Silent | LevelWord::Quiet))
    }

    /// The text at the cursor on the tone `hz` (CW): the tone, in the dimmed part with the words that a click there tunes nothing (T39.61), and for a
    /// station that lies beyond the capture range with where that is; for a click that a track takes, where the click goes (`1170 → 1150 Hz`; T39.67).
    pub(crate) fn cursor_text(&self, hz: f64) -> String {
        use cw_engine::waterfall::ClickTarget;
        let tone = format!("{hz:.0} Hz");
        if outside_tune_range(((hz / 5.0).round() * 5.0).max(0.0)) {
            return format!("{tone} - {}", txt().wf_out_of_range);
        }
        match self.click_target(hz) {
            ClickTarget::Far { station_hz, .. } => {
                let far = fill(txt().wf_station_far, &[&format!("{station_hz:.0}")]);
                format!("{tone} - {far}")
            }
            ClickTarget::Snapped(to) if (to - hz).abs() >= 2.5 => fill(
                txt().wf_snap_to,
                &[&format!("{hz:.0}"), &format!("{to:.0}")],
            ),
            _ => tone,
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
        use cw_lang::sap::ActionKind;
        let now = self.state.stream_time_s;
        let out = self.state.sap.act(
            cw_lang::sap::Action {
                kind,
                epoch,
                channel,
            },
            now,
        );
        self.next_by_hand = true;
        // the station they choose may have its line out of the scrolled list of the Radar (a click on a line or a pin moves nothing)
        if out == cw_lang::sap::Outcome::Applied
            && matches!(
                kind,
                ActionKind::Next | ActionKind::TogglePin | ActionKind::Skip | ActionKind::Back
            )
        {
            self.radar_reveal = true;
        }
        if let cw_lang::sap::Outcome::Listen(ch) = out {
            let rows = self.state.radar.rows(now, self.worker.is_some());
            if let Some(r) = rows.iter().find(|r| r.channel == ch) {
                self.listen_to(r.freq_hz.round());
            } else if crate::ears::is_far(ch) {
                self.rig_note = Some((
                    crate::strings::s().ears_listen.to_string(),
                    std::time::Instant::now(),
                ));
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
            self.leave_the_text();
        }
        self.freq_hz = hz;
        self.clear_cw_note();
        self.pending_mode_send = true;
    }

    /// Whether the picture runs horizontally (the setting `wf_orient`, T39.2).
    pub(crate) fn wf_horizontal(&self) -> bool {
        self.extra.wf_orient == "horizontal"
    }

    /// The callsign label of each channel whose callsign is known (T39.2, T39.36), as on the page: with many signals from the cards per channel,
    /// where they are drawn (the switch is on), with one signal from what was heard on its channel. In the DX area the DX station has its label by
    /// its callsign (T66.7).
    pub(crate) fn channel_call_labels(&self) -> Vec<(u32, String)> {
        // the Learn area names no callsign on the waterfall: it would give the answer away before the text is revealed (T49.19, as on the page)
        if self.extra.workspace_kind() == crate::workspace::Workspace::Learn {
            return Vec::new();
        }
        let (exch, zones) = (&self.state.exch, self.zone_table());
        let dx = (self.extra.workspace_kind() == crate::workspace::Workspace::Dx)
            .then(|| self.state.dx.station(self.state.stream_time_s))
            .flatten();
        if !self.per_channel_wanted() {
            // the single mode (T39.36): the call heard on its channel, not the one of the exchange card, which keeps the last QSO of any
            // station
            if self.mode == ModeChoice::Single && !self.extra.rtty_enabled {
                let open = self.state.channels.iter().filter(|c| !c.closed);
                return open
                    .filter_map(|c| Some((c.id, exch.channel_label(c.id, zones, dx)?)))
                    .collect();
            }
            return Vec::new();
        }
        exch.channel_cards(zones)
            .iter()
            .filter_map(|c| Some((c.channel, exch.card_label(c.channel, &c.areas, dx)?)))
            .collect()
    }

    /// The look of the picture as the settings give it (T39.22).
    pub(crate) fn wf_style(&self) -> Style {
        Style::of(&self.extra.wf_look, self.extra.wf_fade_pct)
    }

    /// How many columns (rows in the vertical view) the picture shows: all, or the newest ones that the ridge look draws.
    pub(crate) fn columns_across(&self) -> usize {
        match look_of(&self.extra.wf_look).kind {
            Kind::Ridge => RIDGE_ROWS - 4,
            Kind::Pixel => ROWS,
        }
    }

    /// How far the rows have slid towards the next one, `0..=1` (smooth scrolling, T39.22): the time since the last row over
    /// the time between rows. Zero when the scrolling is stepped or nothing is being read.
    pub(crate) fn scroll_frac(&self, ui: &egui::Ui) -> f32 {
        if !self.extra.wf_smooth_scroll
            || self.worker.is_none()
            || self.wf_row_at <= 0.0
            || self.state.past.is_some()
        {
            return 0.0;
        }
        let now = ui.input(|i| i.time);
        (((now - self.wf_row_at) / self.wf_row_gap.max(0.01)) as f32).clamp(0.0, 1.0)
    }

    /// The texture of the picture: made again when the rows, the level settings, the look, the smoothing, the glow or the
    /// direction changed. A ridge look draws lines instead and needs no texture (T39.22).
    fn refresh_waterfall_texture(&mut self, ui: &mut egui::Ui) {
        let live = self.state.waterfall.version();
        if live != self.wf_row_seen {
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
            self.wf_row_seen = live;
        }
        let amber = self.theme.wf_amber;
        // the level settings: Auto and the contrast (an offset under Auto); a change draws the rows again
        let levels = (self.extra.wf_auto, self.extra.wf_range_db.to_bits());
        let horizontal = self.wf_horizontal();
        let look_same = self.texture_style.0 == self.extra.wf_look
            && self.texture_style.1 == self.extra.wf_fade_pct;
        let smooth = self.extra.wf_smooth_image;
        let glow = self.extra.wf_bloom;
        // a zoomed view has a picture of its own, made of the finer spectrum (FUNC8)
        let fine = self.follow_zoom(ui.ctx());
        // what is seen: the live picture, or the stopped one (FUNC8.5)
        let version = self.seen_history().version();
        let past = self.state.past.as_ref().map(|p| (version, p.made));
        if self.texture.is_none()
            || self.wf_view.drawn_past != past
            || self.wf_view.drawn != fine
            || self.texture_version != version
            || self.texture_amber != amber.is_some()
            || self.texture_levels != levels
            || self.texture_horizontal != horizontal
            || !look_same
            || self.texture_smooth != smooth
            || self.texture_bloom != glow
        {
            self.wf_view.drawn = fine;
            self.wf_view.drawn_past = past;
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
            let (w, h, rgba) = if fine.is_some() {
                self.state.zoomed.rgba(
                    self.seen_history(),
                    (self.extra.wf_range_db, self.extra.wf_auto),
                    &style,
                    horizontal,
                )
            } else if horizontal {
                self.seen_history().rgba_horizontal(
                    self.extra.wf_range_db,
                    self.extra.wf_auto,
                    &style,
                )
            } else {
                self.seen_history()
                    .rgba(self.extra.wf_range_db, self.extra.wf_auto, &style)
            };
            let options = if smooth {
                egui::TextureOptions::LINEAR
            } else {
                egui::TextureOptions::NEAREST
            };
            // the glow of the picture (not on the light look, as the mockup): the same picture, blurred and lifted
            if glow && !style.light {
                // the finer picture has three times as many columns: every third one is enough for a glow
                let (gw, gh, thin) = if fine.is_some() {
                    crate::wf_zoom::every_third(w, h, &rgba, horizontal)
                } else {
                    (w, h, Vec::new())
                };
                let from = if fine.is_some() { &thin } else { &rgba };
                let halo = crate::waterfall::bloom_rgba(gw, gh, from);
                let image = crate::waterfall::color_image(gw, gh, &halo, amber);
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
    /// on a light backing, amber at night as the picture; the others have `ink` on a dark one (T39.22).
    pub(crate) fn label_colours(&self, ink: egui::Color32) -> (egui::Color32, egui::Color32) {
        let night = self.extra.theme_choice() == crate::theme::ThemeChoice::Night;
        match (look_of(&self.extra.wf_look).light, night) {
            (true, false) => (
                egui::Color32::from_rgb(0x12, 0x23, 0x4a),
                egui::Color32::from_white_alpha(224),
            ),
            (true, true) => (
                egui::Color32::from_rgb(0x1c, 0x10, 0x06),
                egui::Color32::from_rgba_unmultiplied(0xd0, 0x8c, 0x50, 224),
            ),
            _ => (ink, egui::Color32::from_black_alpha(150)),
        }
    }

    /// The ink and the backing of a label: `fill` is that of the chosen station ([`Self::chosen_fill`]).
    fn filled_or(&self, fill: Option<egui::Color32>) -> (egui::Color32, egui::Color32) {
        match fill {
            Some(f) => (self.theme.bg_window, f),
            None => self.label_colours(self.theme.wf_label),
        }
    }

    /// The ground of the label of a station when it is the one the Radar card shows, whose pin is filled too: a station
    /// outside the queue that was clicked, else the choice of the queue.
    pub(crate) fn chosen_fill(&self, channel: u32) -> Option<egui::Color32> {
        let selected = self.state.sap.queue().view().selected;
        let (focus, under) = self.radar_focus;
        // a row of the Radar: the DX station of the DX area is none, a choice left from the Contest area does not fill its label
        let st = |ch: u32| {
            let mut rows = self.wf_stations.iter().filter(|x| x.dx.is_none());
            rows.find(|x| x.channel == ch)
        };
        let shown = focus
            .filter(|&f| under == selected && st(f).is_some())
            .or(selected);
        (shown == Some(channel)).then(|| {
            st(channel)
                .and_then(|x| x.group)
                .map_or(self.theme.outside_color(), |g| self.theme.group_color(g))
        })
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
        let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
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
            let history = self.seen_history();
            let units = if self.wf_view.drawn.is_some() {
                let zoomed = &self.state.zoomed;
                zoomed.units_row(history, a, (range, auto), POINTS, (from, to))
            } else {
                history.units_row(a, range, auto, POINTS, from, to)
            };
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
        view: View,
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
            let at = view.frac_of(hz).clamp(0.0, 1.0);
            let full = view.image_frac(at).clamp(0.0, 1.0);
            let col =
                ((full * crate::waterfall::COLS as f32) as usize).min(crate::waterfall::COLS - 1);
            if self.state.waterfall.level_now(col, range, auto) < FLASH_LEVEL {
                continue;
            }
            let (size, centre) = if horizontal {
                let y = rect.top() + at * rect.height();
                (FLASH_H, egui::pos2(rect.right() - 2.0 - FLASH_H.x / 2.0, y))
            } else {
                let x = rect.left() + at * rect.width();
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
        view: View,
    ) {
        if self.extra.rtty_enabled {
            return;
        }
        let dim = egui::Color32::from_black_alpha(110);
        let at = |hz: f64| view.frac_of(hz).clamp(0.0, 1.0);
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

    /// The places where the DX station found its last callers (FUNC3.4), as triangles at the frequency axis: the newest full, the older
    /// ones dimmed. A place is counted from where the DX station is heard now. The newest outside the picture points over its edge.
    fn dx_places(&self, rect: egui::Rect, horizontal: bool, seen: View) -> Vec<DxPlace> {
        if !(self.pileup_wanted() && self.pileup_possible()) {
            return Vec::new();
        }
        let view = self.dx_places_seen(self.state.stream_time_s);
        let dx_hz = self
            .state
            .channels
            .iter()
            .find(|c| !c.closed)
            .map_or(self.freq_hz, |c| c.freq_hz);
        // an old place is dimmed as its value on the card is
        let fresh = view
            .offset_t
            .is_some_and(|t| self.state.stream_time_s - t < crate::cards::LISTEN_STALE_S);
        // the older ones first, so that the newest lies on top
        let places = view.places.iter().enumerate().rev();
        places
            .filter_map(|(i, offset)| {
                let frac = seen.frac_of(dx_hz + offset);
                Some(DxPlace {
                    points: place_triangle(rect, horizontal, frac, i == 0)?,
                    dim: if i == 0 && fresh { 1.0 } else { 0.5 },
                })
            })
            .collect()
    }

    /// Draws the triangles of [`Self::dx_places`].
    fn paint_dx_places(&self, painter: &egui::Painter, places: &[DxPlace]) {
        // the colours of the labels: they are seen on every look of the picture, in the light theme too
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        for p in places {
            painter.add(egui::Shape::convex_polygon(
                p.points.to_vec(),
                ink.gamma_multiply(p.dim),
                egui::Stroke::new(1.5, backing),
            ));
        }
    }

    /// In the one-signal view, when the station that is heard lies outside the picture (the narrow views), its sign at the edge it is beyond: an arrow and
    /// what its label says, `label` with its short form, or the frequency, `-> 2500 Hz` (the picture is not switched; T39.61). Gives back where it stands.
    fn paint_off_view_tuning(
        &mut self,
        painter: &egui::Painter,
        rect: egui::Rect,
        horizontal: bool,
        view: View,
        label: Option<(String, Option<String>)>,
    ) -> Option<egui::Rect> {
        if self.extra.rtty_enabled || self.mode != ModeChoice::Single {
            return None;
        }
        let target = self.heard_channel().map_or(self.tuned_hz(), |(_, hz)| hz);
        let text = off_view_text(view, target, horizontal)?;
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        let set = |text: String| painter.layout_no_wrap(text, egui::FontId::monospace(12.0), ink);
        let arrow = text.split(' ').next().unwrap_or_default();
        let galley = label
            .into_iter()
            .flat_map(|(full, short)| [Some(full), short])
            .flatten()
            .map(|said| set(format!("{arrow} {said}")))
            .find(|g| g.size().x <= rect.width() - 36.0)
            .unwrap_or_else(|| set(text.clone()));
        let beyond_end = view.frac_of(target) > 1.0;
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
                // away from the axis labels (not "1000 -> 2500")
                egui::pos2(rect.left() + 30.0, rect.bottom() - 3.0),
                egui::Align2::LEFT_BOTTOM,
            ),
            (true, false) => (
                egui::pos2(rect.left() + 30.0, rect.top() + 3.0),
                egui::Align2::LEFT_TOP,
            ),
        };
        let at = align.anchor_size(pos, galley.size());
        painter.rect_filled(at.expand(2.0), 2.0, backing);
        painter.galley(at.min, galley, ink);
        self.wf_view.signs.push(EdgeSign {
            rect: at.expand(2.0),
            hz: target,
            channel: None,
        });
        Some(at.expand(2.0))
    }

    /// The tooltip and the pointer over the picture: over a sign at the edge a hand and where a click goes back to, else what a click does while every signal
    /// is decoded, and how the picture is zoomed and moved. That one covers the row under the panel and the pointer rests on the picture all the time, so it
    /// is shown for a few seconds ([`crate::wf_zoom::ViewState::tip_left`]) and then not again until the pointer has left the picture.
    fn wf_hover(
        &mut self,
        resp: &egui::Response,
        picture: egui::Rect,
        sign: Option<EdgeSign>,
        single: bool,
    ) {
        // `resp` is the whole panel: over the bar under the picture the buttons say what they do
        let over = resp
            .hover_pos()
            .is_some_and(|p| picture.contains(p) || sign.is_some());
        if !over {
            self.wf_view.tip_since = None;
            return;
        }
        let resp = resp.clone();
        if let Some(sign) = sign {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(fill(txt().wf_back_to, &[&format!("{:.0}", sign.hz)]));
            return;
        }
        let now = resp.ctx.input(|i| i.time);
        let Some(left) = self.wf_view.tip_left(now) else {
            return;
        };
        let resp = if single {
            resp.on_hover_text(format!("{}\n{}", txt().wf_view_tip, txt().wf_back_tip))
        } else {
            resp.on_hover_text(format!(
                "{}\n{}\n{}",
                txt().click_listen_tip,
                txt().wf_view_tip,
                txt().wf_back_tip
            ))
        };
        self.wf_view.tip_runs(&resp, now, left);
    }

    /// A label of a line at `x` on a dark backing, `LABEL_GAP` from the line, at the axis under the picture (FUNC6.4): on its `floor`, counted from the
    /// axis up; to the left of the line when `left` (or when it would run out of the picture on the right), else to the right. The text colour
    /// is the waterfall label colour of the palette (white, amber at night), never the text colour of the window. Gives back where it stands.
    #[allow(clippy::too_many_arguments)]
    fn wf_label(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        x: f32,
        left: bool,
        label: &str,
        fill: Option<egui::Color32>,
        floor: usize,
    ) -> egui::Rect {
        let (ink, backing) = self.filled_or(fill);
        let galley = painter.layout_no_wrap(label.to_string(), egui::FontId::monospace(12.0), ink);
        let (from, to) = label_span(x, left, galley.size().x, rect);
        let bottom = rect.bottom() - floor as f32 * LABEL_FLOOR_H;
        let backed = egui::Rect::from_x_y_ranges(from..=to, bottom - LABEL_FLOOR_H..=bottom);
        painter.rect_filled(backed, 2.0, backing);
        let at = egui::pos2(from + 2.0, backed.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, ink);
        backed
    }

    /// The level of the labels in force (M66, T66.4): the setting, else the old yes/no setting (the callsign in every area since the points
    /// left the screen, T66.12b).
    pub(crate) fn wf_label_level(&self) -> LabelLevel {
        LabelLevel::resolve(&self.extra.wf_label_level, self.extra.wf_labels)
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
        self.wf_view.on_screen = true;
        self.wf_view.signs.clear();
        self.zoom_follows_tone(ui.input(|i| i.time));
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
        self.wf_labels_for_reader(ui, whole);
        self.back_tell_reader(ui);
        self.span_quick(ui, bar);
        self.wf_panel_button(ui, bar);
        // the settings panel opens under the bottom left corner of the waterfall (T39.26)
        self.wf_anchor = all.left_bottom();
    }

    /// The labels of the waterfall as a list for the screen reader (T66.11; `#wf-labels-sr` of the page is the twin): one item per label in
    /// the order of pitch, with the full text also of the labels the picture leaves out or shortens. A station of the queue is a button
    /// with its choice as the selected state, which the reader can press (it chooses the station, as a click on its label); it is no Tab
    /// stop, the keyboard goes through the queue of the Radar. Nothing is drawn: the items have no size.
    fn wf_labels_for_reader(&mut self, ui: &mut egui::Ui, whole: egui::Rect) {
        let mut labels = self.wf_reader_labels.clone();
        labels.sort_by(|a, b| a.0.total_cmp(&b.0));
        let at = egui::Rect::from_min_size(whole.min, egui::Vec2::ZERO);
        let list = ui.interact(at, ui.scope_id().with("wf-labels-sr"), egui::Sense::hover());
        list.widget_info(|| egui::WidgetInfo::labeled(egui::Role::List, true, txt().wf_labels_sr));
        let queue = self.state.sap.queue().view();
        let mut pick = None;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(at)
                .accessibility_parent(list.id),
            |ui| {
                for (k, (_, text, ch)) in labels.iter().enumerate() {
                    let tag = ch.filter(|c| queue.tag(*c).is_some());
                    let sense = if tag.is_some() {
                        egui::Sense::CLICK
                    } else {
                        egui::Sense::hover()
                    };
                    let r = ui.interact(at, ui.scope_id().with(("wf-label-sr", k)), sense);
                    match tag {
                        Some(c) => {
                            let chosen = queue.selected == Some(c);
                            r.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::Button, true, chosen, text)
                            });
                            if r.clicked() {
                                pick = Some(c);
                            }
                        }
                        None => {
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::ListItem, true, text)
                            });
                        }
                    }
                }
            },
        );
        if let Some(c) = pick {
            self.choose_by_label(c);
        }
    }

    /// A click on the label of a station of the queue: it is the choice, and the card shows it with its line in view, also when it was the choice
    /// before and the card showed a station outside the queue.
    fn choose_by_label(&mut self, channel: u32) {
        let epoch = self.state.radar.epoch();
        self.sap_act(cw_lang::sap::ActionKind::Select, Some(channel), epoch);
        self.radar_focus = (None, None);
        self.radar_reveal = true;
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
        // (the row of the view of an IQ file is higher: there it is as high as its neighbours)
        let height = (bar.height() - 4.0).clamp(22.0, 28.0);
        let rect = egui::Rect::from_min_size(
            egui::pos2(bar.right() - width - 4.0, bar.top() + 2.0),
            egui::vec2(width, height),
        );
        self.wf_panel_button_rect = rect;
        let open = self.extra.wf_panel_open;
        let resp = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                // the bar is 26 points: a button of the 28 points of the calm look would stand out of it and the panel would grow
                // by the difference on every frame (T51.8)
                ui.spacing_mut().interact_size.y = height;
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
            .max_width(screen.width() - 2.0 * WF_PANEL_EDGE)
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
        // a window pulled wider grows to the left of that corner: it goes to the right again instead of out of the screen (T67.51)
        let rect_corner = win.as_ref().map(|r| {
            let rect = r.response.rect;
            let right = rect.right().min(screen.right());
            egui::pos2(right.max(screen.left() + rect.width()), rect.top())
        });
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
            egui::vec2((bar.width() * 0.8).min(400.0), 22.0),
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
            .find(|v| Some(*v) == self.pressed_span());
        let (picked, right) = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().interact_size.y = 22.0; // see `wf_panel_button` (T51.8)
                    let picked = crate::group::pick(ui, &items, now);
                    self.zoom_buttons(ui);
                    self.back_buttons(ui);
                    (picked, ui.min_rect().right())
                },
            )
            .inner;
        if let Some(v) = picked {
            self.change(crate::settings_ui::Setting::WfSpan(v.into()));
        }
        self.zoom_text(ui, bar, right);
    }

    /// The vertical view: time runs down, frequency across, the frequency axis under the picture. The words of the stations stand beside their traces and
    /// the labels at the axis, so that nothing covers the newest rows (FUNC6.4).
    pub(crate) fn draw_vertical(
        &mut self,
        ui: &mut egui::Ui,
        whole: egui::Rect,
        resp: &egui::Response,
    ) {
        let (pic_h, _) = picture_and_axis(whole.height());
        // a banner over the top moves the picture down under itself: the newest rows are seen, the oldest are behind the axis as long as it is there
        let under = self
            .banner_bottom
            .map_or(0.0, |y| (y - whole.top()).clamp(0.0, pic_h));
        let size = egui::vec2(whole.width(), pic_h);
        let pic = egui::Rect::from_min_size(whole.min + egui::vec2(0.0, under), size);
        // the part of the picture that is seen
        let rect = pic.with_max_y(whole.top() + pic_h);
        let painter = ui.painter_at(whole);
        // the span (setting): only the picture is cropped; the rows are the same
        let view = self.shown_view();
        let style = self.wf_style();
        let (a, b) = self.picture_part(view);
        let uv = egui::Rect::from_min_max(egui::pos2(a, 0.0), egui::pos2(b, 1.0));
        // the brightness of the setting dims the picture only (the night)
        let frac = self.scroll_frac(ui);
        let seen = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        self.paint_picture(&seen, pic, uv, false, frac, &style);
        if style.crt {
            self.paint_crt(&painter, rect);
        }
        self.paint_range_dim(&painter, rect, false, view);
        let x_of = |hz: f64| rect.left() + view.frac_of(hz) * rect.width();
        let single = self.mode == ModeChoice::Single;
        let reverse = self.extra.rtty.reverse;
        // the label of a tone stands on the outer side of the pair, so that the other tone's line does not cross it
        // (NOR: the mark is the lower tone and its label goes left; REV: right)
        let mark_left = !reverse;
        // on a stopped picture of a radio that was elsewhere nothing of the tuning of now has a place: neither its line nor its band
        let moved = self.state.past.is_some() && self.dial_moved().is_some();
        if moved {
        } else if self.extra.rtty_enabled {
            // the thin line at the space tone, with a short label on its outer side; the mark tone is drawn below
            let x = x_of(self.extra.rtty.space_hz());
            painter.vline(
                x,
                rect.y_range(),
                egui::Stroke::new(1.0, self.theme.wf_label),
            );
            self.wf_label(&painter, rect, x, !mark_left, "S", None, 0);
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
            if self.capture_edge_seen(view, target) {
                painter.rect_filled(band, 0.0, egui::Color32::from_white_alpha(30));
            }
        }
        // the markers with a label: the channels (CW), the mark tone (RTTY: it is the one tuned, the centre is internal);
        // a label has its full text and, for a channel, its short form: the frequency alone (S-1). The text, the colour of the
        // line and the floors of the labels follow the level of the setting and the scoring of the Radar (M66, T66.4)
        let level = self.wf_label_level();
        let mut markers: Vec<VMarker> = Vec::new();
        // a stopped picture has no stations of now on it: only the line of the tuned tone (FUNC8.5)
        let past = self.state.past.is_some();
        if past && !self.extra.rtty_enabled {
            markers.extend(self.past_target().map(|hz| VMarker {
                hz,
                colour: self.theme.error,
                full: None,
                short: None,
                heavy: false,
                dashed: false,
                channel: None,
                fill: None,
            }));
        } else if self.extra.rtty_enabled && !moved {
            let mark = self.extra.rtty.mark_hz();
            markers.push(VMarker {
                hz: mark,
                colour: self.theme.error,
                full: Some(format!("M {mark:.0} Hz")),
                short: None,
                heavy: false,
                dashed: false,
                channel: None,
                fill: None,
            });
        } else if !moved {
            let calls = self.channel_call_labels();
            for c in self.state.channels.iter().filter(|c| !c.closed) {
                // the channel that sent the alarm is drawn in the alarm colour for a while (T15.9)
                let alarm = self.state.alert.channel_marked(c.id, self.ui_time_s);
                let queue = self.state.sap.queue().view().tag(c.id);
                let st = self.wf_stations.iter().find(|x| x.channel == c.id);
                let (colour, dashed) = if alarm {
                    (self.theme.mycall_fg, false)
                } else if queue.is_some() {
                    (self.theme.ok, false)
                } else if let Some(g) = st.and_then(|s| s.group) {
                    // the colour of the group
                    (self.theme.group_color(g), false)
                } else if st.is_some_and(|s| s.dx.is_none()) {
                    // a row of the Radar outside the scoring: a dashed line (the DX station of the DX area is no row of the Radar)
                    (self.theme.outside_color(), true)
                } else {
                    (self.theme.error, false)
                };
                let mark = queue
                    .as_deref()
                    .map(|t| format!("{} ", crate::radar_ui::queue_mark(t)))
                    .unwrap_or_default();
                let freq = format!("{mark}{:.0} Hz", c.freq_hz);
                let old = match c.wpm.map(|w| format!("{w:.0}")) {
                    Some(w) => format!(
                        "{mark}{}",
                        fill(txt().channel_label, &[&format!("{:.0}", c.freq_hz), &w])
                    ),
                    None => freq.clone(),
                };
                let card = calls.iter().find(|(ch, _)| *ch == c.id);
                let call = cw_lang::wf_label::label_call(
                    st.and_then(|x| x.call.as_deref()),
                    card.map(|(_, l)| l.as_str()),
                );
                let role = st.and_then(|x| x.role).map(|r| match r {
                    cw_lang::exch_card::StationRole::Cq => txt().role_cq,
                    cw_lang::exch_card::StationRole::Caller => txt().role_caller,
                });
                let dx_free = st.and_then(|x| x.dx);
                let full = match (level, call) {
                    (LabelLevel::Off, _) => None,
                    (_, Some(call)) => {
                        let left = st.and_then(|x| x.left_s);
                        let text = station_label(
                            level,
                            queue.as_deref(),
                            // the DX station of the DX card carries `DX` (M66, T66.7)
                            dx_free.is_some(),
                            role,
                            call,
                            left,
                        );
                        Some(if st.is_some_and(|x| x.worked) {
                            format!("{text} {}", crate::n1mm::WORKED_MARK)
                        } else {
                            text
                        })
                    }
                    // no callsign yet: the pitch and the speed, as before
                    (_, None) => Some(old),
                };
                let short = full.is_some().then_some(freq);
                // "call now": the DX station that is free gets the colour of "ok" and a heavier line (M66, T66.7)
                let free = dx_free == Some(true);
                markers.push(VMarker {
                    hz: c.freq_hz,
                    colour: if free { self.theme.ok } else { colour },
                    heavy: free,
                    full,
                    short,
                    dashed,
                    channel: Some(c.id),
                    fill: self.chosen_fill(c.id),
                });
            }
        }
        // under a banner a low picture (Ragchew) has no room for a label and a line of words: the words stay, the callsign that raised the alarm is one
        // of them, and the labels are back when the banner goes
        let low = rect.height() < LABEL_FLOOR_H + LINE_H as f32;
        let bare = under > 0.0 && low && self.has_words(&style);
        // the lines first, then the labels that fit along the axis in up to three floors: a label that touches one placed before it, or the triangle
        // of a listening place, moves to the next floor, else takes its short form, else it is left out and counted in "+N" at the right end. A
        // station outside the picture has no line, its label sits at the edge it is beyond, with an arrow
        let font = egui::FontId::monospace(12.0);
        let mut items: Vec<LabelItem> = Vec::new();
        let mut reader = Vec::new();
        // the station that is heard has one sign when it is outside, the arrow, with what its label says
        let heard = self.heard_channel().map(|(ch, _)| ch);
        let mut arrow_label = None;
        for m in markers {
            let raw = x_of(m.hz);
            let x = raw.clamp(rect.left(), rect.right());
            let inside = raw >= rect.left() && raw <= rect.right();
            if inside {
                let stroke = egui::Stroke::new(if m.heavy { 3.0 } else { 1.5 }, m.colour);
                if m.dashed {
                    painter.add(egui::Shape::dashed_line(
                        &[egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        stroke,
                        6.0,
                        4.0,
                    ));
                } else {
                    painter.line_segment(
                        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        stroke,
                    );
                }
            }
            if let Some(label) = m.full {
                if !self.extra.rtty_enabled {
                    reader.push((m.hz, label.clone(), m.channel));
                }
                if !inside && heard.is_some() && m.channel == heard {
                    arrow_label = Some((label, m.short));
                    continue;
                }
                if bare {
                    continue;
                }
                let arrow = if inside {
                    ""
                } else if raw < rect.left() {
                    "\u{25c0} "
                } else {
                    "\u{25b6} "
                };
                let left = self.extra.rtty_enabled && mark_left;
                items.push((
                    x,
                    left,
                    format!("{arrow}{label}"),
                    m.short.map(|t| format!("{arrow}{t}")),
                    m.channel,
                    m.fill,
                ));
            }
        }
        let width = |text: &str| {
            painter
                .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        };
        let spans_of = |items: &[LabelItem]| -> Vec<LabelSpans> {
            items
                .iter()
                .map(|(x, left, full, short, ..)| {
                    (
                        label_span(*x, *left, width(full), rect),
                        short
                            .as_ref()
                            .map(|s| label_span(*x, *left, width(s), rect)),
                    )
                })
                .collect()
        };
        let places = if past {
            Vec::new()
        } else {
            self.dx_places(rect, false, view)
        };
        // what a line of words must not touch: the triangles, the labels, the note of a tuning outside the picture
        let mut taken: Vec<egui::Rect> = places
            .iter()
            .map(|p| egui::Rect::from_points(&p.points))
            .collect();
        let at_axis: Vec<(f32, f32)> = taken.iter().map(|r| (r.left(), r.right())).collect();
        // on a low picture there are fewer floors: the newest rows, on which the flash stands, stay free
        let free = rect.height() - FLASH_V_TOP - FLASH_V.y;
        let most = ((free / LABEL_FLOOR_H) as usize).min(cw_lang::wf_label::MAX_FLOORS);
        let floors = |items: &[LabelItem]| {
            cw_lang::wf_label::place_floors(&spans_of(items), &at_axis, 4.0, most)
        };
        let mut plan = floors(&items);
        // the chosen station is never one of the "+N": only when it has no place it goes first, so that the labels do not jump at every choice
        if let Some(at) = items.iter().position(|i| i.5.is_some()) {
            if plan[at].is_none() {
                items[..=at].rotate_right(1);
                plan = floors(&items);
            }
        }
        let mut hidden = 0;
        let mut hits: Vec<(egui::Rect, u32)> = Vec::new();
        for ((x, left, full, short, channel, fill), placed) in items.iter().zip(plan) {
            let Some(p) = placed else {
                hidden += 1;
                continue;
            };
            let text = if p.short {
                short.as_ref().unwrap_or(full)
            } else {
                full
            };
            let r = self.wf_label(&painter, rect, *x, *left, text, *fill, p.floor);
            taken.push(r);
            if let Some(ch) = channel {
                hits.push((r, *ch));
                let hz = self
                    .state
                    .channels
                    .iter()
                    .find(|c| c.id == *ch)
                    .map(|c| c.freq_hz);
                if let Some(hz) = hz.filter(|hz| !(0.0..=1.0).contains(&view.frac_of(*hz))) {
                    self.wf_view.signs.push(EdgeSign {
                        rect: r,
                        hz,
                        channel: Some(*ch),
                    });
                }
            }
        }
        self.wf_label_hits = hits;
        self.wf_reader_labels = reader;
        if hidden > 0 {
            taken.push(self.wf_label(
                &painter,
                rect,
                rect.right() - LABEL_GAP,
                true,
                &format!("+{hidden}"),
                None,
                0,
            ));
        }
        self.wf_view.arrow = self.paint_off_view_tuning(&painter, rect, false, view, arrow_label);
        let sign = resp.hover_pos().and_then(|p| self.wf_view.sign_at(p));
        taken.extend(self.wf_view.arrow);
        let words = self.paint_lines(&painter, pic, rect, view, frac, &style, &taken);
        let word_at = |p: egui::Pos2| crate::wf_letters_ui::word_at(&words, rect, p);
        if self.extra.wf_edge_flash && !past {
            self.paint_edge_flashes(&painter, rect, false, view);
        }
        self.paint_dx_places(&painter, &places);
        self.paint_past_mark(ui, &painter, rect);
        // the position as a fraction of the whole picture (the arithmetic of the tuning); on a word it is the trace of its station
        let frac_at = |p: egui::Pos2| {
            if let Some(hz) = word_at(p) {
                return hz_to_frac(hz);
            }
            let at = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            view.image_frac(at)
        };
        // the cursor: a thin line and its frequency at the top, on a backing, because a trace or a word can stand there; a pointer at the top has it below; over a
        // sign at the edge there is none, because a click there tunes nothing
        let free = |p: &egui::Pos2| rect.contains(*p) && sign.is_none();
        if let Some(pos) = resp.hover_pos().filter(free) {
            let hz = hover_freq(frac_at(pos));
            let at = x_of(hz);
            let mut text;
            let (mut colour, backing) = self.label_colours(self.theme.wf_label);
            let cursor_stroke = egui::Stroke::new(1.0, self.theme.wf_label.gamma_multiply(0.5));
            // the text stands left of the station that a click takes, whose words are on the right, else right of the cursor, where no words begin so near;
            // `tone`: the trace that it leaves free too, that of the station, or the other one of the pair in RTTY
            let (mut left, mut tone) = (true, hz);
            if self.extra.rtty_enabled {
                // the pair as a click here would put it: thin lines at both tones, red when a tone would fall out of band
                let mark = hz.round();
                let shift = self.extra.rtty.shift_hz;
                let space = if reverse { mark - shift } else { mark + shift };
                tone = space;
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
                    [egui::pos2(at, rect.top()), egui::pos2(at, rect.bottom())],
                    cursor_stroke,
                );
                match self.click_target(hz) {
                    cw_engine::waterfall::ClickTarget::Snapped(to) => tone = to,
                    _ => left = word_at(pos).is_some(),
                }
                text = self.cursor_text(hz);
            }
            let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), colour);
            let w = galley.size().x;
            let trace = x_of(tone);
            left &= !crate::wf_letters_ui::left_of_trace(&words, tone, trace);
            let from = note_from(at, trace, left, w, (rect.left(), rect.right()));
            let top = if pos.y < rect.top() + CURSOR_TEXT_H + 2.0 {
                pos.y + CURSOR_TEXT_BELOW
            } else {
                rect.top()
            };
            let ground = egui::Rect::from_min_size(
                egui::pos2(from - 2.0, top),
                egui::vec2(w + 4.0, CURSOR_TEXT_H),
            );
            painter.rect_filled(ground, 0.0, backing);
            let y = ground.center().y - galley.size().y / 2.0;
            painter.galley(egui::pos2(from, y), galley, colour);
        }
        // the frequency axis
        let axis_top = rect.bottom();
        let (ticks, _) = self.axis_labels(ui.painter(), view, rect.width(), false);
        let n = ticks.len();
        for (i, (hz, label)) in ticks.into_iter().enumerate() {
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
        self.magnify_picture(&painter, resp, self.magnify_geo(pic, rect, false, view));
        self.paint_wf_note(&painter, rect, ui.ctx());
        self.wf_hover(resp, rect, sign, single);
        self.wf_interact(ui, resp, single, rect, frac_at);
    }

    /// The ticks of the frequency axis, `px` long, with their labels, and the width of the strip that they need beside the horizontal picture. In a
    /// zoomed view the radio's kHz have as many decimals as the step asks for, and the ticks stand so far apart that the texts do not meet.
    fn axis_labels(
        &self,
        painter: &egui::Painter,
        view: View,
        px: f32,
        horizontal: bool,
    ) -> (Vec<(f64, String)>, f32) {
        let px = f64::from(px);
        let mut gap = if horizontal { TICK_GAP_H } else { TICK_GAP_V };
        loop {
            let decimals = zoom::khz_decimals(view.tick_step(px, gap));
            let mut widest = 0.0f32;
            let ticks = view.ticks(px, gap).into_iter().map(|(hz, label)| {
                let Some(rf) = self.rig_axis_hz(hz) else {
                    return (hz, label);
                };
                if view.name().is_some() {
                    return (hz, crate::rig::khz_text(rf));
                }
                let text = crate::iq_file::local(&zoom::khz_fixed(rf, decimals));
                // (measured in zeros: the strip must not tremble with the digits while the view moves)
                let zeros = text.replace(|c: char| c.is_ascii_digit(), "0");
                let font = egui::FontId::proportional(11.0);
                let galley = painter.layout_no_wrap(zeros, font, egui::Color32::WHITE);
                widest = widest.max(galley.size().x);
                (hz, text)
            });
            let ticks = ticks.collect();
            // the first label begins at its tick and the last ends there; the others stand about theirs
            let need = f64::from(widest) * 1.5 + KHZ_GAP;
            if horizontal || widest == 0.0 || need <= gap {
                // (6 points of the strip are between a label and the picture)
                return (ticks, AXIS_W.max(widest.ceil() + 8.0));
            }
            gap = need;
        }
    }

    /// The meaning of the picture for "Magic selection" (T50.7): where it is, which part of it is seen, which way it runs and the time it holds.
    fn magnify_geo(
        &self,
        pic: egui::Rect,
        shown: egui::Rect,
        horizontal: bool,
        view: View,
    ) -> crate::magnify::Geo {
        crate::magnify::Geo {
            pic,
            shown,
            horizontal,
            view,
            head_s: self.seen_head_s(
                self.monitor
                    .as_ref()
                    .map_or(self.state.stream_time_s, |m| m.view().head_s),
            ),
            span_s: self.columns_across() as f64 * self.seen_history().column_s(),
        }
    }

    /// The horizontal view (T39.2): time runs to the right (the newest at the right edge of the picture), frequency runs
    /// down. The frequency axis is at the left and the seconds are under the picture; each open channel has its line at its tone and, at the
    /// right edge, its callsign (`CQ <call>` when it runs, else the caller's) when that is known.
    fn draw_horizontal(&mut self, ui: &mut egui::Ui, whole: egui::Rect, resp: &egui::Response) {
        let view = self.shown_view();
        let single = self.mode == ModeChoice::Single;
        let rtty = self.extra.rtty_enabled;
        let painter = ui.painter_at(whole);
        let markers = self.horizontal_markers();
        // the labels of this view take no clicks: those of the vertical one must not stay behind
        self.wf_label_hits.clear();
        // the labels for the screen reader: all of them, also those the strip leaves out (T66.11); none in RTTY, as on the page
        self.wf_reader_labels = if rtty {
            Vec::new()
        } else {
            markers
                .iter()
                .filter_map(|m| Some((m.hz, m.label.clone()?, m.channel)))
                .collect()
        };
        // the strip of the labels at the right edge has a fixed width while the labels are on (T39.39): the picture keeps its
        // width when a label appears or goes; the width is that of `LABEL_CHARS` characters of the label font
        let font = egui::FontId::monospace(12.0);
        let labels_on = self.wf_label_level() != LabelLevel::Off || self.extra.rtty_enabled;
        let char_w = ui
            .painter()
            .layout_no_wrap("0".repeat(LABEL_CHARS), font.clone(), egui::Color32::WHITE)
            .size()
            .x;
        let label_w = label_strip_width(labels_on, char_w, whole.width());
        let (_, strip) = picture_and_seconds(whole.height());
        let high = whole.height() - strip;
        let (ticks, axis_w) = self.axis_labels(ui.painter(), view, high, true);
        let pic = egui::Rect::from_min_max(
            egui::pos2(whole.left() + axis_w, whole.top()),
            egui::pos2(whole.right() - label_w, whole.bottom() - strip),
        );
        // the height of a frequency in the picture: the same linear map as the vertical view, along the height
        let y_of = |hz: f64| pic.top() + view.frac_of(hz) * pic.height();
        // the texture is the picture turned: its rows are the frequencies (lowest at the top), so the same crop applies
        let style = self.wf_style();
        let (a, b) = self.picture_part(view);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, a), egui::pos2(1.0, b));
        let frac = self.scroll_frac(ui);
        self.paint_picture(&painter, pic, uv, true, frac, &style);
        if style.crt {
            self.paint_crt(&painter, pic);
        }
        self.paint_range_dim(&painter, pic, true, view);
        let moved = self.state.past.is_some() && self.dial_moved().is_some();
        if single && !rtty && !moved && pic.height() > 0.0 {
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
            if self.capture_edge_seen(view, target) {
                painter.rect_filled(band, 0.0, egui::Color32::from_white_alpha(30));
            }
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
        let words = self.paint_letters(&painter, pic, view, frac, &style);
        // the labels at the right edge, on a dark backing, each beside its own tone (T39.32). The callsigns are placed
        // first, each within half a label's height of its tone; a frequency label is shown only where it fits at its own
        // tone. The labels that do not fit are left out and counted in "+N" in a free place of the strip.
        // (the station that is heard has only its arrow while it is outside the picture)
        let heard = self
            .heard_channel()
            .filter(|(_, hz)| !(0.0..=1.0).contains(&view.frac_of(*hz)))
            .map(|(ch, _)| ch);
        let outside = |m: &Marker| heard.is_some() && m.channel == heard;
        let arrow_label = markers
            .iter()
            .find(|m| outside(m))
            .and_then(|m| Some((m.label.clone()?, None)));
        let labelled: Vec<usize> = (0..markers.len())
            .filter(|&i| markers[i].label.is_some() && !outside(&markers[i]))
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
        // the chosen station is never left out: it takes the place of the labels that stand in its way
        if let Some(&i) = labelled.iter().find(|&&i| markers[i].fill.is_some()) {
            if !shown.iter().any(|s| s.0 == i) {
                let y = y_of(markers[i].hz);
                shown.retain(|(_, s)| (s - y).abs() >= LABEL_ROW_H - 1e-3);
                shown.push((i, y));
            }
        }
        let left_out = labelled.len() - shown.len();
        let (ink, backing) = self.label_colours(self.theme.wf_label);
        for &(i, y) in &shown {
            let Some(text) = &markers[i].label else {
                continue;
            };
            let (ink, backing) = self.filled_or(markers[i].fill);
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
            // the counter goes to the lowest row of the strip that no label takes, beside the seconds
            let text = format!("+{left_out}");
            let galley = painter.layout_no_wrap(text, font.clone(), ink);
            let free = (0..)
                .map(|k| whole.bottom() - LABEL_ROW_H / 2.0 - k as f32 * LABEL_ROW_H)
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
        if strip > 0.0 {
            self.paint_time_scale(&painter, pic);
        }
        let past = self.state.past.is_some();
        if self.extra.wf_edge_flash && !past {
            self.paint_edge_flashes(&painter, pic, true, view);
        }
        self.wf_view.arrow = self.paint_off_view_tuning(&painter, pic, true, view, arrow_label);
        let sign = resp.hover_pos().and_then(|p| self.wf_view.sign_at(p));
        if !past {
            self.paint_dx_places(&painter, &self.dx_places(pic, true, view));
        }
        self.paint_past_mark(ui, &painter, pic);
        // the position as a fraction of the whole picture (the arithmetic of the tuning); on a word it is the trace of its station (FUNC6.3)
        let frac_of = |p: egui::Pos2| {
            if let Some(hz) = crate::wf_letters_ui::word_at(&words, pic, p) {
                return hz_to_frac(hz);
            }
            let at = if pic.height() > 0.0 {
                ((p.y - pic.top()) / pic.height()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            view.image_frac(at)
        };
        // the cursor: a thin line across the picture and its frequency at the left inside it
        let free = |p: &egui::Pos2| pic.contains(*p) && sign.is_none();
        if let Some(pos) = resp.hover_pos().filter(free) {
            let hz = hover_freq(frac_of(pos));
            let y = y_of(hz);
            painter.line_segment(
                [egui::pos2(pic.left(), y), egui::pos2(pic.right(), y)],
                egui::Stroke::new(1.0, self.theme.wf_label.gamma_multiply(0.5)),
            );
            let text = if rtty {
                format!("M {:.0} Hz", hz.round())
            } else {
                self.cursor_text(hz)
            };
            // above the line, on a backing, because the letters of a station can stand there (FUNC6.3)
            let galley = painter.layout_no_wrap(text, font, ink);
            let y = (y - 11.0).max(pic.top() + 8.0);
            let ground = egui::Rect::from_min_size(
                egui::pos2(pic.left() + 2.0, y - 8.0),
                egui::vec2(galley.size().x + 4.0, 16.0),
            );
            painter.rect_filled(ground, 0.0, backing);
            let at = egui::pos2(pic.left() + 4.0, y - galley.size().y / 2.0);
            painter.galley(at, galley, ink);
        }
        // the frequency axis at the left: a tick, and a label where there is room for it
        let tones: Vec<(f64, f32)> = ticks
            .iter()
            .map(|&(hz, _)| (hz, y_of(hz) - pic.top()))
            .collect();
        let places = axis_label_places(&tones, whole.height());
        for ((hz, label), place) in ticks.into_iter().zip(places) {
            let y = y_of(hz);
            ui.painter().line_segment(
                [egui::pos2(pic.left() - 4.0, y), egui::pos2(pic.left(), y)],
                egui::Stroke::new(1.0, self.theme.text_dim),
            );
            let Some(at) = place else {
                continue;
            };
            ui.painter().text(
                egui::pos2(pic.left() - 6.0, pic.top() + at),
                egui::Align2::RIGHT_CENTER,
                label,
                egui::FontId::proportional(11.0),
                self.theme.text_dim,
            );
        }
        self.magnify_picture(&painter, resp, self.magnify_geo(pic, pic, true, view));
        self.paint_wf_note(&painter, pic, ui.ctx());
        self.wf_hover(resp, pic, sign, single);
        self.wf_interact(ui, resp, single, pic, frac_of);
    }

    /// The time scale of the horizontal view (T39.16) in the strip under the picture `pic`: a tick every step seconds back from the newest
    /// column, with its number of seconds at its left. The step is the finest that keeps the labels apart (UX38-3, `time_step_s`).
    /// A tick whose text would run past the left edge of the picture is left out.
    fn paint_time_scale(&self, painter: &egui::Painter, pic: egui::Rect) {
        // an axis as that of the frequency
        let (font, ink) = (egui::FontId::proportional(11.0), self.theme.text_dim);
        let column_s = self.seen_history().column_s();
        let across = self.columns_across();
        // the scale of a stopped picture counts from now too, as its mark does (FUNC8.5)
        let age = self.past_told_s().map_or(0, |a| a.round() as u32);
        let step = crate::waterfall::time_step_s(across, column_s, pic.width(), |secs| {
            painter
                .layout_no_wrap(format!("-{} s", secs + age), font.clone(), ink)
                .size()
                .x
        });
        for (secs, frac) in time_ticks(across, column_s, step) {
            let x = pic.right() - frac * pic.width();
            let galley = painter.layout_no_wrap(format!("-{} s", secs + age), font.clone(), ink);
            let at = egui::pos2(
                x - 3.0 - galley.size().x,
                pic.bottom() + (SECONDS_H - galley.size().y) / 2.0,
            );
            if at.x < pic.left() {
                continue;
            }
            painter.line_segment(
                [
                    egui::pos2(x, pic.bottom()),
                    egui::pos2(x, pic.bottom() + 6.0),
                ],
                egui::Stroke::new(1.0, ink),
            );
            painter.galley(at, galley, ink);
        }
    }

    /// The tones of the horizontal view: the RTTY pair (mark with its text, space as a thin line) or every open channel,
    /// with its callsign when it is known.
    fn horizontal_markers(&self) -> Vec<Marker> {
        if self.state.past.is_some() && self.dial_moved().is_some() {
            return Vec::new(); // the tuning of now has no place on a picture of a radio that was elsewhere
        }
        if self.extra.rtty_enabled {
            let mark = self.extra.rtty.mark_hz();
            return vec![
                Marker {
                    hz: mark,
                    colour: self.theme.error,
                    label: Some(format!("M {mark:.0} Hz")),
                    plain: false,
                    call: true,
                    channel: None,
                    fill: None,
                },
                Marker {
                    hz: self.extra.rtty.space_hz(),
                    colour: self.theme.wf_label,
                    label: Some("S".to_string()),
                    plain: true,
                    call: true,
                    channel: None,
                    fill: None,
                },
            ];
        }
        if self.state.past.is_some() {
            let line = |hz| Marker {
                hz,
                colour: self.theme.error,
                label: None,
                plain: false,
                call: false,
                channel: None,
                fill: None,
            };
            return self.past_target().map(line).into_iter().collect();
        }
        // the callsigns at the right edge are a setting (T39.22)
        let calls = if self.wf_label_level() != LabelLevel::Off {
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
                let label = (self.wf_label_level() != LabelLevel::Off).then(|| {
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
                    channel: Some(c.id),
                    fill: self.chosen_fill(c.id),
                }
            })
            .collect()
    }

    /// The tone to tune for a click at the fraction `frac` of the picture, Hz; `None` when it is out of the range of the tuning: in the dimmed part
    /// of the live picture, or a station of a stopped one that the radio does not hear now.
    fn click_tone(&self, frac: f32) -> Option<f64> {
        let seen = hover_freq(frac);
        let now = self.tone_now(seen)?;
        let fits = if now.to_bits() == seen.to_bits() {
            click_freq_in_range(frac).is_some()
        } else {
            !outside_tune_range(now)
        };
        fits.then_some(now)
    }

    /// The mouse on the picture, whatever its direction: a click tunes (or puts the RTTY mark), the wheel moves the tuning
    /// one step, the right button opens the menu. `picture` is where a click counts; `frac_of` gives a position, also beside
    /// the picture, as a fraction of the whole picture.
    fn wf_interact(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        single: bool,
        picture: egui::Rect,
        frac_of: impl Fn(egui::Pos2) -> f32,
    ) {
        self.zoom_gestures(ui, resp, picture);
        // a click, or a drag along time let go before it began
        let tap = self.wf_view.tap.take();
        let pressed = tap.or_else(|| resp.interact_pointer_pos().filter(|_| resp.clicked()));
        if let Some(sign) = pressed.and_then(|p| self.wf_view.sign_at(p)) {
            // back to the station of the sign; one of the queue is chosen too, as by its label in the picture; the tuning stays
            self.view_to(sign.hz);
            let queue = |ch: &u32| self.state.sap.queue().view().tag(*ch).is_some();
            if let Some(ch) = sign.channel.filter(queue) {
                self.choose_by_label(ch);
            }
        } else if let Some(pos) = pressed {
            if picture.contains(pos) {
                let frac = frac_of(pos);
                // a click on the label of a station of the queue chooses that station (M66, T66.4), the tuning stays
                let label_hit = self
                    .wf_label_hits
                    .iter()
                    .find(|(r, _)| r.contains(pos))
                    .map(|(_, ch)| *ch)
                    .filter(|ch| self.state.sap.queue().view().tag(*ch).is_some());
                if let Some(ch) = label_hit {
                    self.choose_by_label(ch);
                } else if self.extra.rtty_enabled {
                    // the mark tone to 1 Hz, as on the page
                    match self.tone_now(hover_freq(frac)) {
                        Some(hz) => self.listen_to(hz.round()),
                        None => self.note_cw_out_of_range(),
                    }
                } else if let Some(hz) = self.click_tone(frac) {
                    // a confirmed track near the click takes it (T39.67)
                    self.listen_to(self.click_target(hz).tune_hz());
                    self.click_keeps_view();
                } else {
                    // the dimmed part of the picture: the tuning stays and the status bar says so (T39.61)
                    self.note_cw_out_of_range();
                }
                // a click in a stopped picture tunes as always and goes back to the live one (FUNC8.5)
                self.back_live();
            }
        }
        if resp.hovered() && single {
            let horizontal = self.wf_horizontal();
            // one wheel event is one notch: one step, whatever its size
            let notches: Vec<(f32, bool)> = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel {
                            delta, modifiers, ..
                        } if !crate::wf_zoom::is_view_wheel(*delta, *modifiers, !horizontal) => {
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
                self.step_freq_to(wheel_to_freq_by(self.freq_hz, d, step));
            }
        }
        let mut menu = egui::Popup::context_menu(resp);
        if resp.secondary_clicked() {
            // the tone under the pointer, also on the scale and on the labels beside the picture; the seconds under the horizontal picture have
            // none, so no menu opens there (as on the page)
            let seconds = |p: &egui::Pos2| self.wf_horizontal() && p.y > picture.bottom();
            let at = resp.interact_pointer_pos().filter(|p| !seconds(p));
            self.menu_freq = at.map(|p| hover_freq(frac_of(p)));
            menu = menu.open_memory(Some(egui::SetOpenCommand::Bool(at.is_some())));
        }
        let menu_hz = self.menu_freq.unwrap_or(self.freq_hz);
        let mut listen = false;
        let mut copy = false;
        let mut tune_radio = false;
        let mut tune_sdr = false;
        let mut magnify = false;
        let sdr_source = self.sdr.is_some() && self.extra.sdr.mode == crate::sdr::MODE_RECEIVER;
        // a typed frequency is no radio to tune: the click then moves the dial of the SDR
        let sdr_follows = self.sdr_follows() && self.rig_connected();
        let radio_source = matches!(self.extra.rig_source.as_str(), "rigctld" | "flrig" | "n1mm");
        menu.show(|ui| {
            if ui.button(txt().menu_listen).clicked() {
                listen = true;
                ui.close();
            }
            if ui.button(txt().menu_copy_freq).clicked() {
                copy = true;
                ui.close();
            }
            if ui.button(txt().menu_zoom_here).clicked() {
                self.set_view(View::around(menu_hz, zoom::HERE_HZ));
                ui.close();
            }
            // "A place for CQ" (FUNC4.3): the same as the Q key, and the way there in a narrow window
            if self.cq_area()
                && ui
                    .button(txt().cq_title)
                    .on_hover_text(txt().cq_tip)
                    .clicked()
            {
                self.cq_toggle();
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
        // on a stopped picture the tone of the menu is the one that the station has now (FUNC8.5), and each of these brings the live picture back,
        // unless the rules of the tuning refuse
        let heard_now = self.tone_now(menu_hz);
        if tune_radio && self.rig_tune_here(heard_now.unwrap_or(menu_hz).round()) {
            self.back_live();
        }
        if tune_sdr && self.sdr_tune_here(heard_now.unwrap_or(menu_hz).round()) {
            self.back_live();
        }
        if listen {
            match heard_now {
                Some(hz) => {
                    self.listen_to((hz / 5.0).round() * 5.0);
                    self.click_keeps_view();
                }
                None => self.note_cw_out_of_range(),
            }
            self.back_live();
        }
        if copy {
            ui.ctx().copy_text(format!("{menu_hz:.0}"));
        }
    }

    /// Whether the input is overloaded now (a signal is being read and the overload light is still on).
    pub(crate) fn overload_now(&self) -> bool {
        // (the last level of a receiver that brings nothing is old; with the level held a peak of the sound tells nothing of the input)
        self.link_lost().is_none()
            && (!self.level_held()
                && overload_active(
                    self.worker.is_some(),
                    self.state.stream_time_s,
                    self.state.overload_until_s,
                )
                || self.sdr.as_ref().is_some_and(|r| r.status.overload))
    }

    /// The level meter of the top bar: four segments, the value, and the overload warning.
    pub(crate) fn level_meter(&self, ui: &mut egui::Ui) {
        // (the last level of a receiver that brings nothing is old)
        let running =
            self.worker.is_some() && self.state.stream_time_s > 0.0 && self.link_lost().is_none();
        let peak = if running { self.peak_now() } else { -120.0 };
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
        // (in a narrow window the meter stands at the right edge: the word goes to the left from there, T67.51)
        let last_x = ui.ctx().content_rect().right() - galley.size().x - 6.0;
        let at = egui::pos2(left_top.x.min(last_x), left_top.y + 4.0);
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

    /// T67.50c, c4: one order of the words in both editions (the page: `tools/web/test-chosen-channel.mjs`).
    #[test]
    fn the_mark_of_the_queue_stands_first_then_the_role_and_the_callsign() {
        let label = |tag, dx, role| {
            super::station_label(super::LabelLevel::Full, tag, dx, role, "DL1ABC", Some(6))
        };
        assert_eq!(label(Some("1"), false, Some("CQ")), "[1] CQ DL1ABC 6s");
        assert_eq!(label(Some("P"), true, None), "[P] DX DL1ABC 6s");
        assert_eq!(label(None, false, Some("CQ")), "CQ DL1ABC 6s");
        assert_eq!(label(Some("2"), false, None), "[2] DL1ABC 6s");
    }

    /// T39.67: the click snaps to a confirmed track within 30 Hz and a station beyond the capture range is named
    /// (the same rows and capture on the page give the same answers: `tools/web/test-snap.mjs`).
    #[test]
    fn a_click_snaps_to_a_confirmed_track_and_a_far_station_is_named() {
        use cw_engine::waterfall::ClickTarget;
        use cw_engine::EngineEvent;
        let dir = cw_testkit::temp_dir().join(format!("cw-app-snap-{}", std::process::id()));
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
                sound: Vec::new(),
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
        let far = app.cursor_text(900.0);
        assert!(far.starts_with("900 Hz - ") && far.contains("705"), "{far}");
        assert_eq!(app.cursor_text(790.0), "790 Hz");
        assert!(app.cursor_text(3900.0).ends_with(txt().wf_out_of_range));
        // many signals: there is no capture range, so nothing is out of reach
        app.mode = ModeChoice::Multi;
        assert_eq!(app.click_target(900.0), ClickTarget::Plain(900.0));
        assert_eq!(app.click_target(725.0), ClickTarget::Snapped(705.0));
        assert_eq!(app.cursor_text(725.0), "725 → 705 Hz");
        assert_eq!(app.cursor_text(706.0), "706 Hz");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_tuning_outside_the_narrow_views_gets_an_arrow_note_and_none_inside() {
        // the narrow view (300-1200 Hz) and the wide one (200-2000 Hz)
        assert_eq!(
            off_view_text(View::span("cw"), 2500.0, false).as_deref(),
            Some("→ 2500 Hz")
        );
        assert_eq!(
            off_view_text(View::span("cw"), 250.0, false).as_deref(),
            Some("← 250 Hz")
        );
        assert_eq!(
            off_view_text(View::span("cw"), 2500.0, true).as_deref(),
            Some("↓ 2500 Hz")
        );
        assert_eq!(
            off_view_text(View::span("cw"), 250.0, true).as_deref(),
            Some("↑ 250 Hz")
        );
        assert_eq!(off_view_text(View::span("cw"), 800.0, false), None);
        assert_eq!(off_view_text(View::span("wide"), 1900.0, false), None);
        assert_eq!(
            off_view_text(View::span("wide"), 2100.0, false).as_deref(),
            Some("→ 2100 Hz")
        );
        // the whole band shows every tone of the range
        for hz in [200.0, 600.0, 3500.0] {
            assert_eq!(off_view_text(View::span("full"), hz, false), None, "{hz}");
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
        assert!(
            !app.radar_reveal,
            "an action that is not done moves no list"
        );
    }

    /// The buttons and keys of the queue that choose a station ask for its line in the list of the Radar; a click on a line (`Select`) and
    /// "Listen" leave the list where it is.
    #[test]
    fn an_action_that_chooses_a_station_brings_its_line_into_view() {
        use cw_lang::sap::ActionKind;
        let mut app = rtty_app("sap-reveal");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        let rows: Vec<cw_lang::radar::RadarRow> = (1..=4)
            .map(|i| cw_lang::radar::RadarRow {
                channel: i,
                mode: cw_lang::radar::RadarMode::Cw,
                freq_hz: 500.0 + 100.0 * f64::from(i),
                call: Some(cw_lang::radar::RadarCall {
                    text: format!("DL{i}ABC"),
                    uncertain: false,
                    in_book: true,
                }),
                first_call: false,
                last_read_s: Some(9.0),
                age_s: Some(1.0),
                freshness: cw_lang::radar::Freshness::Live,
                closed_for_s: None,
                wpm: Some(24.0),
                last_wpm: None,
                baud: None,
                shift_hz: None,
                snr_db: Some(15.0),
                doubt: None,
                tail: "CQ TEST".into(),
                // a station that has just called CQ is a proposal of the queue
                phase: Some(cw_lang::radar::RadarPhase {
                    kind: cw_lang::radar::PhaseKind::Cq,
                    source: cw_lang::radar::PhaseSource::Words,
                    t_end: 9.0,
                    ongoing: false,
                    quote: "CQ TEST".into(),
                }),
                cq_count: 1,
                events: Vec::new(),
            })
            .collect();
        app.state.sap.update(10.0, 0, &rows);
        assert_eq!(app.state.sap.queue().view().slots.len(), 3);
        for (kind, asks) in [
            (ActionKind::Next, true),
            (ActionKind::Back, true),
            (ActionKind::Next, true),
            (ActionKind::Skip, true),
            (ActionKind::Listen, false),
            (ActionKind::TogglePin, true),
            // a pinned station is not left out: nothing is done
            (ActionKind::Skip, false),
        ] {
            app.radar_reveal = false;
            app.sap_act(kind, None, 0);
            assert_eq!(app.radar_reveal, asks, "{kind:?}");
        }
        app.radar_reveal = false;
        let at = app.state.sap.queue().view().slots[0];
        app.sap_act(ActionKind::Select, Some(at), 0);
        assert_eq!(app.state.sap.queue().view().selected, Some(at));
        assert!(!app.radar_reveal, "a click on a line");
        // a click on the label of the choice, while the card shows a station outside the queue, brings the choice back
        app.radar_focus = (Some(4), Some(at));
        app.choose_by_label(at);
        assert_eq!(app.state.sap.queue().view().selected, Some(at));
        assert_eq!(app.radar_focus, (None, None));
        assert!(app.radar_reveal, "a click on a label");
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
        // the text of the other view is read from its newest row, whatever was scrolled to there before
        let taken = |app: &mut CwApp| std::mem::take(&mut app.transcript.jump);
        assert!(taken(&mut app));
        app.listen_to(2400.0);
        assert!(!taken(&mut app), "the same view: the reader stays");
        app.toggle_one_many();
        app.transcript.jump = false;
        app.toggle_one_many();
        assert!(taken(&mut app));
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

    #[test]
    fn a_listening_place_points_at_the_axis_and_over_the_edge_when_it_is_outside() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(200.0, 100.0));
        let down = place_triangle(rect, false, 0.5, false).unwrap();
        assert_eq!(
            down[0],
            egui::pos2(110.0, 120.0),
            "the axis is under the picture"
        );
        assert!(down[1].y < 120.0 && down[1].x < 110.0 && down[2].x > 110.0);
        let left = place_triangle(rect, true, 0.5, false).unwrap();
        assert_eq!(left[0], egui::pos2(10.0, 70.0), "the axis is at the left");
        let beyond = place_triangle(rect, false, 1.4, true).unwrap();
        assert_eq!(beyond[0].x, 210.0);
        assert!(beyond.iter().all(|p| rect.contains(*p)));
        assert!(place_triangle(rect, true, -0.2, true).unwrap()[0].y == 20.0);
        assert!(
            place_triangle(rect, false, 1.4, false).is_none(),
            "an older one"
        );
    }

    /// A frame is drawn headlessly with a channel marker: the label stands clear of the line (the
    /// gap the page uses) on a backing, at the axis (FUNC6.4), and the backing does not cover the line.
    #[test]
    fn the_panel_draws_a_marker_with_its_label_clear_of_the_line() {
        use cw_engine::EngineEvent;
        assert!(
            (LABEL_GAP - 5.0).abs() < 1e-6,
            "as LABEL_GAP of web/waterfall.js"
        );
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-label-{}", std::process::id()));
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
        let mut axis_y = 0.0;
        let mut backing = None;
        for clipped in &out.shapes {
            match &clipped.shape {
                // the marker line: 1.5 points wide, vertical
                egui::Shape::LineSegment { points, stroke }
                    if (stroke.width - 1.5).abs() < 1e-6 && points[0].x == points[1].x =>
                {
                    line_x = Some(points[0].x);
                    axis_y = points[1].y;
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
        assert!((rect.max.y - axis_y).abs() < 0.01 && (rect.height() - LABEL_FLOOR_H).abs() < 0.01);
    }

    /// The labels of the vertical view in a frame, from the left: the text and its backing.
    fn labels(shapes: &[egui::Shape], ground: egui::Color32) -> Vec<(String, egui::Rect)> {
        let grounds: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == ground => Some(r.rect),
                _ => None,
            })
            .collect();
        let mut out: Vec<(String, egui::Rect)> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) => {
                    let middle = t.pos + 0.5 * t.galley.size();
                    let ground = grounds.iter().find(|g| g.contains(middle))?;
                    Some((t.galley.text().to_string(), *ground))
                }
                _ => None,
            })
            .collect();
        out.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
        out
    }

    /// FUNC6.4: the labels of the vertical view stand at the axis, on floors counted from it, in RTTY and without the letters too; on a low picture there are
    /// fewer floors, so that no label touches the newest rows and the flash on them.
    #[test]
    fn the_labels_stand_at_the_axis_and_leave_the_newest_rows_free() {
        let mut app = rtty_app("axis");
        let ground = egui::Color32::from_black_alpha(150);
        let axis = |shapes: &[egui::Shape]| {
            let ends = shapes.iter().filter_map(|s| match s {
                egui::Shape::LineSegment { points, .. } if points[0].x == points[1].x => {
                    Some(points[1].y)
                }
                _ => None,
            });
            ends.fold(0.0, f32::max) - 4.0 // the ticks of the axis go 4 points down
        };
        for letters in [true, false] {
            app.extra.wf_letters = letters;
            let drawn = shapes(&mut app, None);
            let marks = labels(&drawn, ground);
            assert_eq!(marks.len(), 2, "the mark and the space: {marks:?}");
            for (text, at) in marks {
                assert!((at.bottom() - axis(&drawn)).abs() < 0.01, "{text}: {at:?}");
            }
        }
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        for channel in 0..6 {
            app.state.apply(cw_engine::EngineEvent::ChannelOpened {
                channel,
                freq_hz: 700.0 + 6.0 * f64::from(channel),
                time_s: 0.0,
            });
        }
        for (panel_h, floors) in [(300.0, 3), (80.0, 3), (73.0, 2), (56.0, 1), (40.0, 1)] {
            let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, panel_h));
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let input = egui::RawInput {
                screen_rect: Some(whole),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let at = ui.allocate_rect(whole, egui::Sense::click_and_drag());
                app.draw_vertical(ui, whole, &at);
            });
            out.textures_delta.clear();
            let drawn: Vec<egui::Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
            let (pic_h, _) = picture_and_axis(panel_h);
            let got = labels(&drawn, ground);
            let hidden = 6 - floors;
            assert!(
                got.iter().any(|l| l.0 == format!("+{hidden}")),
                "{panel_h}: {got:?}"
            );
            let stations: Vec<_> = got.iter().filter(|l| l.0.ends_with(" Hz")).collect();
            assert_eq!(stations.len(), floors, "{panel_h}: {got:?}");
            for (k, (text, at)) in stations.iter().enumerate() {
                let bottom = pic_h - k as f32 * LABEL_FLOOR_H;
                assert!(
                    (at.bottom() - bottom).abs() < 0.01,
                    "{panel_h}: {text}: {at:?}"
                );
                let free = FLASH_V_TOP + FLASH_V.y;
                assert!(at.top() >= free || floors == 1, "{panel_h}: {text}: {at:?}");
            }
        }
    }

    /// The triangle of a listening place stays at the axis: a label that it would touch stands a floor higher, and the lines of words leave both alone.
    #[test]
    fn a_listening_place_lifts_the_label_it_would_touch() {
        let mut app = rtty_app("place-label");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Single;
        app.extra.workspace = "dx".into();
        app.extra.dx_listen = true;
        app.model = Some("the neural decoder".into());
        assert!(app.pileup_wanted() && app.pileup_possible());
        app.freq_hz = 800.0;
        app.state.apply(cw_engine::EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 800.0,
            time_s: 0.0,
        });
        let ground = egui::Color32::from_black_alpha(150);
        let label = |app: &mut CwApp| {
            let drawn = shapes(app, None);
            let triangles: Vec<egui::Rect> = drawn
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Path(p) if p.points.len() == 3 => {
                        Some(egui::Rect::from_points(&p.points))
                    }
                    _ => None,
                })
                .collect();
            let of = labels(&drawn, ground);
            assert_eq!(of.len(), 1, "{of:?}");
            (of[0].1, triangles)
        };
        let (alone, none) = label(&mut app);
        assert!(none.is_empty());
        // the DX station answers one that called 120 Hz up: under the label
        let word = cw_lang::wordfeed::Word {
            text: "SP9XYZ".into(),
            t_start: 1.0,
            t_end: 2.0,
            min_conf: 0.9,
            masked: "SP9XYZ".into(),
            prosign: false,
        };
        app.state.dx_listen.heard(&word, 120.0);
        let answer = cw_lang::dxwatch::DxWorked {
            call: "SP9XYZ".into(),
            t: 4.0,
            t_start: 4.0,
            partial: false,
        };
        app.state.dx_listen.update(&[answer], true, 15.0);
        app.state.stream_time_s = 15.0;
        let (lifted, places) = label(&mut app);
        assert_eq!(places.len(), 1);
        let under = alone.left() < places[0].right() && places[0].left() < alone.right();
        assert!(under, "{alone:?} {places:?}");
        assert!(
            (alone.top() - lifted.bottom()).abs() < 0.01,
            "{alone:?} {lifted:?}"
        );
        assert!(
            (places[0].bottom() - alone.bottom()).abs() < 0.01,
            "at the axis"
        );
        assert!(!lifted.intersects(places[0]));
    }

    /// The text at the cursor of the vertical view stands at the top of the picture on a backing; a pointer at the top has it 20 points below, so that it
    /// covers neither the word there nor the arrow of the mouse. Where there is no station it is on the right of the line, always inside the picture.
    #[test]
    fn the_text_at_the_cursor_stands_at_the_top_and_below_a_pointer_there() {
        let mut app = rtty_app("cursor-text");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        let ground = egui::Color32::from_black_alpha(150);
        for (at, top) in [
            (egui::pos2(300.0, 150.0), 0.0),
            (egui::pos2(300.0, 18.0), 0.0),
            (egui::pos2(300.0, 17.0), 37.0),
            (egui::pos2(700.0, 2.0), 22.0),
            (egui::pos2(880.0, 150.0), 0.0),
        ] {
            let drawn = shapes(&mut app, Some(at));
            let of = labels(&drawn, ground);
            let text: Vec<_> = of.iter().filter(|l| l.0.contains(" Hz")).collect();
            assert_eq!(text.len(), 1, "{at:?}: {of:?}");
            let place = text[0].1;
            assert!((place.top() - top).abs() < 0.01, "{at:?}: {place:?}");
            assert!((place.height() - CURSOR_TEXT_H).abs() < 0.01);
            assert!(!place.contains(at), "{at:?}: {place:?}");
            assert_eq!(place.left() > at.x, at.x < 800.0, "{at:?}: {place:?}");
            assert!(place.right() <= 900.0, "{at:?}: {place:?}");
        }
    }

    /// The selection of a part of the picture (T50.7) while a banner covers the top: the times are those of the moved picture.
    #[test]
    fn a_selection_under_a_banner_has_the_times_of_the_moved_picture() {
        let app = rtty_app("banner-select");
        let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 100.0));
        let moved = whole.translate(egui::vec2(0.0, 34.0));
        let shown = moved.with_max_y(100.0);
        let geo = |pic, shown| app.magnify_geo(pic, shown, false, View::span("full"));
        let (plain, under) = (geo(whole, whole), geo(moved, shown));
        for y in [0.0, 40.0, 60.0] {
            let (a, _) = plain.to_tf(egui::pos2(450.0, y));
            let (b, _) = under.to_tf(egui::pos2(450.0, y + 34.0));
            assert!((a - b).abs() < 1e-6, "{y}: {a} {b}");
        }
        assert!((plain.span_s - under.span_s).abs() < 1e-9);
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-wide-{}", std::process::id()));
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-short-{}", std::process::id()));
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

    /// FUNC6.3: the seconds have their own strip under the horizontal picture, unless the view is too low to give it away.
    #[test]
    fn the_seconds_have_their_own_strip_under_the_picture() {
        for (h, strip) in [
            (400.0_f32, SECONDS_H),
            (124.0, SECONDS_H),
            (SECONDS_FROM, SECONDS_H),
            (SECONDS_FROM - 0.1, 0.0),
            (34.0, 0.0),
            (0.0, 0.0),
        ] {
            let (pic, got) = picture_and_seconds(h);
            assert!((got - strip).abs() < 1e-6 && (pic + got - h).abs() < 1e-3);
            assert!(pic >= 0.0, "{pic} at {h}");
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-flash-{}", std::process::id()));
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
                .push_row(&spectrum_row(700.0, -80.0, 0.0), 0.0);
        }
        // the key goes down: the tone is 40 dB over the noise in the newest rows
        for _ in 0..5 {
            app.state
                .waterfall
                .push_row(&spectrum_row(700.0, -80.0, 40.0), 0.0);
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
            cw_testkit::temp_dir().join(format!("cw-app-wf-flash-tuned-{}", std::process::id()));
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
                .push_row(&spectrum_row(700.0, -80.0, 0.0), 0.0);
        }
        for _ in 0..5 {
            app.state
                .waterfall
                .push_row(&spectrum_row(700.0, -80.0, 40.0), 0.0);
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-{name}-{}", std::process::id()));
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

    /// The light look has a light picture, so its labels are dark on light; at night the picture is amber, and so is their ground (as `plateLook`
    /// of the page).
    #[test]
    fn the_labels_are_dark_on_light_in_the_light_look() {
        let mut app = rtty_app("label-paper");
        app.extra.wf_look = "paper".into();
        for (theme, ink, ground) in [
            (
                "dark",
                egui::Color32::from_rgb(0x12, 0x23, 0x4a),
                egui::Color32::from_white_alpha(224),
            ),
            (
                "night",
                egui::Color32::from_rgb(0x1c, 0x10, 0x06),
                egui::Color32::from_rgba_unmultiplied(0xd0, 0x8c, 0x50, 224),
            ),
        ] {
            app.extra.theme = theme.into();
            assert_eq!(app.label_colours(app.theme.wf_label), (ink, ground));
            let sh = shapes(&mut app, None);
            assert_eq!(text_colours(&sh, "M 2125"), vec![ink], "{theme}");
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-horiz-{}", std::process::id()));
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
        // the picture is the panel without its bar (T39.25) and the seconds (FUNC6.3)
        let want = (300.0 - BAR_H - SECONDS_H) * crate::waterfall::hz_to_span_frac("full", 800.0);
        assert!(
            ys.iter().any(|y| (y - want).abs() < 1.0),
            "tone marks at {ys:?}, want about {want}"
        );
    }

    /// FUNC6.3: in the Contest area two stations 129 Hz apart both have their labels beside the picture, one under the other, though the seconds took a
    /// strip of it.
    #[test]
    fn two_close_stations_keep_their_labels_beside_the_lower_picture() {
        let mut app = rtty_app("wf-close-labels");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        app.extra.wf_orient = "horizontal".into();
        app.extra.wf_span = "cw".into();
        for (channel, freq_hz) in [(0, 1000.0), (1, 1129.0)] {
            app.state.apply(cw_engine::EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s: 0.0,
            });
        }
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let size = egui::vec2(900.0, 150.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
        out.textures_delta.clear();
        let label = |text: &str| {
            let mut found = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            });
            found.next()
        };
        let (Some(upper), Some(lower)) = (label("1000 Hz"), label("1129 Hz")) else {
            panic!("a label is missing");
        };
        assert!(upper.bottom() <= lower.top(), "{upper:?} {lower:?}");
    }

    /// T66.11: the labels of the waterfall are a list for the screen reader, named, in the order of pitch, in both views; the
    /// list is empty in RTTY (as `#wf-labels-sr` of the page).
    #[test]
    fn t6611_the_labels_of_the_waterfall_are_a_list_for_the_reader() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-sr-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(
            crate::settings::Settings::default(),
            dir.join("settings.json"),
        );
        for (channel, freq_hz) in [(0, 800.0), (1, 600.0)] {
            app.state.apply(cw_engine::EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s: 0.0,
            });
        }
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        ctx.enable_accesskit();
        let items = |app: &mut CwApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 300.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
            out.textures_delta.clear();
            let tree = out
                .platform_output
                .accesskit_update
                .expect("the tree for the reader");
            let node = |id: &egui::accesskit::NodeId| {
                tree.nodes.iter().find(|(n, _)| n == id).map(|(_, n)| n)
            };
            let list = tree
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.role() == egui::Role::List && n.label() == Some(txt().wf_labels_sr)
                })
                .map(|(_, n)| n)
                .expect("the named list");
            // the items, under the list or under the frame of its scope (a container without a name, which readers pass over)
            let mut got = Vec::new();
            let mut todo: Vec<egui::accesskit::NodeId> =
                list.children().iter().rev().copied().collect();
            while let Some(id) = todo.pop() {
                let Some(n) = node(&id) else { continue };
                match n.label() {
                    Some(l) => got.push(l.to_string()),
                    None => todo.extend(n.children().iter().rev()),
                }
            }
            got
        };
        for orient in ["vertical", "horizontal"] {
            app.extra.wf_orient = orient.into();
            let got = items(&mut app);
            assert_eq!(got.len(), 2, "{orient}: {got:?}");
            assert!(
                got[0].contains("600") && got[1].contains("800"),
                "{orient}: in the order of pitch: {got:?}"
            );
        }
        // the Radar's row begins anew with a step of the tuning: its `?` does not come back to a callsign that the card is sure of (T39.36)
        app.extra.wf_orient = "vertical".into();
        app.wf_stations.push(WfStation {
            channel: 1,
            call: Some("SP5QTH?".into()),
            ..WfStation::default()
        });
        let signs = cw_core::token::encode("TU SP5QTH TEST").expect("a text");
        for (t0, want) in [(1.0, "SP5QTH?"), (3.0, "SP5QTH")] {
            let space = std::iter::once(cw_core::token::SPACE);
            for (i, token) in signs.iter().copied().chain(space).enumerate() {
                let ch = cw_core::decoder::DecodedChar::new(token, t0 + 0.1 * i as f64, 0.9);
                app.apply_event(cw_engine::EngineEvent::Char { channel: 1, ch });
            }
            assert_eq!(items(&mut app)[0], want);
        }
        // the level "off": the waterfall writes no label, so the list is empty in both views, as on the page (review T66.12)
        app.extra.wf_label_level = "off".into();
        for orient in ["vertical", "horizontal"] {
            app.extra.wf_orient = orient.into();
            let got = items(&mut app);
            assert!(got.is_empty(), "{orient} at off: {got:?}");
        }
        app.extra.wf_label_level = String::new();
        app.extra.rtty_enabled = true;
        assert!(items(&mut app).is_empty(), "no list items in RTTY");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The labels of the frequency axis of the horizontal view (as `pickAxisLabels` and `drawHorizontal` of the page): those at the ends stand whole
    /// inside the picture, the thousands go before the others, and a label without room is left out.
    #[test]
    fn the_labels_of_the_frequency_axis_stand_whole_and_apart() {
        let ticks = |h: f32| -> Vec<(f64, f32)> {
            (0..10)
                .map(|k| (300.0 + 100.0 * f64::from(k), h * k as f32 / 9.0))
                .collect()
        };
        // a view as high as its picture: every label, the first and the last one moved inside
        let high = axis_label_places(&ticks(270.0), 270.0);
        assert_eq!((high[0], high[9]), (Some(5.5), Some(264.5)));
        assert_eq!(high[4], Some(120.0));
        assert!(high.iter().all(Option::is_some));
        // 10 points between two ticks, a label is 11 high: every second one, and 1000 Hz (the eighth) before its neighbours
        let low = axis_label_places(&ticks(90.0), 90.0);
        let shown: Vec<usize> = (0..10).filter(|&i| low[i].is_some()).collect();
        assert_eq!(shown, [0, 2, 4, 7, 9]);
        let at: Vec<f32> = low.iter().flatten().copied().collect();
        assert!(at.windows(2).all(|w| w[1] - w[0] >= 11.0 - 1e-3), "{at:?}");
        // the seconds under the picture leave the last label at its tick
        let under = axis_label_places(&ticks(257.0), 270.0);
        assert_eq!((under[0], under[9]), (Some(5.5), Some(257.0)));
        // a view lower than two labels, and no ticks at all
        assert_eq!(axis_label_places(&ticks(8.0)[..1], 8.0), [Some(5.5)]);
        assert!(axis_label_places(&[], 100.0).is_empty());
    }

    /// FUNC6.3: the ridge look draws only the newest columns, so its picture is shorter in time: the scale of the seconds and the magnifier follow it.
    #[test]
    fn the_seconds_follow_the_columns_that_the_look_shows() {
        let mut app = rtty_app("wf-ridge-scale");
        app.extra.rtty_enabled = false;
        app.extra.wf_orient = "horizontal".into();
        app.state.waterfall.set_rows_per_s(8);
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let size = egui::vec2(900.0, 300.0);
        // the oldest second written on the picture
        let seconds = |app: &mut CwApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
            out.textures_delta.clear();
            let mut found = 0;
            for clipped in &out.shapes {
                if let egui::Shape::Text(t) = &clipped.shape {
                    let text = t.galley.text();
                    let secs = text.strip_prefix('-').and_then(|x| x.strip_suffix(" s"));
                    if let Some(secs) = secs.and_then(|x| x.parse::<u32>().ok()) {
                        // in the strip under the picture, not on the trace of the lowest station
                        let (_, strip) = picture_and_seconds(size.y - BAR_H);
                        let under = egui::Rangef::new(size.y - BAR_H - strip, size.y - BAR_H);
                        let middle = t.pos.y + t.galley.size().y / 2.0;
                        assert!((middle - under.center()).abs() < 1.0, "{middle}: {under:?}");
                        assert!(t.galley.size().y <= strip + 1.0, "{:?}", t.galley.size());
                        found = found.max(secs);
                    }
                }
            }
            found
        };
        let oldest = seconds(&mut app);
        assert!(
            (20..=32).contains(&oldest),
            "256 columns are 32 s: {oldest}"
        );
        assert_eq!(app.columns_across(), 256);
        let pic = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let magnified = |app: &CwApp| app.magnify_geo(pic, pic, true, View::span("cw")).span_s;
        assert!((magnified(&app) - 32.0).abs() < 1e-9);
        app.extra.wf_look = "ridges".into();
        let oldest = seconds(&mut app);
        assert!((3..=5).contains(&oldest), "42 columns are 5.25 s: {oldest}");
        assert_eq!(app.columns_across(), 42);
        assert!((magnified(&app) - 5.25).abs() < 1e-9);
    }

    /// The label of the station the Radar card shows is filled with the colour of its group, in both views, and is drawn also among stations that
    /// leave it no room; a station outside the queue that was clicked is shown until the choice of the queue changes.
    #[test]
    fn the_label_of_the_chosen_station_is_filled_and_never_left_out() {
        use cw_lang::sap::Group;
        let mut app = rtty_app("wf-chosen");
        app.extra.rtty_enabled = false;
        app.mode = ModeChoice::Multi;
        for channel in 1..=14 {
            app.state.apply(cw_engine::EngineEvent::ChannelOpened {
                channel,
                freq_hz: 700.0 + 4.0 * f64::from(channel),
                time_s: 0.0,
            });
            app.wf_stations.push(WfStation {
                channel,
                call: Some(format!("DL{channel}ABC")),
                group: (channel != 13).then_some(Group::Watch),
                ..WfStation::default()
            });
        }
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let filled = |app: &mut CwApp, colour: egui::Color32| {
            let size = egui::vec2(900.0, 300.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| app.waterfall_panel(ui));
            out.textures_delta.clear();
            let ground: Vec<egui::Rect> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Rect(r) if r.fill == colour => Some(r.rect),
                    _ => None,
                })
                .collect();
            let ink = app.theme.bg_window;
            let texts = out.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t)
                    if t.fallback_color == ink
                        && ground.iter().any(|g| g.expand(1.0).contains(t.pos)) =>
                {
                    Some(t.galley.text().to_string())
                }
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        let (watch, outside) = (
            app.theme.group_color(Group::Watch),
            app.theme.outside_color(),
        );
        for orient in ["vertical", "horizontal"] {
            app.extra.wf_orient = orient.into();
            app.radar_focus = (None, None);
            assert!(filled(&mut app, watch).is_empty(), "{orient}: no choice");
            for (channel, colour) in [(1, watch), (9, watch), (12, watch), (13, outside)] {
                app.radar_focus = (Some(channel), None);
                let got = filled(&mut app, colour);
                // the horizontal view writes the pitch where the exchange card names no callsign
                let want = match orient {
                    "vertical" => format!("DL{channel}ABC"),
                    _ => format!("{} Hz", 700 + 4 * channel),
                };
                assert!(
                    got.len() == 1 && got[0].contains(&want),
                    "{orient}: {want}: {got:?}"
                );
            }
            if orient == "vertical" {
                // a choice that has a place moves no label
                let hits = |app: &mut CwApp, channel| {
                    app.radar_focus = (Some(channel), None);
                    filled(app, watch);
                    app.wf_label_hits.clone()
                };
                let (one, two) = (hits(&mut app, 1), hits(&mut app, 2));
                assert!(
                    one.iter().any(|h| h.1 == 2) && one == two,
                    "{one:?} {two:?}"
                );
            }
            // clicked under another choice of the queue: not shown any more
            app.radar_focus = (Some(9), Some(4));
            assert!(filled(&mut app, watch).is_empty(), "{orient}: an old click");
        }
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-dock-{}", std::process::id()));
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-panel-{}", std::process::id()));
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
        let dir = cw_testkit::temp_dir().join(format!("cw-app-wf-esc-{}", std::process::id()));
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

    /// UX38b-2: the vertical flash does not cover the label of its tone: it stands on the newest rows, the label at the axis (FUNC6.4), also on the lowest
    /// picture.
    #[test]
    fn the_vertical_flash_does_not_cover_the_label_of_its_tone() {
        let mut app = rtty_app("flash-label");
        app.extra.rtty_enabled = false;
        app.extra.wf_edge_flash = true;
        app.mode = ModeChoice::Multi;
        app.state.apply(cw_engine::EngineEvent::ChannelOpened {
            channel: 0,
            freq_hz: 700.0,
            time_s: 0.0,
        });
        for level in [0.0, 40.0] {
            for _ in 0..20 {
                let row = spectrum_row(700.0, -80.0, level);
                app.state.waterfall.push_row(&row, 0.0);
            }
        }
        for panel_h in [300.0, 60.0] {
            let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, panel_h));
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let input = egui::RawInput {
                screen_rect: Some(whole),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let at = ui.allocate_rect(whole, egui::Sense::click_and_drag());
                app.draw_vertical(ui, whole, &at);
            });
            out.textures_delta.clear();
            let drawn: Vec<egui::Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
            let label = labels(&drawn, egui::Color32::from_black_alpha(150));
            let flash: Vec<egui::Rect> = drawn
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Rect(r) if r.fill == app.theme.wf_label => Some(r.rect),
                    _ => None,
                })
                .collect();
            assert_eq!(
                (label.len(), flash.len()),
                (1, 1),
                "{panel_h}: {label:?} {flash:?}"
            );
            assert!((flash[0].top() - FLASH_V_TOP).abs() < 0.01, "{flash:?}");
            assert!(
                !flash[0].expand(1.0).intersects(label[0].1),
                "{label:?} {flash:?}"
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
