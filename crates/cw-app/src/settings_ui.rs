//! The settings window (T15.4): everything that changes rarely. The logic of a change is the
//! pure function [`apply_setting`]; the drawing code only builds a [`Setting`] and calls it.

use crate::app::CwApp;
use crate::pathpicker::{self, PathField};
use crate::settings::{
    preset_of, DecoderChoice, ExchangeChoice, MarkingChoice, ModeChoice, ProfileChoice, Settings,
    CHIPS_MAX_RANGE, CHIP_FADE_RANGE, HISTORY_CHARS_RANGE, RTTY_BAUD_PRESETS, RTTY_SHIFT_PRESETS,
    SEGMENT_MIN_RANGE, TEXT_SIZE_RANGE, TUNE_STEP_RANGE, WF_BRIGHTNESS_RANGE,
};
use crate::strings::{fill, s as txt};
use crate::theme::ThemeChoice;
use cw_engine::valid_call;
use cw_lang::contest::ContestMode;
use cw_lang::owncall::OwnCallKind;
use cw_lang::wf_label::LabelLevel;

/// A number with the decimal mark of the language: a comma in Polish, a point in English (the page
/// writes its slider values the same way).
pub fn decimal_text(n: f64, decimals: usize) -> String {
    decimal_text_in(n, decimals, crate::strings::lang())
}

/// [`decimal_text`] in a given language.
pub fn decimal_text_in(n: f64, decimals: usize, lang: crate::strings::Lang) -> String {
    let t = format!("{n:.decimals$}");
    if lang.decimal_comma() {
        t.replace('.', ",")
    } else {
        t
    }
}

/// A number typed with a comma or a point.
pub fn parse_decimal(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse().ok()
}

/// A confidence threshold typed with a comma or a point (the rule of the page, `web/settings.js` `parseThreshold`): 0 to 1 is taken as it is,
/// above 1 up to 100 is percent (`60` is 0.60, as the tutorial says "60%"), anything else (negative, above 100, not a number) is refused
/// (`None`: the field keeps the value it had, and shows it).
pub fn parse_threshold(s: &str) -> Option<f64> {
    let n = parse_decimal(s).filter(|n: &f64| n.is_finite() && (0.0..=100.0).contains(n))?;
    Some(if n <= 1.0 { n } else { n / 100.0 })
}

/// A drag value for a confidence threshold (0 to 1, two places, the language's decimal mark): a typed percentage is taken as a share.
fn threshold_drag(value: &mut f32) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .custom_formatter(move |n, _| decimal_text(n, 2))
        .custom_parser(parse_threshold)
        .range(0.0..=1.0)
        .speed(0.01)
}

/// A drag value for a number with `decimals` places and the decimal mark of the language.
fn decimal_drag<N: egui::emath::Numeric>(value: &mut N, decimals: usize) -> egui::DragValue<'_> {
    egui::DragValue::new(value)
        .custom_formatter(move |n, _| decimal_text(n, decimals))
        .custom_parser(parse_decimal)
}

/// Tabs of the settings window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    /// Input device, WAV file, AFC, capture range.
    Audio,
    /// Decoder choice, channel limit, models directory.
    Decoder,
    /// Context, profile and its files.
    Context,
    /// Thresholds, text size, theme, shortcuts.
    Text,
    /// TNC port for N1MM.
    N1mm,
    /// The radio: where its frequency comes from (T40.5).
    Radio,
    /// The SDR as the source of the signal (T44.10).
    Sdr,
    /// The operator's callsign and the alarm.
    MyCall,
    /// The session log and audio.
    Session,
    /// Program name, version, author, licence and the tutorial (T39.7; was a separate window).
    About,
}

impl SettingsTab {
    /// All tabs in the order of the buttons.
    pub const ALL: [SettingsTab; 10] = [
        SettingsTab::Audio,
        SettingsTab::Decoder,
        SettingsTab::Context,
        SettingsTab::Text,
        SettingsTab::MyCall,
        SettingsTab::Session,
        SettingsTab::N1mm,
        SettingsTab::Radio,
        SettingsTab::Sdr,
        SettingsTab::About,
    ];

    /// Parses the name used on the command line (`audio`, `decoder`, `context`, `text`, `n1mm`, `about`).
    pub fn parse(s: &str) -> Option<SettingsTab> {
        match s {
            "audio" => Some(SettingsTab::Audio),
            "decoder" => Some(SettingsTab::Decoder),
            "context" => Some(SettingsTab::Context),
            "text" => Some(SettingsTab::Text),
            "n1mm" => Some(SettingsTab::N1mm),
            "radio" => Some(SettingsTab::Radio),
            "sdr" => Some(SettingsTab::Sdr),
            "mycall" => Some(SettingsTab::MyCall),
            "session" => Some(SettingsTab::Session),
            "about" => Some(SettingsTab::About),
            _ => None,
        }
    }

    /// Name on the tab button.
    pub fn label(self) -> &'static str {
        let t = txt();
        match self {
            SettingsTab::Audio => t.tab_audio,
            SettingsTab::Decoder => t.tab_decoder,
            SettingsTab::Context => t.tab_context,
            SettingsTab::Text => t.tab_text,
            SettingsTab::N1mm => t.tab_n1mm,
            SettingsTab::Radio => t.tab_rig,
            SettingsTab::Sdr => t.tab_sdr,
            SettingsTab::MyCall => t.tab_mycall,
            SettingsTab::Session => t.tab_session,
            SettingsTab::About => t.about_btn,
        }
    }
}

/// One change made in the settings window.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    /// Automatic frequency control.
    Afc(bool),
    /// Marking of doubtful characters: a preset of the two thresholds.
    Marking(MarkingChoice),
    /// Draw closed transmissions of low mean confidence dimmed (B2).
    DimLowConfidence(bool),
    /// Channel of a multi-channel input (`left`, `right`, `mix`).
    InputChannel(String),
    /// Capture range, Hz.
    CaptureHz(f64),
    /// Step of the arrow keys and the wheel, Hz.
    TuneStep(f64),
    /// Characters of text kept per channel.
    HistoryChars(usize),
    /// Number of callsign chips.
    ChipsMax(usize),
    /// Age at which a chip has faded completely, seconds.
    ChipFade(f64),
    /// Length of a session audio file, minutes.
    SegmentMin(u32),
    /// Channel limit of the many-signal mode.
    MaxChannels(usize),
    /// Models directory.
    ModelsDir(String),
    /// Context on or off.
    Context(bool),
    /// "Revise as it goes" on or off (T48.5).
    ContextRolling(bool),
    /// Correct the RTTY text after a transmission on or off (T69.2).
    RttyContext(bool),
    /// The second opinion (T67.7).
    SecondOpinion(bool),
    /// "Wait longer, correct better" (T74.1b).
    LaterSound(bool),
    /// Language model path.
    LmPath(String),
    /// Callsign book path.
    ScpPath(String),
    /// Country file path.
    CtyPath(String),
    /// Weight of the language model.
    LmWeight(f32),
    /// Bonus for a known callsign.
    CallBonus(f32),
    /// "Uncertain" threshold.
    UncertainBelow(f32),
    /// "Unreadable" threshold.
    UnreadableBelow(f32),
    /// Show `?` for unreadable characters.
    ShowUnreadable(bool),
    /// Size of the decoded text, points.
    TextSize(f32),
    /// Waterfall colour range, dB.
    WfRange(f32),
    /// Automatic level of the waterfall (the contrast is an offset to it).
    WfAuto(bool),
    /// Direction of the waterfall: `vertical` or `horizontal`.
    WfOrient(String),
    /// Waterfall span (`full`, `wide`, `cw`).
    WfSpan(String),
    /// The look of the waterfall: an id of `waterfall_look::LOOKS` (T39.22).
    WfLook(String),
    /// Rows slide in between the steps (T39.22).
    WfSmoothScroll(bool),
    /// The picture is smoothed when scaled (T39.22).
    WfSmoothImage(bool),
    /// Fade of the old rows, percent (T39.22).
    WfFade(u32),
    /// Columns a second of the horizontal waterfall (T38.16).
    WfSpeed(u32),
    /// A glow around the bright parts (T39.22).
    WfBloom(bool),
    /// A flash at the edge where a station keys (T39.22).
    WfEdgeFlash(bool),
    /// The level of the labels (M66, T66.4).
    WfLabelLevel(String),
    /// The decoded letters on the waterfall (FUNC6.3, FUNC6.4).
    WfLetters(bool),
    /// The settings panel of the waterfall is open (T39.23).
    WfPanelOpen(bool),
    /// One of the ready sets of the animation options (T39.22).
    WfPreset(crate::waterfall_look::Preset),
    /// Runner-up readings: `off`, `hover`, `inline`.
    Alternatives(String),
    /// Smallest probability of a shown runner-up.
    AltMinProb(f32),
    /// Largest confidence of a character with a shown runner-up.
    AltMaxConf(f32),
    /// Palette (`dark`, `light`, `system`, `contrast`).
    Theme(String),
    /// Colour-blind-safe state colours on or off.
    SafeColors(bool),
    /// TNC port name.
    TncPort(String),
    /// Where the frequency of the radio comes from (`off`, `manual`, `rigctld`, `flrig`, `n1mm`).
    RigSource(String),
    /// Address of `rigctld`.
    RigAddr(String),
    /// Address of `flrig`.
    RigFlrigAddr(String),
    /// The typed frequency of the radio, Hz.
    RigManualHz(f64),
    /// What the display of the radio shows (`signal`, `carrier`).
    RigDisplay(String),
    /// The pitch of the radio's listening tone, Hz.
    RigPitch(f64),
    /// A click on the waterfall may tune the radio.
    RigTune(bool),
    /// The waterfall's axis shows radio frequencies.
    RigAxisRf(bool),
    /// The data from N1MM (UDP) are on or off (FUNC2.3).
    N1mmEnabled(bool),
    /// The own callsign and the contest from N1MM.
    N1mmFollow(bool),
    /// A logged contact closes its exchange card.
    N1mmClose(bool),
    /// The UDP port N1MM sends to.
    N1mmPort(u16),
    /// The spot server for a logger is on or off (M41).
    SpotsEnabled(bool),
    /// The port of the spot server.
    SpotsPort(u16),
    /// The operator's callsign.
    MyCall(String),
    /// The list of watched callsigns.
    WatchCalls(Vec<String>),
    /// Alarm for near hits.
    AlertNear(bool),
    /// Alarm for partial hits.
    AlertPartial(bool),
    /// Taskbar attention on an alarm.
    AlertAttention(bool),
    /// Beep on an alarm.
    AlertSound(bool),
    /// Beep volume, 0 to 1.
    AlertVolume(f32),
    /// Beep output device.
    AlertDevice(Option<String>),
    ListenDevice(Option<String>),
    /// Language of the interface (`pl` or `en`).
    Language(String),
    /// The QSO notes card on or off.
    ShowQsoNotes(bool),
    /// A card for every channel of the many-signals mode on or off.
    PerChannelCards(bool),
    /// The callers of the DX station are read too, or not (FUNC3.3).
    DxListen(bool),
    /// A listener without a callsign: the bar and the card stop asking for one.
    ListenOnly(bool),
    /// The time of each paragraph in the text.
    ParagraphTimestamps(bool),
    /// The brightness of the waterfall picture, percent.
    WfBrightness(u32),
    /// Session log on or off.
    SessionLog(bool),
    /// Session audio on or off.
    SessionAudio(bool),
    /// Session folder.
    SessionDir(String),
    /// Days to keep.
    SessionKeepDays(u32),
}

/// Applies a change to the settings and limits the result like loading does. Returns true when
/// the stored value changed.
pub fn apply_setting(settings: &mut Settings, change: Setting) -> bool {
    let before = settings.clone();
    match change {
        Setting::Afc(v) => settings.afc = v,
        Setting::Marking(v) => settings.set_marking(v),
        Setting::DimLowConfidence(v) => settings.dim_low_confidence = v,
        Setting::InputChannel(v) => settings.input_channel = v,
        Setting::CaptureHz(v) => settings.capture_hz = v,
        Setting::TuneStep(v) => settings.tune_step_hz = v,
        Setting::HistoryChars(v) => settings.history_chars = v,
        Setting::ChipsMax(v) => settings.chips_max = v,
        Setting::ChipFade(v) => settings.chip_fade_s = v,
        Setting::SegmentMin(v) => settings.session_segment_min = v,
        Setting::MaxChannels(v) => settings.max_channels = v,
        Setting::ModelsDir(v) => settings.models_dir = v,
        Setting::Context(v) => settings.context = v,
        Setting::ContextRolling(v) => settings.context_rolling = v,
        Setting::RttyContext(v) => settings.rtty_context = v,
        Setting::SecondOpinion(v) => settings.second_opinion = v,
        Setting::LaterSound(v) => settings.later_sound = v,
        Setting::LmPath(v) => settings.lm_path = v,
        Setting::ScpPath(v) => settings.scp_path = v,
        Setting::CtyPath(v) => settings.cty_path = v,
        Setting::LmWeight(v) => settings.lm_weight = v,
        Setting::CallBonus(v) => settings.call_bonus = v,
        Setting::UncertainBelow(v) => settings.uncertain_below = v,
        Setting::UnreadableBelow(v) => settings.unreadable_below = v,
        Setting::ShowUnreadable(v) => settings.show_unreadable = v,
        Setting::TextSize(v) => settings.text_size_pt = v,
        Setting::WfRange(v) => settings.wf_range_db = v,
        Setting::WfAuto(v) => settings.wf_auto = v,
        Setting::WfOrient(v) => {
            // the horizontal view starts on the wide CW span: the whole band is too wide to read a station there (T39.12)
            if v == "horizontal" && settings.wf_span == "full" {
                settings.wf_span = "wide".into();
            }
            settings.wf_orient = v;
        }
        Setting::WfBrightness(v) => settings.wf_brightness_pct = v,
        Setting::WfSpan(v) => settings.wf_span = v,
        Setting::WfLook(v) => settings.wf_look = v,
        Setting::WfSmoothScroll(v) => settings.wf_smooth_scroll = v,
        Setting::WfSmoothImage(v) => settings.wf_smooth_image = v,
        Setting::WfFade(v) => settings.wf_fade_pct = v.min(100),
        Setting::WfSpeed(v) => {
            // the speed of the current direction only (D-4): each direction keeps its own
            let v = v.clamp(crate::waterfall::SPEED_MIN, crate::waterfall::SPEED_MAX);
            if settings.wf_orient == "horizontal" {
                settings.wf_speed = v;
            } else {
                settings.wf_speed_v = v;
            }
        }
        Setting::WfBloom(v) => settings.wf_bloom = v,
        Setting::WfEdgeFlash(v) => settings.wf_edge_flash = v,
        Setting::WfLabelLevel(v) => settings.wf_label_level = v,
        Setting::WfLetters(v) => settings.wf_letters = v,
        Setting::WfPanelOpen(v) => settings.wf_panel_open = v,
        Setting::WfPreset(p) => {
            let a = p.animation();
            settings.wf_smooth_scroll = a.smooth_scroll;
            settings.wf_smooth_image = a.smooth_image;
            settings.wf_fade_pct = a.fade_pct;
            settings.wf_bloom = a.bloom;
            settings.wf_edge_flash = a.edge_flash;
            settings.wf_labels = a.labels;
            // a preset has its own say about the labels: the stored level gives way to the migration
            settings.wf_label_level = String::new();
        }
        Setting::Alternatives(v) => settings.alternatives = v,
        Setting::AltMinProb(v) => settings.alt_min_prob = v,
        Setting::AltMaxConf(v) => settings.alt_max_conf = v,
        Setting::Theme(v) => settings.theme = v,
        Setting::SafeColors(v) => settings.safe_colors = v,
        Setting::TncPort(v) => settings.tnc_port = v,
        Setting::RigSource(v) => {
            settings.n1mm_enabled |= v == "n1mm";
            settings.rig_source = v;
        }
        Setting::RigAddr(v) => settings.rig_addr = v,
        Setting::RigFlrigAddr(v) => settings.rig_flrig_addr = v,
        Setting::RigManualHz(v) => settings.rig_manual_hz = v,
        Setting::RigDisplay(v) => settings.rig_display = v,
        Setting::RigPitch(v) => settings.rig_pitch_hz = v,
        Setting::RigTune(v) => settings.rig_tune = v,
        Setting::RigAxisRf(v) => settings.rig_axis_rf = v,
        Setting::N1mmEnabled(v) => {
            if !v && settings.rig_source == "n1mm" {
                settings.rig_source = "off".into();
            }
            // turned on with no source of the frequency: take it from here; a source the operator chose stays
            if v && !settings.n1mm_enabled && settings.rig_source == "off" {
                settings.rig_source = "n1mm".into();
            }
            settings.n1mm_enabled = v;
        }
        Setting::N1mmPort(v) => settings.n1mm_port = v,
        Setting::N1mmFollow(v) => settings.n1mm_follow = v,
        Setting::N1mmClose(v) => settings.n1mm_close = v,
        Setting::SpotsEnabled(v) => settings.spots_enabled = v,
        Setting::SpotsPort(v) => settings.spots_port = v,
        Setting::MyCall(v) => settings.my_call = v,
        Setting::WatchCalls(v) => settings.watch_calls = v,
        Setting::AlertNear(v) => settings.alert_near = v,
        Setting::AlertPartial(v) => settings.alert_partial = v,
        Setting::AlertAttention(v) => settings.alert_attention = v,
        Setting::AlertSound(v) => settings.alert_sound = v,
        Setting::AlertVolume(v) => settings.alert_volume = v,
        Setting::AlertDevice(v) => settings.alert_device = v,
        Setting::ListenDevice(v) => settings.listen_device = v,
        Setting::Language(v) => settings.language = v,
        Setting::ShowQsoNotes(v) => settings.show_qso_notes = v,
        Setting::PerChannelCards(v) => settings.per_channel_cards = v,
        Setting::DxListen(v) => settings.dx_listen = v,
        Setting::ListenOnly(v) => settings.listen_only = v,
        Setting::ParagraphTimestamps(v) => settings.paragraph_timestamps = v,
        Setting::SessionLog(v) => settings.session_log = v,
        Setting::SessionAudio(v) => settings.session_audio = v,
        Setting::SessionDir(v) => settings.session_dir = v,
        Setting::SessionKeepDays(v) => settings.session_keep_days = v,
    }
    // keep what the user is typing (paths, port) as typed; only the numbers are limited
    let typed = (
        settings.models_dir.clone(),
        settings.lm_path.clone(),
        settings.scp_path.clone(),
        settings.cty_path.clone(),
        settings.my_call.to_uppercase(),
    );
    *settings = settings.clone().sanitized();
    (
        settings.models_dir,
        settings.lm_path,
        settings.scp_path,
        settings.cty_path,
        settings.my_call,
    ) = typed;
    *settings != before
}

/// Truncates `s` to at most `max` characters, ending with `…` when something was cut.
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The height of the settings dialog for a window of `screen_h` points (T39.11): at most 620, and always inside the
/// window with a margin for the frame, so that the close button and the tabs are never cut off (1024x600 included).
pub(crate) fn settings_height(screen_h: f32) -> f32 {
    (screen_h - SETTINGS_MARGIN_H).clamp(SETTINGS_MIN_H, SETTINGS_MAX_H)
}

/// Widest field label that still sets the label column of a settings tab, points (a longer label keeps its own width).
const LABEL_COL_MAX: f32 = 170.0;

fn label_col_ids() -> (egui::Id, egui::Id) {
    (
        egui::Id::unique("settings-label-col-prev"),
        egui::Id::unique("settings-label-col-cur"),
    )
}

/// A field label of a settings row (V4): the controls of all rows of a tab start on one vertical line, the width of the widest
/// label of the tab (measured in the previous frame, at most `LABEL_COL_MAX`). The page does the same with a grid column.
pub(crate) fn field_label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let (prev_id, cur_id) = label_col_ids();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let w = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
        .size()
        .x;
    let col = ui.ctx().data(|d| d.get_temp::<f32>(prev_id)).unwrap_or(0.0);
    if w <= LABEL_COL_MAX {
        ui.ctx().data_mut(|d| {
            let c = d.get_temp_mut_or(cur_id, 0.0f32);
            if w > *c {
                *c = w;
            }
        });
    }
    let r = ui.label(text);
    if col > w {
        ui.add_space(col - w);
    }
    r
}

/// Starts a frame of the settings dialog: the column measured in the last frame becomes the column of this one.
fn roll_label_col(ctx: &egui::Context) {
    let (prev_id, cur_id) = label_col_ids();
    let cur = ctx.data(|d| d.get_temp::<f32>(cur_id)).unwrap_or(0.0);
    ctx.data_mut(|d| {
        d.insert_temp(prev_id, cur);
        d.insert_temp(cur_id, 0.0f32);
    });
}

/// Ends a frame of the settings dialog: asks for one more frame when the label column changed (another tab or language).
fn label_col_settled(ctx: &egui::Context) {
    let (prev_id, cur_id) = label_col_ids();
    let prev = ctx.data(|d| d.get_temp::<f32>(prev_id)).unwrap_or(0.0);
    let cur = ctx.data(|d| d.get_temp::<f32>(cur_id)).unwrap_or(0.0);
    if (prev - cur).abs() > 0.5 {
        ctx.request_repaint();
    }
}

/// Width of the settings dialog, points; a tab with a wider row gets a wider dialog.
const SETTINGS_W: f32 = 520.0;
/// Room kept beside the dialog inside the window, points (the frame and its margin).
const SETTINGS_MARGIN_W: f32 = 40.0;
/// Largest height of the settings dialog, points.
const SETTINGS_MAX_H: f32 = 620.0;
/// Smallest height of the settings dialog, points (the heading, the tabs and a few rows of the tab).
const SETTINGS_MIN_H: f32 = 240.0;
/// Space above the group heading "Animacja" in the waterfall panel (U12; the page: `margin-top: 8px`).
const WF_GROUP_GAP: f32 = 8.0;
/// Room kept above and below the dialog inside the window, points (the frame and its margin).
const SETTINGS_MARGIN_H: f32 = 60.0;

impl CwApp {
    /// Draws the settings as a modal dialog when it is open: the bar behind
    /// it is not in the Tab order and takes no clicks; Esc cancels (`handle_shortcuts`), the close button closes it.
    pub(crate) fn settings_window(&mut self, ctx: &egui::Context) {
        let shown_id = egui::Id::unique("settings-window-shown");
        if !self.settings_open {
            self.tnc_ports.invalidate();
            ctx.data_mut(|d| d.insert_temp(shown_id, false));
            return;
        }
        // the dialog takes the keyboard focus when it opens (on the selected tab), as the page's dialog does (L8-e6)
        let just_opened = !ctx
            .data_mut(|d| d.get_temp::<bool>(shown_id))
            .unwrap_or(false);
        ctx.data_mut(|d| d.insert_temp(shown_id, true));
        let mut close = false;
        let close_rect_id = egui::Id::unique("settings-close-rect");
        let header_rect_id = egui::Id::unique("settings-header-rect");
        let modal_rect_id = egui::Id::unique("settings-modal-rect");
        // T39.11: the dialog has the same height on every tab (it does not jump when the tab changes) and fits the window
        // (a 1024x600 screen too); the tab body scrolls, the heading, the tabs and the close button stay in view.
        let height = settings_height(ctx.content_rect().height());
        roll_label_col(ctx);
        // a row of a tab can be wider than the dialog in some languages (a theme too many, a path with its button): the title and the
        // lines are drawn before it, so they take the width the tab had in the last frame (B9 of the second UX review)
        let width_id = egui::Id::unique("settings-width")
            .with((self.settings_tab as u8, crate::strings::lang().code()));
        let width = ctx
            .data(|d| d.get_temp::<f32>(width_id))
            .filter(|_| !just_opened)
            .unwrap_or(SETTINGS_W)
            // the close button stays inside a window that is narrower than the tab
            .min((ctx.content_rect().width() - SETTINGS_MARGIN_W).max(SETTINGS_W));
        let modal = egui::Modal::new(egui::Id::unique("settings-modal")).show(ctx, |ui| {
            ui.set_width(width);
            ui.set_height(height);
            // T38.15: the close button is in the top right corner of the dialog (top-aligned, not centred on the heading);
            // the heading row is outside the scrolling body, so the button stays in view while a tab scrolls
            let header = ui.horizontal(|ui| {
                ui.heading(txt().settings_title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    let r = ui.button("\u{2715}").on_hover_text(txt().settings_close);
                    ctx.data_mut(|d| d.insert_temp(close_rect_id, r.rect));
                    if r.clicked() {
                        close = true;
                    }
                });
            });
            ctx.data_mut(|d| d.insert_temp(header_rect_id, header.response.rect));
            ui.separator();
            // the tabs wrap inside the 520 points of the dialog (UX38-5): a row wider than the dialog pushed the close button out of
            // its top right corner in some languages
            ui.horizontal_wrapped(|ui| {
                for tab in SettingsTab::ALL {
                    let mut r = ui.selectable_value(&mut self.settings_tab, tab, tab.label());
                    if tab == SettingsTab::About {
                        r = r.on_hover_text(txt().about_tip);
                    }
                    if just_opened && tab == self.settings_tab {
                        r.request_focus();
                    }
                }
            });
            ui.separator();
            crate::theme::own_fade_only(ui);
            let scroll = egui::ScrollArea::vertical()
                .id_salt("settings-body")
                .auto_shrink([false, false])
                .show(ui, |ui| match self.settings_tab {
                    SettingsTab::Audio => self.tab_audio(ui),
                    SettingsTab::Decoder => self.tab_decoder(ui),
                    SettingsTab::Context => self.tab_context(ui),
                    SettingsTab::Text => self.tab_text(ui),
                    SettingsTab::N1mm => self.tab_n1mm(ui),
                    SettingsTab::Radio => self.tab_radio(ui),
                    SettingsTab::Sdr => self.tab_sdr(ui),
                    SettingsTab::MyCall => self.tab_mycall(ui),
                    SettingsTab::Session => self.tab_session(ui),
                    SettingsTab::About => self.tab_about(ui),
                });
            // the last row fades while there is more below (U16)
            crate::theme::paint_scroll_fade(ui, &scroll, self.theme.bg_panel);
            if self.settings_tab != SettingsTab::N1mm {
                self.tnc_ports.invalidate();
            }
            ui.min_rect().width()
        });
        ctx.data_mut(|d| d.insert_temp(width_id, modal.inner));
        if modal.inner > width + 0.5 {
            ctx.request_repaint();
        }
        label_col_settled(ctx);
        ctx.data_mut(|d| d.insert_temp(modal_rect_id, modal.response.rect));
        self.settings_open = !close;
    }

    /// Applies a change and, if an engine is running, sends what it needs to know.
    pub(crate) fn change(&mut self, c: Setting) {
        // a span that is chosen, wherever, ends the zoom (FUNC8)
        if matches!(c, Setting::WfSpan(_)) {
            self.wf_view.zoom = None;
        }
        if matches!(c, Setting::MyCall(_)) {
            self.n1mm_call_set_by_hand();
        }
        // the picture takes the speed of its direction when the speed or the direction changes (T38.16, D-4)
        let speed = matches!(c, Setting::WfSpeed(_) | Setting::WfOrient(_));
        let engine_view = matches!(c, Setting::CaptureHz(_) | Setting::MaxChannels(_));
        let context_view = matches!(
            c,
            Setting::Context(_)
                | Setting::ContextRolling(_)
                | Setting::RttyContext(_)
                | Setting::SecondOpinion(_)
                | Setting::LaterSound(_)
                | Setting::LmPath(_)
                | Setting::ScpPath(_)
                | Setting::CtyPath(_)
                | Setting::LmWeight(_)
                | Setting::CallBonus(_)
        );
        let sound_target = matches!(c, Setting::AlertDevice(_) | Setting::AlertSound(true));
        let alerts = matches!(
            c,
            Setting::MyCall(_)
                | Setting::WatchCalls(_)
                | Setting::AlertNear(_)
                | Setting::AlertPartial(_)
                | Setting::ScpPath(_)
        );
        if !apply_setting(&mut self.extra, c) {
            return;
        }
        if speed {
            // the picture takes the new speed at once (T38.16)
            self.state
                .waterfall
                .set_rows_per_s(self.extra.wf_speed_now());
        }
        if alerts {
            self.configure_alerts();
        }
        if sound_target {
            // a new device or a fresh start of the sound: open again (and forget an old error)
            self.sounder = None;
            self.sound_error = None;
            self.sound_lost = false;
        }
        if self.worker.is_some() {
            if engine_view {
                self.pending_mode_send = true;
            }
            if context_view {
                self.send_context();
            }
        }
        if context_view {
            self.profile_note = None;
        }
    }

    /// A path field of the advanced section: the label above, the field over the full width and, at its right
    /// edge, the "Browse…" button that chooses the path in the system dialog (`field`).
    fn path_field(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        value: String,
        make: fn(String) -> Setting,
        field: PathField,
    ) {
        ui.label(label);
        let mut text = value.clone();
        let enabled = !self.dialog_open();
        let mut changed = false;
        // a row of one line's height: a bare `with_layout` takes all the height that is left, which left a gap of ~250 px under the field (T62.3)
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(
            row,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if pathpicker::browse_button(ui, txt().browse, enabled) {
                    let current = value.clone();
                    self.open_path_dialog(ui.ctx(), field, &current);
                }
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
                changed = r.changed();
            },
        );
        if changed {
            self.change(make(text));
        }
    }

    /// The collapsed "Advanced" section of a tab: the expert knobs live in it.
    pub(crate) fn advanced_section(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let head = egui::CollapsingHeader::new(txt().advanced)
            .id_salt(id)
            .default_open(self.advanced_open)
            .show(ui, |ui| body(self, ui));
        crate::theme::focus_ring(ui, &head.header_response);
    }

    /// The input device list with "Refresh": the audio tab and the tutorial share it. While the
    /// decoder runs the row is grey and says how to change it.
    pub(crate) fn device_row(&mut self, ui: &mut egui::Ui) {
        let locked = self.worker.is_some() || self.receiver_opens() || self.making.is_some();
        ui.horizontal(|ui| {
            field_label(ui, txt().input_device);
            let selected = self
                .device
                .clone()
                .unwrap_or_else(|| txt().device_default.into());
            let combo = ui.add_enabled_ui(!locked, |ui| {
                egui::ComboBox::from_id_salt("device")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.device, None, txt().device_default);
                        for d in self.devices.clone() {
                            let label = if d.is_default {
                                format!("{} {}", d.name, txt().device_default)
                            } else {
                                d.name.clone()
                            };
                            ui.selectable_value(&mut self.device, Some(d.name), label);
                        }
                    })
                    .response
            });
            if locked {
                combo.inner.on_disabled_hover_text(txt().device_locked_tip);
            }
            let refresh = ui.add_enabled(!locked, egui::Button::new(txt().refresh));
            if locked {
                refresh.on_disabled_hover_text(txt().device_locked_tip);
            } else if refresh.clicked() {
                self.ui_error = None;
                self.refresh_models();
                self.refresh_devices();
            }
        });
    }

    fn tab_audio(&mut self, ui: &mut egui::Ui) {
        self.device_row(ui);
        ui.horizontal(|ui| {
            field_label(ui, txt().wav_file);
            let open = ui
                .add_enabled(!self.dialog_open(), egui::Button::new(txt().open_wav))
                .on_hover_text(txt().open_wav_tip);
            if open.clicked() {
                self.open_wav_dialog(ui.ctx());
            }
        });
        ui.weak(txt().drop_hint);
        // the channel of a stereo input; read at the start of the capture
        let locked = self.worker.is_some() || self.receiver_opens() || self.making.is_some();
        ui.horizontal(|ui| {
            field_label(ui, txt().input_channel_label);
            let now = cw_audio::ChannelSelect::parse(&self.extra.input_channel);
            let items = [
                (cw_audio::ChannelSelect::Left, txt().channel_left),
                (cw_audio::ChannelSelect::Right, txt().channel_right),
                (cw_audio::ChannelSelect::Mix, txt().channel_mix),
            ];
            let mut g = crate::group::Group::new(items.iter().position(|(c, _)| *c == now));
            let mut picked = None;
            for (i, (c, name)) in items.iter().enumerate() {
                let r = g.button(ui, !locked, *name);
                let r = if locked {
                    r.on_disabled_hover_text(txt().device_locked_tip)
                } else {
                    r.on_hover_text(txt().input_channel_tip)
                };
                if r.clicked() && now != *c {
                    picked = Some(i);
                }
            }
            if !locked {
                picked = picked.or(g.arrow_choice(ui, &[true; 3]));
            }
            if let Some(i) = picked {
                self.change(Setting::InputChannel(items[i].0.as_str().into()));
            }
        });
        if locked {
            ui.weak(txt().input_locked_hint);
        }
        ui.separator();
        // the AFC and the capture range are of the CW receiver
        let cw = !self.extra.rtty_enabled;
        if cw {
            let mut afc = self.extra.afc;
            if ui.checkbox(&mut afc, txt().afc).changed() {
                self.change(Setting::Afc(afc));
            }
            ui.separator();
        }
        // the sound of a track of an IQ recording has its own device (T43.8): the system's default output is often the USB codec of
        // the radio, and the sound must not go to the transmitter by VOX
        ui.horizontal(|ui| {
            field_label(ui, txt().listen_device_label);
            let current = self
                .extra
                .listen_device
                .clone()
                .unwrap_or_else(|| txt().device_default.into());
            egui::ComboBox::from_id_salt("listen-device")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.extra.listen_device.is_none(), txt().device_default)
                        .clicked()
                    {
                        self.change(Setting::ListenDevice(None));
                    }
                    for name in self.output_devices.clone() {
                        let on = self.extra.listen_device.as_deref() == Some(name.as_str());
                        if ui.selectable_label(on, &name).clicked() {
                            self.change(Setting::ListenDevice(Some(name)));
                        }
                    }
                });
            if ui.button(txt().refresh).clicked() {
                self.output_devices = cw_audio::list_output_devices().unwrap_or_default();
            }
        });
        ui.weak(txt().listen_device_help);
        if !cw {
            return;
        }
        self.advanced_section(ui, "adv-audio", |app, ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().capture_range);
                let mut hz = app.extra.capture_hz;
                let r = ui.add(
                    egui::DragValue::new(&mut hz)
                        .range(20.0..=300.0)
                        .prefix("± ")
                        .suffix(" Hz"),
                );
                app.settings_editing |= r.dragged();
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    app.change(Setting::CaptureHz(hz));
                }
            });
        });
    }

    /// The decoder tab while the RTTY receiver is selected (T36.12): centre, shift, rate, polarity, USOS.
    fn rtty_decoder_settings(&mut self, ui: &mut egui::Ui) {
        use cw_rtty::config::{RTTY_BAUD_MAX, RTTY_BAUD_MIN, RTTY_SHIFT_MAX_HZ, RTTY_SHIFT_MIN_HZ};
        ui.heading(txt().rtty_heading);
        let mut editing = false;
        ui.horizontal(|ui| {
            field_label(ui, txt().rtty_mark);
            let mut mark = self.extra.rtty.mark_hz();
            let r = crate::topbar::add_typed_hz(ui, &mut mark, "", None);
            if r.changed() {
                self.set_rtty_mark(mark);
            }
            editing |= r.dragged() || r.has_focus();
        });
        ui.weak(crate::statusbar::rtty_tones_text(&self.extra.rtty));
        // ready values; the free fields are in the advanced section
        ui.horizontal(|ui| {
            field_label(ui, txt().rtty_shift);
            let now = preset_of(self.extra.rtty.shift_hz, &RTTY_SHIFT_PRESETS);
            let mut g =
                crate::group::Group::new(RTTY_SHIFT_PRESETS.iter().position(|p| Some(*p) == now));
            let mut picked = None;
            for (i, p) in RTTY_SHIFT_PRESETS.into_iter().enumerate() {
                if g.button(ui, true, format!("{p:.0} Hz")).clicked() {
                    picked = Some(i);
                }
            }
            if let Some(i) = picked.or(g.arrow_choice(ui, &[true; RTTY_SHIFT_PRESETS.len()])) {
                self.pick_rtty_shift(RTTY_SHIFT_PRESETS[i]);
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, txt().rtty_baud);
            let now = preset_of(self.extra.rtty.baud, &RTTY_BAUD_PRESETS);
            let mut g =
                crate::group::Group::new(RTTY_BAUD_PRESETS.iter().position(|p| Some(*p) == now));
            let mut picked = None;
            for (i, p) in RTTY_BAUD_PRESETS.into_iter().enumerate() {
                let label = format!(
                    "{} Bd",
                    crate::statusbar::number_text(p, crate::strings::lang())
                );
                if g.button(ui, true, label).clicked() {
                    picked = Some(i);
                }
            }
            if let Some(i) = picked.or(g.arrow_choice(ui, &[true; RTTY_BAUD_PRESETS.len()])) {
                self.extra.rtty.baud = RTTY_BAUD_PRESETS[i];
            }
        });
        ui.checkbox(&mut self.extra.rtty.reverse, txt().rtty_reverse);
        ui.checkbox(&mut self.extra.rtty.usos, txt().rtty_usos)
            .on_hover_text(txt().rtty_usos_tip);
        let mut context = self.extra.rtty_context;
        let r = ui.add_enabled(
            self.lm_available,
            egui::Checkbox::new(&mut context, txt().rtty_context),
        );
        let missing = fill(txt().context_missing_file, &[&self.extra.lm_path]);
        let r = if self.lm_available {
            r.on_hover_text(txt().rtty_context_tip)
        } else {
            r.on_disabled_hover_text(&missing)
        };
        if r.changed() {
            self.change(Setting::RttyContext(context));
        }
        if !self.lm_available {
            ui.add(egui::Label::new(egui::RichText::new(missing).small().weak()).wrap());
        }
        self.advanced_section(ui, "adv-rtty", |app, ui| {
            egui::Grid::new("rtty_parameters").show(ui, |ui| {
                ui.label(txt().rtty_shift);
                let mut shift = app.extra.rtty.shift_hz;
                let r = crate::topbar::add_typed_hz(
                    ui,
                    &mut shift,
                    "",
                    Some(RTTY_SHIFT_MIN_HZ..=RTTY_SHIFT_MAX_HZ),
                );
                if r.changed() {
                    app.set_rtty_shift(shift);
                }
                editing |= r.dragged() || r.has_focus();
                ui.end_row();
                ui.label(txt().rtty_baud);
                let r = ui.add(
                    decimal_drag(&mut app.extra.rtty.baud, 2)
                        .range(RTTY_BAUD_MIN..=RTTY_BAUD_MAX)
                        .speed(0.05)
                        .suffix(" Bd"),
                );
                editing |= r.dragged() || r.has_focus();
                ui.end_row();
            });
        });
        self.settings_editing |= editing;
    }

    /// One row of decoder buttons for the single (`idx` 0) or the many-signal mode (`idx` 1).
    /// While both modes use the same decoder, a choice in the first row changes both.
    fn decoder_row(&mut self, ui: &mut egui::Ui, idx: usize, label: &str) {
        ui.horizontal(|ui| {
            field_label(ui, label);
            let shown = [DecoderChoice::Classic, DecoderChoice::NeuralSmall];
            let enabled: Vec<bool> = shown.iter().map(|c| self.available(*c)).collect();
            let mut g = crate::group::Group::new(
                shown.iter().position(|c| *c == self.decoder_by_mode[idx]),
            )
            .with_enabled(&enabled);
            let mut picked = None;
            for (i, c) in shown.iter().enumerate() {
                let r = g.button(ui, enabled[i], c.label());
                let r = if enabled[i] {
                    r
                } else {
                    r.on_disabled_hover_text(fill(
                        txt().model_dir_missing,
                        &[&self.extra.models_dir, c.model_name().unwrap_or("")],
                    ))
                };
                if r.clicked() {
                    picked = Some(i);
                }
            }
            if let Some(i) = picked.or(g.arrow_choice(ui, &enabled)) {
                self.choose_decoder(idx, shown[i]);
            }
        });
    }

    /// Chooses the decoder of a mode; the choice for one signal also sets the many-signal mode
    /// as long as the two were the same (the separate choice is in the advanced section).
    pub(crate) fn choose_decoder(&mut self, idx: usize, c: DecoderChoice) {
        let linked = self.decoder_by_mode[0] == self.decoder_by_mode[1];
        self.decoder_by_mode[idx] = c;
        if idx == 0 && linked {
            self.decoder_by_mode[1] = c;
        }
    }

    fn tab_decoder(&mut self, ui: &mut egui::Ui) {
        if self.extra.rtty_enabled {
            self.rtty_decoder_settings(ui);
            return;
        }
        self.decoder_row(ui, 0, txt().decoder_label);
        // the note about the many-signals mode is for the one who chose that mode
        if self.mode == ModeChoice::Multi {
            ui.weak(txt().mode_multi_help);
        }
        let mut callers = self.extra.dx_listen;
        if ui
            .checkbox(&mut callers, txt().dx_listen_label)
            .on_hover_text(txt().dx_listen_tip)
            .changed()
        {
            self.change(Setting::DxListen(callers));
        }
        // seen from the keyboard and without a pointer, unlike the tooltip
        if self.pileup_wanted() && !self.pileup_possible() {
            ui.weak(txt().dx_listen_off);
        }
        self.advanced_section(ui, "adv-decoder", |app, ui| {
            app.decoder_row(ui, 1, txt().decoder_multi_label);
            ui.horizontal(|ui| {
                field_label(ui, txt().tune_step_label);
                let mut step = app.extra.tune_step_hz;
                let r = ui
                    .add(
                        egui::DragValue::new(&mut step)
                            .range(TUNE_STEP_RANGE.0..=TUNE_STEP_RANGE.1)
                            .suffix(" Hz"),
                    )
                    .on_hover_text(txt().tune_step_tip);
                if r.changed() {
                    app.change(Setting::TuneStep(step));
                }
            });
            ui.horizontal(|ui| {
                field_label(ui, txt().max_channels);
                let mut n = app.extra.max_channels;
                if ui.add(egui::DragValue::new(&mut n).range(1..=32)).changed() {
                    app.change(Setting::MaxChannels(n));
                }
            });
            ui.horizontal(|ui| {
                field_label(ui, txt().models_dir);
                let mut d = app.extra.models_dir.clone();
                let enabled = !app.dialog_open();
                let mut changed = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pathpicker::browse_button(ui, txt().browse, enabled) {
                        let current = app.extra.models_dir.clone();
                        app.open_path_dialog(ui.ctx(), PathField::ModelsDir, &current);
                    }
                    changed = ui
                        .add(egui::TextEdit::singleline(&mut d).desired_width(f32::INFINITY))
                        .changed();
                });
                if changed {
                    app.change(Setting::ModelsDir(d));
                    app.refresh_models();
                }
            });
        });
    }

    fn tab_context(&mut self, ui: &mut egui::Ui) {
        // RTTY has a switch of its own in the Decoder tab: the switches of this one are for CW (T67.19). One line under them says it for
        // all of them (T67.33a), and each says it under the pointer
        let rtty = self.rtty_receives();
        let neural = self.neural_shown();
        let usable = self.lm_available && neural && !rtty;
        let mut context = self.extra.context;
        let r = ui.add_enabled(usable, egui::Checkbox::new(&mut context, txt().context));
        let r = if usable {
            r.on_hover_text(txt().context_tip)
        } else if rtty {
            r.on_disabled_hover_text(txt().context_rtty)
        } else if !neural {
            r.on_disabled_hover_text(txt().context_needs_neural)
        } else {
            r.on_disabled_hover_text(fill(txt().context_missing_file, &[&self.extra.lm_path]))
        };
        if r.changed() {
            self.change(Setting::Context(context));
        }
        // "revise as it goes" (M48): in force with the context active, in the Ragchew area, and not while an IQ file is decoded; else it
        // is greyed out with the reason under it (a tooltip is not seen from the keyboard or on a touch screen)
        let off_reason = self.rolling_off_reason();
        let own_line = |why: &'static str| if rtty { txt().context_rtty } else { why };
        let mut rolling = self.extra.context_rolling;
        let r = ui.add_enabled(
            off_reason.is_none(),
            egui::Checkbox::new(&mut rolling, txt().context_rolling),
        );
        let r = match off_reason {
            None => r.on_hover_text(txt().context_rolling_tip),
            Some(why) => r.on_disabled_hover_text(own_line(why)),
        };
        if r.changed() {
            self.change(Setting::ContextRolling(rolling));
        }
        // while the option is in force the standing line says what the dimming means
        let note = match off_reason {
            _ if rtty => None,
            Some(why) => Some(why),
            None if self.extra.context_rolling => Some(txt().context_rolling_hint),
            None => None,
        };
        if let Some(note) = note {
            ui.add(egui::Label::new(egui::RichText::new(note).small().weak()).wrap());
        }
        // what is missing of the configuration, and in which folder of the program it belongs (the segments work all the same, with
        // what is there)
        if self.rolling_wanted_now() {
            let setup = self.extra.rolling_setup(self.exe_dir.as_deref(), &self.cwd);
            let missing = match setup {
                crate::settings::RollingSetup::Full => None,
                crate::settings::RollingSetup::NoWordList => Some(fill(
                    txt().context_rolling_no_words,
                    &[&format!("data/{}", cw_engine::ROLLING_WORDS_FILE)],
                )),
                crate::settings::RollingSetup::NoModel => Some(fill(
                    txt().context_rolling_no_lm,
                    &[&format!("models/{}", cw_engine::ROLLING_LM_FILE)],
                )),
            };
            if let Some(m) = missing {
                ui.add(egui::Label::new(egui::RichText::new(m).small().weak()).wrap());
            }
        }
        // the second opinion (T67.7): in force with the context active, in every area, also for an IQ file; else it is greyed out
        // with the reason under it, as the switch above
        let second_off = self.second_off_reason();
        let mut second = self.extra.second_opinion;
        let r = ui.add_enabled(
            second_off.is_none(),
            egui::Checkbox::new(&mut second, txt().second_opinion),
        );
        let r = match second_off {
            None if self.band_is_meant() => r.on_hover_text(txt().second_opinion_band_hint),
            None => r.on_hover_text(txt().second_opinion_tip),
            Some(why) => r.on_disabled_hover_text(own_line(why)),
        };
        if r.changed() {
            self.change(Setting::SecondOpinion(second));
        }
        // the decoders of a running band keep what they were started with: that comes before the other lines, which are about the next start
        let later = self
            .band_second_is_old()
            .then(|| txt().second_opinion_band.to_string());
        let second_note = later
            .or(second_off.map(|why| own_line(why).to_string()))
            .or_else(|| {
                let missing = self
                    .extra
                    .second_lm_file(self.exe_dir.as_deref(), &self.cwd)
                    .is_none();
                // while it is in force the standing line says what waits for it and what does not
                self.extra.second_opinion.then(|| match missing {
                    true => fill(
                        txt().second_opinion_no_lm,
                        &[&format!("models/{}", cw_engine::SECOND_LM_FILE)],
                    ),
                    false if self.band_is_meant() => txt().second_opinion_band_hint.to_string(),
                    false => txt().second_opinion_hint.to_string(),
                })
            });
        if let Some(note) = second_note {
            ui.add(egui::Label::new(egui::RichText::new(note).small().weak()).wrap());
        }
        // "wait longer, correct better" (T74.1b): conversations with one station only, on top of the two switches above; else it is greyed out with
        // the reason under it
        let later_off = self.later_sound_off_reason();
        let mut later = self.extra.later_sound;
        // without the files of the two switches it does nothing: their lines say what is missing
        let files = {
            let (exe, cwd) = (self.exe_dir.as_deref(), &self.cwd);
            self.extra.second_lm_file(exe, cwd).is_some()
                && self.extra.rolling_setup(exe, cwd) != crate::settings::RollingSetup::NoModel
        };
        let r = ui.add_enabled(
            later_off.is_none(),
            egui::Checkbox::new(&mut later, txt().later_sound),
        );
        let r = match later_off {
            None => r.on_hover_text(txt().later_sound_tip),
            Some(why) => r.on_disabled_hover_text(own_line(why)),
        };
        if r.changed() {
            self.change(Setting::LaterSound(later));
        }
        let note = match later_off {
            // one line under all the switches says it for RTTY
            _ if rtty => None,
            Some(why) => Some(why),
            // (also while it is off: who has nothing to hover with reads here what it costs and gains)
            None => files.then_some(txt().later_sound_tip),
        };
        if let Some(note) = note {
            ui.add(egui::Label::new(egui::RichText::new(note).small().weak()).wrap());
        }
        // the profile follows the work area of the bar: only what depends on the area is here. It can always be chosen, as on the page: the
        // contest is also the one of the exchange card and of the rules, which need no context
        ui.horizontal_wrapped(|ui| self.profile_controls(ui));
        for note in self.band_contest_notes() {
            ui.colored_label(self.theme.warn, note);
        }
        if let (Some(short), Some(full)) = (self.marks_note_short(), self.marks_note()) {
            ui.weak(short).on_hover_text(full);
        }
        self.advanced_section(ui, "adv-context", |app, ui| {
            let (lm, scp, cty) = (
                app.extra.lm_path.clone(),
                app.extra.scp_path.clone(),
                app.extra.cty_path.clone(),
            );
            ui.strong(txt().context_files);
            app.path_field(ui, txt().lm_path, lm, Setting::LmPath, PathField::Model);
            app.path_field(ui, txt().scp_path, scp, Setting::ScpPath, PathField::Scp);
            app.active_calls_row(ui);
            app.path_field(ui, txt().cty_path, cty, Setting::CtyPath, PathField::Cty);
            let (mut w, mut b, fixed) = app.context_weights();
            // the context of RTTY has weights of its own (T67.19)
            let why = if rtty {
                Some(txt().second_opinion_cw)
            } else {
                fixed.then_some(txt().context_rolling_fixed)
            };
            let (open, tip) = (why.is_none(), why.unwrap_or_default());
            ui.horizontal(|ui| {
                field_label(ui, txt().lm_weight);
                let r = ui
                    .add_enabled(open, decimal_drag(&mut w, 2).range(0.0..=5.0).speed(0.01))
                    .on_disabled_hover_text(tip);
                app.settings_editing |= r.dragged();
                if r.changed() {
                    app.change(Setting::LmWeight(w));
                }
                ui.label(txt().call_bonus);
                let r = ui
                    .add_enabled(open, decimal_drag(&mut b, 1).range(0.0..=20.0).speed(0.1))
                    .on_disabled_hover_text(tip);
                app.settings_editing |= r.dragged();
                if r.changed() {
                    app.change(Setting::CallBonus(b));
                }
            });
            // the reason stands under the row as well (a tooltip is not seen from the keyboard)
            if let Some(why) = why {
                let why = egui::RichText::new(why);
                ui.add(egui::Label::new(why.small().weak()).wrap());
            }
        });
    }

    /// Under the callsign database: the callsigns of ordinary traffic beside it (T67.68), or that their file cannot be used.
    fn active_calls_row(&self, ui: &mut egui::Ui) {
        use crate::bookinfo::{active_line, ActiveReport, BookReport};
        // without the database the list is not used, and the line about the marks says what is missing
        if !matches!(self.book_report, BookReport::Loaded { .. }) {
            return;
        }
        let Some(line) = active_line(txt(), &self.active_report, cw_engine::ACTIVE_CALLS_FOR_MANY)
        else {
            return;
        };
        let line = egui::RichText::new(line).small();
        match &self.active_report {
            ActiveReport::Unusable { path, error } => {
                let line = egui::Label::new(line.color(self.theme.warn)).wrap();
                let why = format!("{}: {error}", path.display());
                ui.add(line).on_hover_text(why);
            }
            _ => {
                ui.add(egui::Label::new(line.weak()).wrap());
            }
        }
    }

    /// All the settings of the waterfall (T39.3 to T39.22): the contrast and Auto, the brightness, the span, the direction,
    /// the look, the presets and the animation options. The Appearance tab and the waterfall's panel (T39.23) show the same
    /// rows, bound to the same settings.
    pub(crate) fn wf_settings(&mut self, ui: &mut egui::Ui) {
        let iq = self.wide_view_shown();
        ui.horizontal(|ui| {
            field_label(ui, txt().wf_range_label);
            let mut r = self.extra.wf_range_db;
            let resp = ui
                .add(
                    egui::Slider::new(&mut r, 25.0..=70.0)
                        .custom_formatter(|n, _| format!("{} dB", decimal_text(n, 1)))
                        .custom_parser(|s| parse_decimal(s.trim().trim_end_matches("dB"))),
                )
                .on_hover_text(txt().wf_range_tip);
            self.settings_editing |= resp.dragged();
            if resp.changed() {
                self.change(Setting::WfRange(r));
            }
            let mut auto = self.extra.wf_auto;
            if ui
                .checkbox(&mut auto, txt().wf_auto_label)
                .on_hover_text(txt().wf_auto_tip)
                .changed()
            {
                self.change(Setting::WfAuto(auto));
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, txt().wf_brightness_label);
            let mut b = self.extra.wf_brightness_pct;
            let resp = ui
                .add(
                    egui::Slider::new(&mut b, WF_BRIGHTNESS_RANGE.0..=WF_BRIGHTNESS_RANGE.1)
                        .suffix(" %"),
                )
                .on_hover_text(txt().wf_brightness_tip);
            self.settings_editing |= resp.dragged();
            if resp.changed() {
                self.change(Setting::WfBrightness(b));
            }
        });
        self.wf_plane_row(ui);
        // the settings of the audio waterfall do not apply to an IQ file: they stay in their places, inactive, with the reason
        self.wf_row_for_audio(ui, !iq, |this, ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().wf_span_label);
                let items = [
                    ("full", txt().wf_span_full.into()),
                    ("wide", txt().wf_span_wide.into()),
                    ("cw", txt().wf_span_cw.into()),
                ];
                let now = items
                    .iter()
                    .map(|(v, _)| *v)
                    .find(|v| Some(*v) == this.pressed_span()); // (none while the view is zoomed)
                if let Some(v) = crate::group::pick(ui, &items, now) {
                    this.change(Setting::WfSpan(v.into()));
                }
            });
        });
        ui.horizontal(|ui| {
            field_label(ui, txt().wf_orient_label);
            let items = [
                ("vertical", txt().wf_orient_vertical.into()),
                ("horizontal", txt().wf_orient_horizontal.into()),
            ];
            let now = items
                .iter()
                .map(|(v, _)| *v)
                .find(|v| *v == self.extra.wf_orient);
            if let Some(v) = crate::group::pick(ui, &items, now) {
                self.change(Setting::WfOrient(v.into()));
            }
        });
        // under the direction: it says where the letters stand (FUNC6.3, FUNC6.4)
        self.wf_row_for_audio(ui, !iq, |this, ui| {
            let mut letters = this.extra.wf_letters;
            if ui
                .checkbox(&mut letters, txt().wf_letters_label)
                .on_hover_text(txt().wf_letters_tip)
                .changed()
            {
                this.change(Setting::WfLetters(letters));
            }
        });
        self.wf_look_rows(ui);
    }

    /// A row of the audio waterfall's settings: drawn as it is for audio, inactive with the reason (and unchanged) while an IQ file
    /// is shown (T43.3c; the layout of the panel does not change).
    pub(crate) fn wf_row_for_audio(
        &mut self,
        ui: &mut egui::Ui,
        enabled: bool,
        add: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        if enabled {
            add(self, ui);
            return;
        }
        let r = ui.add_enabled_ui(false, |ui| add(self, ui));
        r.response.on_hover_text(txt().wide_na_iq);
    }

    /// The choice of the plane of the IQ view, mean or peaks: active while an IQ file is shown, else inactive and saying so.
    fn wf_plane_row(&mut self, ui: &mut egui::Ui) {
        let iq = self.wide_view_shown();
        let now = self
            .wide
            .as_ref()
            .map_or(cw_iq::pyramid::Plane::Mean, |w| w.wf.plane);
        let mut picked = None;
        let r = ui.add_enabled_ui(iq, |ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().wide_plane_label).on_hover_text(txt().wide_plane_tip);
                let items = [
                    (cw_iq::pyramid::Plane::Mean, txt().wide_plane_mean.into()),
                    (cw_iq::pyramid::Plane::Peak, txt().wide_plane_peak.into()),
                ];
                picked = crate::group::pick(ui, &items, Some(now));
            });
        });
        if !iq {
            r.response.on_hover_text(txt().wide_only_iq);
        }
        if let (Some(p), Some(w)) = (picked, self.wide.as_mut()) {
            w.wf.plane = p;
        }
    }

    /// The look, the ready sets and the animation options of the waterfall (T39.22).
    fn wf_look_rows(&mut self, ui: &mut egui::Ui) {
        let s = txt();
        let iq = self.wide_view_shown();
        ui.horizontal(|ui| {
            field_label(ui, s.wf_look_label);
            let now = self.extra.wf_look.clone();
            let shown = crate::waterfall_look::look_name(s, &now);
            let mut picked: Option<&'static str> = None;
            egui::ComboBox::from_id_salt("wf-look")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for l in crate::waterfall_look::LOOKS.iter() {
                        let name = crate::waterfall_look::look_name(s, l.id);
                        // the ridges are made for a few hundred rows; a file has thousands: the entry is there, inactive
                        let ridge = iq && l.id == "ridges";
                        let r = ui.add_enabled(!ridge, egui::Button::selectable(now == l.id, name));
                        let r = if ridge {
                            r.on_disabled_hover_text(s.wide_na_iq)
                        } else {
                            r
                        };
                        if r.clicked() {
                            picked = Some(l.id);
                        }
                    }
                });
            if let Some(id) = picked {
                self.change(Setting::WfLook(id.into()));
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, s.wf_preset_label);
            for preset in [
                crate::waterfall_look::Preset::Calm,
                crate::waterfall_look::Preset::Live,
                crate::waterfall_look::Preset::Crt,
            ] {
                if ui
                    .button(crate::waterfall_look::preset_name(s, preset))
                    .clicked()
                {
                    self.change(Setting::WfPreset(preset));
                }
            }
        });
        // U12: a group heading, not a field label: the plain text colour (the labels are dim), one point larger, space above
        // (the page: `.field.wf-anim > .field-name:first-child`)
        ui.add_space(WF_GROUP_GAP);
        ui.label(
            egui::RichText::new(s.wf_anim_head)
                .strong()
                .color(if self.theme.wf_amber.is_some() {
                    // night: the text and the labels are too close (1.4 : 1); the accent tells the heading apart
                    self.theme.call
                } else {
                    self.theme.text
                })
                .size(egui::TextStyle::Body.resolve(ui.style()).size + 1.0),
        );
        self.wf_row_for_audio(ui, !iq, |this, ui| {
            ui.horizontal(|ui| {
                field_label(ui, s.wf_scroll_label);
                let items = [
                    (true, s.wf_scroll_smooth.into()),
                    (false, s.wf_scroll_stepped.into()),
                ];
                if let Some(v) = crate::group::pick(ui, &items, Some(this.extra.wf_smooth_scroll)) {
                    this.change(Setting::WfSmoothScroll(v));
                }
            });
        });
        ui.horizontal(|ui| {
            field_label(ui, s.wf_image_label);
            let items = [
                (true, s.wf_image_smooth.into()),
                (false, s.wf_image_sharp.into()),
            ];
            if let Some(v) = crate::group::pick(ui, &items, Some(self.extra.wf_smooth_image)) {
                self.change(Setting::WfSmoothImage(v));
            }
        });
        self.wf_row_for_audio(ui, !iq, |this, ui| {
            ui.horizontal(|ui| {
                field_label(ui, s.wf_speed_label).on_hover_text(s.wf_speed_tip);
                let mut v = this.extra.wf_speed_now();
                let resp = ui.add(
                    egui::Slider::new(
                        &mut v,
                        crate::waterfall::SPEED_MIN..=crate::waterfall::SPEED_MAX,
                    )
                    .suffix(format!(" {}", s.wf_speed_unit)),
                );
                this.settings_editing |= resp.dragged();
                if resp.changed() {
                    this.change(Setting::WfSpeed(v));
                }
            });
        });
        self.wf_row_for_audio(ui, !iq, |this, ui| {
            ui.horizontal(|ui| {
                field_label(ui, s.wf_fade_label);
                let mut f = this.extra.wf_fade_pct;
                let resp = ui.add(egui::Slider::new(&mut f, 0..=100).suffix(" %"));
                this.settings_editing |= resp.dragged();
                if resp.changed() {
                    this.change(Setting::WfFade(f));
                }
            });
        });
        let mut bloom = self.extra.wf_bloom;
        if ui.checkbox(&mut bloom, s.wf_bloom_label).changed() {
            self.change(Setting::WfBloom(bloom));
        }
        self.wf_row_for_audio(ui, !iq, |this, ui| {
            let mut edge = this.extra.wf_edge_flash;
            if ui.checkbox(&mut edge, s.wf_edge_label).changed() {
                this.change(Setting::WfEdgeFlash(edge));
            }
        });
        // the labels: three levels (M66, T66.4; "callsign + points" is gone since the points are not shown, T66.12b); the old yes/no setting is read
        // until one is chosen
        let level = self.wf_label_level();
        let name = |l: LabelLevel| match l {
            LabelLevel::Off => s.wf_labels_off,
            LabelLevel::Call => s.wf_labels_call,
            LabelLevel::Full => s.wf_labels_full,
        };
        ui.horizontal(|ui| {
            field_label(ui, s.wf_labels_label);
            let mut picked = None;
            egui::ComboBox::from_id_salt("wf-labels")
                .selected_text(name(level))
                .show_ui(ui, |ui| {
                    for l in [LabelLevel::Off, LabelLevel::Call, LabelLevel::Full] {
                        if ui
                            .add(egui::Button::selectable(level == l, name(l)))
                            .clicked()
                        {
                            picked = Some(l);
                        }
                    }
                });
            if let Some(l) = picked {
                self.change(Setting::WfLabelLevel(l.as_str().to_string()));
            }
        });
    }

    fn tab_text(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            field_label(ui, txt().text_size);
            let mut size = self.extra.text_size_pt;
            if ui
                .add(
                    egui::DragValue::new(&mut size)
                        .range(TEXT_SIZE_RANGE.0..=TEXT_SIZE_RANGE.1)
                        .suffix(" pt"),
                )
                .changed()
            {
                self.change(Setting::TextSize(size));
            }
        });
        self.wf_settings(ui);
        ui.horizontal(|ui| {
            field_label(ui, txt().marking_label).on_hover_text(txt().marking_tip);
            let now = self.extra.marking();
            let items: Vec<(MarkingChoice, egui::WidgetText)> = MarkingChoice::PRESETS
                .into_iter()
                .map(|p| (p, p.label().into()))
                .collect();
            if let Some(p) = crate::group::pick(ui, &items, Some(now)) {
                self.change(Setting::Marking(p));
            }
            if now == MarkingChoice::Custom {
                let _ = ui.selectable_label(true, MarkingChoice::Custom.label());
            }
        });
        // B2: only the neural CW decoder in the single-signal mode has this scale of confidence; otherwise the switch is greyed out, and
        // the reason stands under it as a line of text (a tooltip is not seen from the keyboard or on a touch screen)
        let applicable = self.dim_applicable();
        let mut dim = self.extra.dim_low_confidence;
        let note = if applicable {
            txt().dim_hint
        } else {
            self.dim_inactive_reason()
        };
        if ui
            .add_enabled(applicable, egui::Checkbox::new(&mut dim, txt().dim_label))
            .on_hover_text(if applicable { txt().dim_tip } else { note })
            .on_disabled_hover_text(note)
            .changed()
        {
            self.change(Setting::DimLowConfidence(dim));
        }
        ui.add(egui::Label::new(egui::RichText::new(note).small().weak()).wrap());
        ui.horizontal(|ui| {
            field_label(ui, txt().alt_label);
            let items = [
                ("off", txt().alt_off.into()),
                ("hover", txt().alt_hover.into()),
                ("inline", txt().alt_inline.into()),
            ];
            let now = items
                .iter()
                .map(|(v, _)| *v)
                .find(|v| *v == self.extra.alternatives);
            if let Some(v) = crate::group::pick(ui, &items, now) {
                self.change(Setting::Alternatives(v.into()));
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, txt().theme_label);
            let items = [
                (ThemeChoice::Dark, txt().theme_dark.into()),
                (ThemeChoice::Light, txt().theme_light.into()),
                (ThemeChoice::System, txt().theme_system.into()),
                (ThemeChoice::Contrast, txt().theme_contrast.into()),
                (ThemeChoice::Night, txt().theme_night.into()),
            ];
            if let Some(c) = crate::group::pick(ui, &items, Some(self.extra.theme_choice())) {
                self.change(Setting::Theme(c.as_str().into()));
            }
        });
        let mut safe = self.extra.safe_colors;
        if ui
            .checkbox(&mut safe, txt().safe_colors_label)
            .on_hover_text(txt().safe_colors_tip)
            .changed()
        {
            self.change(Setting::SafeColors(safe));
        }
        ui.horizontal(|ui| {
            field_label(ui, txt().language_label);
            let cur = crate::strings::Lang::parse(&self.extra.language);
            // sixteen languages: a list, each in its own language
            egui::ComboBox::from_id_salt("language")
                .selected_text(cur.name())
                .show_ui(ui, |ui| {
                    for l in crate::strings::Lang::ALL {
                        if ui.selectable_label(l == cur, l.name()).clicked() && l != cur {
                            self.change(Setting::Language(l.code().into()));
                        }
                    }
                });
        });
        let mut times = self.extra.paragraph_timestamps;
        if ui.checkbox(&mut times, txt().text_time_label).changed() {
            self.change(Setting::ParagraphTimestamps(times));
        }
        let mut notes = self.extra.show_qso_notes;
        if ui
            .checkbox(&mut notes, txt().show_qso_notes)
            .on_hover_text(txt().show_qso_notes_tip)
            .changed()
        {
            self.change(Setting::ShowQsoNotes(notes));
        }
        let mut per = self.extra.per_channel_cards;
        if ui
            .checkbox(&mut per, txt().per_channel_cards)
            .on_hover_text(txt().per_channel_cards_tip)
            .changed()
        {
            self.change(Setting::PerChannelCards(per));
        }
        self.advanced_section(ui, "adv-text", |app, ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().uncertain_lt);
                let mut u = app.extra.uncertain_below;
                let r1 = ui
                    .add(threshold_drag(&mut u))
                    .on_hover_text(txt().uncertain_tip);
                if r1.changed() {
                    app.change(Setting::UncertainBelow(u));
                }
                let mut show = app.extra.show_unreadable;
                if ui.checkbox(&mut show, txt().unreadable_for).changed() {
                    app.change(Setting::ShowUnreadable(show));
                }
                let mut n = app.extra.unreadable_below;
                let r2 = ui
                    .add_enabled(app.extra.show_unreadable, threshold_drag(&mut n))
                    .on_hover_text(txt().unreadable_tip);
                if r2.changed() {
                    app.change(Setting::UnreadableBelow(n));
                }
                app.settings_editing |=
                    r1.dragged() || r1.has_focus() || r2.dragged() || r2.has_focus();
            });
            ui.horizontal(|ui| {
                field_label(ui, txt().history_label).on_hover_text(txt().history_tip);
                let mut n = app.extra.history_chars;
                let r = ui.add(
                    egui::DragValue::new(&mut n)
                        .range(HISTORY_CHARS_RANGE.0..=HISTORY_CHARS_RANGE.1)
                        .speed(50.0),
                );
                if r.changed() {
                    app.change(Setting::HistoryChars(n));
                }
            });
            ui.horizontal(|ui| {
                field_label(ui, txt().chips_max_label);
                let mut n = app.extra.chips_max;
                if ui
                    .add(egui::DragValue::new(&mut n).range(CHIPS_MAX_RANGE.0..=CHIPS_MAX_RANGE.1))
                    .changed()
                {
                    app.change(Setting::ChipsMax(n));
                }
                ui.label(txt().chip_fade_label)
                    .on_hover_text(txt().chip_fade_tip);
                let mut s = app.extra.chip_fade_s;
                if ui
                    .add(
                        egui::DragValue::new(&mut s)
                            .range(CHIP_FADE_RANGE.0..=CHIP_FADE_RANGE.1)
                            .speed(5.0),
                    )
                    .changed()
                {
                    app.change(Setting::ChipFade(s));
                }
            });
            ui.add_enabled_ui(app.extra.alternatives != "off", |ui| {
                ui.horizontal(|ui| {
                    field_label(ui, txt().alt_min_label);
                    let mut p = app.extra.alt_min_prob;
                    let r = ui.add(threshold_drag(&mut p));
                    app.settings_editing |= r.dragged();
                    if r.changed() {
                        app.change(Setting::AltMinProb(p));
                    }
                    ui.label(txt().alt_max_label);
                    let mut c = app.extra.alt_max_conf;
                    let r = ui.add(threshold_drag(&mut c));
                    app.settings_editing |= r.dragged();
                    if r.changed() {
                        app.change(Setting::AltMaxConf(c));
                    }
                });
            });
        });
        ui.separator();
        ui.strong(txt().shortcuts_heading);
        ui.label(crate::shortcuts::list_text(self.extra.tune_step_hz));
    }

    fn tab_mycall(&mut self, ui: &mut egui::Ui) {
        use crate::alert::AlertState;
        ui.horizontal(|ui| {
            field_label(ui, txt().my_call_label);
            let invalid = self.state.alert.state() == AlertState::Invalid;
            let mut call = self.extra.my_call.clone();
            let r = ui.add(
                egui::TextEdit::singleline(&mut call)
                    .hint_text(txt().my_call_hint)
                    .desired_width(110.0)
                    .text_color(if invalid {
                        self.theme.error
                    } else {
                        self.theme.text
                    }),
            );
            if r.changed() {
                self.change(Setting::MyCall(call));
            }
            if invalid {
                ui.colored_label(self.theme.error, txt().my_call_invalid);
            }
        });
        ui.weak(txt().my_call_help);
        let mut listen = self.extra.listen_only;
        if ui
            .checkbox(&mut listen, txt().listen_only)
            .on_hover_text(txt().listen_only_tip)
            .changed()
        {
            self.change(Setting::ListenOnly(listen));
        }
        ui.horizontal(|ui| {
            field_label(ui, txt().watch_label);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.watch_edit)
                    .hint_text(txt().watch_hint)
                    .desired_width(260.0),
            );
            if r.changed() {
                let list = crate::settings::parse_watch(&self.watch_edit);
                self.change(Setting::WatchCalls(list));
            }
        });
        ui.weak(txt().watch_help);
        if !self.watch_invalid.is_empty() {
            ui.colored_label(
                self.theme.error,
                fill(txt().watch_invalid, &[&self.watch_invalid.join(", ")]),
            );
        }
        ui.separator();
        let (mut near, mut partial, mut attention) = (
            self.extra.alert_near,
            self.extra.alert_partial,
            self.extra.alert_attention,
        );
        if ui.checkbox(&mut near, txt().alert_near_label).changed() {
            self.change(Setting::AlertNear(near));
        }
        if ui
            .checkbox(&mut partial, txt().alert_partial_label)
            .changed()
        {
            self.change(Setting::AlertPartial(partial));
        }
        if ui
            .checkbox(&mut attention, txt().alert_attention_label)
            .changed()
        {
            self.change(Setting::AlertAttention(attention));
        }
        ui.separator();
        let mut sound = self.extra.alert_sound;
        if ui.checkbox(&mut sound, txt().alert_sound_label).changed() {
            self.change(Setting::AlertSound(sound));
        }
        ui.add_enabled_ui(self.extra.alert_sound, |ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().alert_volume_label);
                let mut v = self.extra.alert_volume;
                let r = ui.add(
                    egui::Slider::new(&mut v, 0.0..=1.0)
                        .custom_formatter(|n, _| decimal_text(n, 2))
                        .custom_parser(parse_decimal),
                );
                self.settings_editing |= r.dragged();
                if r.changed() {
                    self.change(Setting::AlertVolume(v));
                }
                if ui.button(txt().alert_test).clicked() {
                    self.play_beep(OwnCallKind::Exact);
                }
            });
            ui.horizontal(|ui| {
                field_label(ui, txt().alert_device_label);
                let current = self
                    .extra
                    .alert_device
                    .clone()
                    .unwrap_or_else(|| txt().device_default.into());
                egui::ComboBox::from_id_salt("alert-device")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.extra.alert_device.is_none(),
                                txt().device_default,
                            )
                            .clicked()
                        {
                            self.change(Setting::AlertDevice(None));
                        }
                        for name in self.output_devices.clone() {
                            let on = self.extra.alert_device.as_deref() == Some(name.as_str());
                            if ui.selectable_label(on, &name).clicked() {
                                self.change(Setting::AlertDevice(Some(name)));
                            }
                        }
                    });
                if ui.button(txt().refresh).clicked() {
                    self.output_devices = cw_audio::list_output_devices().unwrap_or_default();
                }
            });
        });
        ui.weak(txt().alert_sound_help);
    }

    fn tab_session(&mut self, ui: &mut egui::Ui) {
        let (mut log, mut audio) = (self.extra.session_log, self.extra.session_audio);
        if ui
            .checkbox(&mut log, txt().session_log_label)
            .on_hover_text(txt().session_log_tip)
            .changed()
        {
            self.change(Setting::SessionLog(log));
        }
        if ui.checkbox(&mut audio, txt().session_audio_label).changed() {
            self.change(Setting::SessionAudio(audio));
        }
        ui.weak(fill(
            txt().session_audio_help,
            &[&self.extra.session_segment_min.to_string()],
        ));
        ui.separator();
        ui.horizontal(|ui| {
            field_label(ui, txt().session_dir_label);
            let mut dir = self.extra.session_dir.clone();
            let r = ui.add(
                egui::TextEdit::singleline(&mut dir)
                    .hint_text(txt().session_dir_hint)
                    .desired_width(300.0),
            );
            if r.changed() {
                self.change(Setting::SessionDir(dir));
            }
            if pathpicker::browse_button(ui, txt().browse, !self.dialog_open()) {
                let current = self.extra.session_dir.clone();
                self.open_path_dialog(ui.ctx(), PathField::SessionDir, &current);
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, txt().session_keep_label);
            let mut days = self.extra.session_keep_days;
            if ui
                .add(egui::DragValue::new(&mut days).range(0..=3650))
                .changed()
            {
                self.change(Setting::SessionKeepDays(days));
            }
        });
        ui.weak(txt().session_keep_help);
        self.advanced_section(ui, "adv-session", |app, ui| {
            ui.horizontal(|ui| {
                field_label(ui, txt().session_segment_label);
                let mut m = app.extra.session_segment_min;
                if ui
                    .add(
                        egui::DragValue::new(&mut m)
                            .range(SEGMENT_MIN_RANGE.0..=SEGMENT_MIN_RANGE.1),
                    )
                    .changed()
                {
                    app.change(Setting::SegmentMin(m));
                }
            });
        });
        ui.separator();
        ui.colored_label(self.theme.warn, txt().session_help);
    }

    /// Takes a port name chosen from the list: the same path as typing it and leaving the field.
    pub(crate) fn pick_tnc_port(&mut self, name: &str) {
        self.tnc_edit = name.trim().to_string();
        self.change(Setting::TncPort(self.tnc_edit.clone()));
    }

    /// The tab "Radio" (T40.5): the source of the radio's frequency, its address, what its display shows, the pitch, the waterfall axis.
    fn tab_radio(&mut self, ui: &mut egui::Ui) {
        let t = txt();
        ui.horizontal_wrapped(|ui| {
            ui.label(t.rig_source);
            for (v, label) in [
                ("off", t.rig_source_off),
                ("manual", t.rig_source_manual),
                ("rigctld", t.rig_source_rigctld),
                ("flrig", t.rig_source_flrig),
                ("n1mm", t.rig_source_n1mm),
            ] {
                if ui
                    .selectable_label(self.extra.rig_source == v, label)
                    .clicked()
                {
                    self.change(Setting::RigSource(v.into()));
                }
            }
        });
        let flrig = self.extra.rig_source == "flrig";
        if flrig || self.extra.rig_source == "rigctld" {
            ui.horizontal(|ui| {
                field_label(ui, t.rig_addr);
                let (edit, hint) = if flrig {
                    (
                        &mut self.rig_flrig_edit,
                        crate::settings::DEFAULT_FLRIG_ADDR,
                    )
                } else {
                    (&mut self.rig_addr_edit, crate::settings::DEFAULT_RIG_ADDR)
                };
                let r = ui.add(
                    egui::TextEdit::singleline(edit)
                        .hint_text(hint)
                        .desired_width(170.0),
                );
                if r.on_hover_text(t.rig_addr_tip).lost_focus() {
                    if flrig {
                        let a = self.rig_flrig_edit.trim().to_string();
                        self.change(Setting::RigFlrigAddr(a));
                        self.rig_flrig_edit = self.extra.rig_flrig_addr.clone();
                    } else {
                        let a = self.rig_addr_edit.trim().to_string();
                        self.change(Setting::RigAddr(a));
                        self.rig_addr_edit = self.extra.rig_addr.clone();
                    }
                }
            });
            let shown = if flrig {
                &self.extra.rig_flrig_addr
            } else {
                &self.extra.rig_addr
            };
            if !is_local_addr(shown) {
                ui.colored_label(self.theme.warn, t.rig_addr_remote);
            }
        }
        if self.extra.rig_source == "n1mm" {
            self.n1mm_rows(ui);
        }
        if self.extra.rig_source == "manual" {
            ui.horizontal(|ui| {
                field_label(ui, t.rig_manual);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.rig_manual_edit)
                        .hint_text("7030.0")
                        .desired_width(90.0),
                );
                if r.lost_focus() {
                    let hz = self
                        .rig_manual_edit
                        .trim()
                        .replace(',', ".")
                        .parse::<f64>()
                        .map_or(0.0, |k| k * 1000.0);
                    self.change(Setting::RigManualHz(hz));
                    self.rig_manual_edit = manual_text(self.extra.rig_manual_hz);
                }
            });
        }
        if self.extra.rig_source != "off" {
            ui.horizontal_wrapped(|ui| {
                ui.label(t.rig_display);
                for (v, label) in [
                    ("signal", t.rig_display_signal),
                    ("carrier", t.rig_display_carrier),
                ] {
                    if ui
                        .selectable_label(self.extra.rig_display == v, label)
                        .clicked()
                    {
                        self.change(Setting::RigDisplay(v.into()));
                    }
                }
            });
            ui.horizontal(|ui| {
                field_label(ui, t.rig_pitch);
                let mut v = self.extra.rig_pitch_hz;
                let (lo, hi) = crate::settings::RIG_PITCH_RANGE;
                if ui
                    .add(egui::DragValue::new(&mut v).range(lo..=hi).suffix(" Hz"))
                    .changed()
                {
                    self.change(Setting::RigPitch(v));
                }
            });
            let mut axis = self.extra.rig_axis_rf;
            if ui.checkbox(&mut axis, t.rig_axis_rf).changed() {
                self.change(Setting::RigAxisRf(axis));
            }
            let mut tune = self.extra.rig_tune;
            if ui
                .checkbox(&mut tune, t.rig_tune)
                .on_hover_text(t.rig_tune_tip)
                .changed()
            {
                self.change(Setting::RigTune(tune));
            }
            if tune && self.extra.rig_source == "n1mm" {
                ui.colored_label(self.theme.text_dim, t.rig_tune_n1mm_note);
            }
            let status = self.rig_status_text();
            // the rows of N1MM have said it already while there is no reading
            let said = self.extra.rig_source == "n1mm" && self.rig_reading().is_none();
            if !said {
                ui.separator();
                ui.label(status);
            }
        }
        self.ears_section(ui);
        self.spots_section(ui);
    }

    /// "Spots for the logger (telnet)" (M41, T41.4c): off by default; a logger connects to this computer's port as to a DX cluster.
    fn spots_section(&mut self, ui: &mut egui::Ui) {
        let t = txt();
        ui.add_space(8.0);
        ui.separator();
        ui.strong(t.spots_title);
        // the category note comes first: the operator reads it before the switch (dim while the switch is off, warning colour when on)
        let note = if self.extra.spots_enabled {
            self.theme.warn
        } else {
            self.theme.text_dim
        };
        ui.colored_label(note, t.spots_category);
        let mut on = self.extra.spots_enabled;
        if ui
            .checkbox(&mut on, t.spots_enable)
            .on_hover_text(t.spots_tip)
            .changed()
        {
            self.change(Setting::SpotsEnabled(on));
        }
        if !self.extra.spots_enabled {
            return;
        }
        ui.horizontal(|ui| {
            field_label(ui, t.spots_port);
            let r =
                ui.add(egui::TextEdit::singleline(&mut self.spots_port_edit).desired_width(60.0));
            if r.on_hover_text(t.spots_port_tip).lost_focus() {
                let port = self
                    .spots_port_edit
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(self.extra.spots_port);
                self.change(Setting::SpotsPort(port));
                self.spots_port_edit = self.extra.spots_port.to_string();
            }
        });
        ui.label(crate::strings::fill(
            t.spots_howto,
            &[&self.extra.spots_port.to_string()],
        ));
        if let Some(text) = self.spots_status_text() {
            let colour = self
                .spots_colour()
                .unwrap_or_else(|| ui.visuals().text_color());
            ui.colored_label(colour, text);
        }
        // no callsign: a button to the tab where it is entered
        if self.spots.is_none()
            && self.spots_error.is_none()
            && self.extra.my_call.trim().is_empty()
            && ui.button(t.tab_mycall).clicked()
        {
            self.settings_tab = SettingsTab::MyCall;
        }
        if self.spots_error.as_ref().is_some_and(|e| e.in_use) {
            ui.colored_label(
                self.theme.error,
                crate::strings::fill(t.spots_busy_help, &[&self.extra.spots_port.to_string()]),
            );
        }
        ui.label(t.spots_provisional);
    }

    /// The data from N1MM (FUNC2.3): the port, what to set in N1MM, what the program cannot learn this way, and what is coming.
    fn n1mm_rows(&mut self, ui: &mut egui::Ui) {
        let t = txt();
        ui.horizontal(|ui| {
            field_label(ui, t.n1mm_port);
            let r =
                ui.add(egui::TextEdit::singleline(&mut self.n1mm_port_edit).desired_width(60.0));
            if r.lost_focus() {
                let port = self.n1mm_port_edit.trim().parse::<u16>().ok();
                let port = port.filter(|p| *p >= crate::settings::SPOTS_PORT_MIN);
                self.change(Setting::N1mmPort(port.unwrap_or(self.extra.n1mm_port)));
                self.n1mm_port_edit = self.extra.n1mm_port.to_string();
            }
        });
        ui.label(fill(t.n1mm_howto, &[&self.extra.n1mm_port.to_string()]));
        ui.colored_label(self.theme.text_dim, t.n1mm_key_note);
        if let Some((text, bad)) = self.n1mm_status_text() {
            let colour = if self.n1mm_error.is_some() {
                self.theme.error
            } else if bad {
                self.theme.warn
            } else {
                self.theme.ok
            };
            ui.colored_label(colour, text);
        }
        if self.n1mm_error.as_ref().is_some_and(|(e, _)| e.in_use) {
            ui.label(t.n1mm_busy_help);
        }
        let (log, no_rig) = self.n1mm_log_texts();
        if let Some(w) = no_rig {
            ui.colored_label(self.theme.warn, w);
        }
        if let Some(l) = log {
            ui.label(l);
        }
        let mut follow = self.extra.n1mm_follow;
        let r = ui.checkbox(&mut follow, t.n1mm_follow);
        if r.on_hover_text(t.n1mm_follow_tip).changed() {
            self.change(Setting::N1mmFollow(follow));
        }
        let mut close = self.extra.n1mm_close;
        let r = ui.checkbox(&mut close, t.n1mm_close);
        if r.on_hover_text(t.n1mm_close_tip).changed() {
            self.change(Setting::N1mmClose(close));
        }
        if self.extra.rig_source != "n1mm" && ui.button(t.n1mm_use).clicked() {
            self.change(Setting::RigSource("n1mm".into()));
        }
    }

    fn tab_n1mm(&mut self, ui: &mut egui::Ui) {
        self.tnc_ports
            .refresh_if_stale(&crate::portlist::SystemPorts);
        // (the reason why a port does not open wraps: in one line it made the dialog wider than a small window, T67.51)
        ui.horizontal_wrapped(|ui| {
            field_label(ui, txt().tnc_port);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.tnc_edit)
                    .hint_text(txt().tnc_hint)
                    .desired_width(100.0),
            );
            let r = r.on_hover_text(txt().tnc_tip);
            if r.lost_focus() {
                let name = self.tnc_edit.trim().to_string();
                self.tnc_edit = name.clone();
                self.change(Setting::TncPort(name));
            }
            // one field: type the name, or pick it from the list of the ports found
            let mut picked = None;
            let list = ui.menu_button("▾", |ui| {
                for name in &self.tnc_ports.names {
                    if ui
                        .selectable_label(*name == self.extra.tnc_port, name)
                        .clicked()
                    {
                        picked = Some(name.clone());
                        ui.close();
                    }
                }
                if self.tnc_ports.names.is_empty() {
                    ui.weak(txt().tnc_ports_none);
                }
            });
            if list.response.clicked() {
                self.tnc_ports.refresh(&crate::portlist::SystemPorts);
            }
            list.response.on_hover_text(txt().tnc_port_list_tip);
            if let Some(name) = picked {
                self.pick_tnc_port(&name);
            }
            use crate::tnc::TncState;
            let state = self.tnc_state();
            let (text, color) = match &state {
                TncState::Off => (txt().tnc_state_off.to_string(), self.theme.text_dim),
                TncState::Disconnected => (
                    txt().tnc_state_disconnected.to_string(),
                    self.theme.text_dim,
                ),
                TncState::Connected(p) => (fill(txt().tnc_state_connected, &[p]), self.theme.ok),
                TncState::Error(e) => (
                    fill(txt().tnc_state_error, &[&truncate_chars(e, 60)]),
                    self.theme.error,
                ),
                TncState::WaitingForN1mm => (txt().tnc_waiting_word.to_string(), self.theme.warn),
                TncState::Waiting => (txt().tnc_state_closed.to_string(), self.theme.warn),
            };
            let label = ui.colored_label(color, format!("● {text}"));
            if let TncState::Error(e) = &state {
                label.on_hover_text(e);
            } else if state == TncState::WaitingForN1mm {
                label.on_hover_text(self.tnc_wait_hover().unwrap_or_default());
            } else {
                label.on_hover_text(txt().port_open);
            }
            // while the program retries by itself the button closes the port ("Disconnect"), it does not open it again
            let disconnect = matches!(
                state,
                TncState::Connected(_) | TncState::Waiting | TncState::WaitingForN1mm
            );
            let caption = if disconnect {
                txt().tnc_disconnect
            } else {
                txt().tnc_connect
            };
            if ui
                .add_enabled(state != TncState::Off, egui::Button::new(caption))
                .on_hover_text(txt().tnc_button_tip)
                .clicked()
            {
                if disconnect {
                    self.tnc_disconnect();
                } else {
                    self.tnc_connect();
                }
            }
        });
        if let Some(e) = &self.tnc_ports.failure {
            ui.colored_label(
                self.theme.text_dim,
                fill(txt().tnc_ports_failed, &[&truncate_chars(e, 60)]),
            );
        } else if self.tnc_ports.names.is_empty() {
            ui.colored_label(self.theme.text_dim, txt().tnc_ports_none);
        }
        if self.tnc_waiting() {
            // the explanation of the waiting state: what to do on the N1MM side
            if let Some(e) = &self.tnc_error {
                ui.colored_label(self.theme.warn, e);
            }
        }
        ui.separator();
        ui.label(txt().tnc_help);
        if self.mode != ModeChoice::Single {
            ui.colored_label(self.theme.warn, txt().tnc_single_only);
        } else if self.extra.second_opinion && self.second_off_reason().is_none() {
            ui.weak(txt().tnc_second);
        }
        ui.separator();
        let mut on = self.extra.n1mm_enabled;
        if ui
            .checkbox(&mut on, txt().n1mm_enable)
            .on_hover_text(txt().n1mm_tip)
            .changed()
        {
            self.change(Setting::N1mmEnabled(on));
        }
        if self.extra.n1mm_enabled {
            self.n1mm_rows(ui);
        }
    }
}

/// The profile controls of the context tab and the contest rule line.
impl CwApp {
    /// The context profile controls (M10): the profile, its format or callsign, and a reminder
    /// that stays visible when the profile is not the general one. Changes reach a running engine
    /// only when they are final: a menu choice at once, a typed callsign or file name when the
    /// field loses focus, and only if the value really changed.
    pub(crate) fn profile_controls(&mut self, ui: &mut egui::Ui) {
        let mut editing = false;
        match self.extra.profile {
            ProfileChoice::General => {
                ui.weak(txt().ctx_area_general);
            }
            ProfileChoice::Contest => {
                // the contest from the catalogue, or Custom (the exchange chosen by hand); the list shows the contests of the receiver
                // that is on (T52.8), and an entry already chosen of the other mode stays on it, marked with its mode
                let cur = self.extra.contest_id.clone();
                let mut chosen = None;
                ui.label(txt().contest_label);
                let r = egui::ComboBox::from_id_salt("contest")
                    .height(400.0)
                    .selected_text(self.contest_label(&cur))
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_empty(), txt().custom).clicked() {
                            chosen = Some(String::new());
                        }
                        for (id, label) in self.contest_list() {
                            if ui.selectable_label(cur == id, label).clicked() {
                                chosen = Some(id);
                            }
                        }
                    });
                if let Some(e) = &self.contests_error {
                    r.response.on_hover_text(fill(txt().catalogue_error, &[e]));
                }
                if let Some(id) = chosen {
                    self.extra.contest_id = id;
                }
                self.contest_rule_ui(ui);
            }
            ProfileChoice::Dx => {}
        }
        if self.extra.profile == ProfileChoice::Contest && self.extra.contest_id.is_empty() {
            {
                let ex = self.extra.exchange;
                egui::ComboBox::from_id_salt("exchange")
                    .selected_text(ex.label())
                    .show_ui(ui, |ui| {
                        for e in ExchangeChoice::ALL {
                            if ui.selectable_label(ex == e, e.label()).clicked() {
                                self.extra.exchange = e;
                            }
                        }
                    });
                if self.extra.exchange == ExchangeChoice::List {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.extra.exchange_list_path)
                            .hint_text(txt().list_file_hint)
                            .desired_width(140.0),
                    );
                    editing |= r.has_focus();
                    if pathpicker::browse_button(ui, txt().browse, !self.dialog_open()) {
                        let current = self.extra.exchange_list_path.clone();
                        self.open_path_dialog(ui.ctx(), PathField::ExchangeList, &current);
                    }
                }
            }
        }
        if self.extra.profile == ProfileChoice::Dx {
            {
                let valid = self.extra.dx_call.trim().is_empty()
                    || valid_call(&self.extra.dx_call.trim().to_uppercase());
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.extra.dx_call)
                        .hint_text(txt().dx_call_hint)
                        .desired_width(80.0)
                        .text_color(if valid {
                            self.theme.text
                        } else {
                            self.theme.error
                        }),
                );
                editing |= r.has_focus();
            }
        }
        if !editing {
            // normalise a finished callsign, then apply what really changed
            let call = self.extra.dx_call.trim().to_uppercase();
            if call != self.extra.dx_call {
                self.extra.dx_call = call;
            }
            self.sync_context();
        }
        self.ensure_profile_note();
        // (the reminder of the profile is in the top bar; it is not repeated here)
        if let Some((_, Some(w))) = &self.profile_note {
            ui.colored_label(self.theme.error, w);
        }
    }

    /// The mode of the receiver that is on, for the list of contests (T52.8).
    fn contest_receiver(&self) -> ContestMode {
        ContestMode::of_receiver(self.contest_uses_rtty())
    }

    /// The name of a contest as the list and the closed box show it: `Custom` for no id, the name with `unverified` and, for an entry of the
    /// other mode than the receiver that is on, `[CW]` or `[RTTY]` (T52.8).
    pub(crate) fn contest_label(&self, id: &str) -> String {
        match self.contest_entries.iter().find(|c| c.id == id) {
            Some(e) => {
                let mut name = e.name.clone();
                if !e.is_verified() {
                    name = format!("{name} {}", txt().unverified);
                }
                match e.mode_mark_for(self.contest_receiver()) {
                    Some(m) => format!("{name} [{m}]"),
                    None => name,
                }
            }
            None if id.is_empty() => txt().custom.into(),
            None => fill(txt().not_in_catalogue, &[id]),
        }
    }

    /// The contests the list shows (id and label): the entries of the receiver that is on, and the chosen one whatever its mode (T52.8), by name.
    pub(crate) fn contest_list(&self) -> Vec<(String, String)> {
        let receiver = self.contest_receiver();
        let chosen = self.extra.contest_id.trim();
        let mut listed: Vec<_> = self
            .contest_entries
            .iter()
            .filter(|e| e.listed_for(receiver, chosen))
            .collect();
        listed.sort_by_key(|e| e.name.to_lowercase());
        listed
            .into_iter()
            .map(|e| (e.id.clone(), self.contest_label(&e.id)))
            .collect()
    }

    /// What the rules of the chosen contest say about a CW decoder (T15.21).
    pub(crate) fn contest_rule_ui(&self, ui: &mut egui::Ui) {
        let Some(e) = self.contest_entry() else {
            return;
        };
        // every part on a row of its own (the sentence, the address, the date), as on the page: in the wrapped row of the
        // controls they would run into one text that breaks in the middle of a word or an address (L6-P4)
        ui.end_row();
        let of_rtty = e.mode == cw_lang::contest::ContestMode::Rtty
            && e.decoder_rule != cw_lang::contest::DecoderRule::Unknown;
        if self.contest_uses_rtty() && !of_rtty {
            // a rule about CW decoders is not shown as a rule of RTTY (L7-U6); some RTTY contests have one of their own
            ui.colored_label(self.theme.text_dim, txt().rule_rtty);
            return;
        }
        ui.colored_label(
            crate::rules::rule_color(e.decoder_rule, &self.theme),
            crate::rules::rule_text(e),
        );
        ui.end_row();
        if !e.decoder_rule_url().is_empty() {
            ui.label(
                egui::RichText::new(fill(txt().rule_source, &[e.decoder_rule_url()]))
                    .color(self.theme.text_dim),
            );
            ui.end_row();
        }
        ui.label(egui::RichText::new(crate::rules::rule_stamp(e)).color(self.theme.text_dim));
    }
}

/// Whether an address (`host:port`) is on this computer.
pub(crate) fn is_local_addr(addr: &str) -> bool {
    let host = match addr.trim().strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => addr.trim().rsplit_once(':').map_or(addr.trim(), |(h, _)| h),
    };
    host.eq_ignore_ascii_case("localhost") || host == "::1" || host.starts_with("127.")
}

/// The typed frequency as the field shows it: kHz with a tenth, empty for none.
pub(crate) fn manual_text(hz: f64) -> String {
    if hz > 0.0 {
        format!("{:.1}", hz / 1000.0)
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contest_list_follows_the_receiver_and_keeps_a_chosen_entry_of_the_other_mode() {
        let j = r#"{"version":1,"contests":[
          {"id":"a","name":"Alpha","exchange":{"zone":true},"source":"t","verified":"2026-12-01"},
          {"id":"b","name":"Bravo","mode":"rtty","exchange":{"zone":true},"source":"t","verified":"2026-12-01"}]}"#;
        let cat = cw_lang::contest::Catalogue::from_json(j, std::path::Path::new(".")).unwrap();
        let mut app = crate::app::CwApp::with_settings(
            Settings::default(),
            cw_testkit::temp_dir().join(format!("cw-contest-list-{}.json", std::process::id())),
        );
        app.contest_entries = cat.entries;
        let ids = |app: &crate::app::CwApp| -> Vec<String> {
            app.contest_list().into_iter().map(|x| x.0).collect()
        };
        // CW receiver: the CW contests only
        app.extra.rtty_enabled = false;
        assert_eq!(ids(&app), ["a"]);
        // RTTY receiver: the RTTY contests only
        app.extra.rtty_enabled = true;
        assert_eq!(ids(&app), ["b"]);
        // a CW contest chosen before the switch stays chosen, stays on the list and is marked
        app.extra.contest_id = "a".into();
        assert_eq!(ids(&app), ["a", "b"]);
        assert_eq!(app.contest_label("a"), "Alpha [CW]");
        assert_eq!(app.contest_label("b"), "Bravo");
        assert_eq!(app.extra.contest_id, "a", "the setting is not touched");
        // the list goes by name, not by the order of the file
        app.contest_entries.reverse();
        assert_eq!(ids(&app), ["a", "b"]);
        // and back: the mark is gone
        app.extra.rtty_enabled = false;
        assert_eq!(app.contest_label("a"), "Alpha");
        assert_eq!(ids(&app), ["a"]);
    }

    #[test]
    fn choosing_the_horizontal_direction_narrows_a_whole_band_span_to_wide_cw() {
        let mut s = Settings::default();
        assert_eq!(s.wf_span, "full");
        assert!(apply_setting(
            &mut s,
            Setting::WfOrient("horizontal".into())
        ));
        assert_eq!(
            s.wf_span, "wide",
            "the whole band is not the starting span of the horizontal view"
        );
        // a span the user chose is kept
        assert!(apply_setting(&mut s, Setting::WfSpan("cw".into())));
        assert!(apply_setting(&mut s, Setting::WfOrient("vertical".into())));
        assert!(apply_setting(
            &mut s,
            Setting::WfOrient("horizontal".into())
        ));
        assert_eq!(s.wf_span, "cw");
    }

    #[test]
    fn the_waterfall_speed_is_stored_between_one_and_31_columns_a_second() {
        // T38.16: the default is 8 columns a second (FUNC6.3; it was 4); the setting takes 1 to 31 (T39.64) and a file with a wrong value is clamped
        // the horizontal picture: the speed of its direction (D-4)
        let mut s = Settings {
            wf_orient: "horizontal".into(),
            ..Settings::default()
        };
        assert_eq!(s.wf_speed, crate::settings::WF_SPEED_DEFAULT);
        assert_eq!(s.wf_speed, 8);
        assert!(apply_setting(&mut s, Setting::WfSpeed(4)));
        assert_eq!(s.wf_speed, 4);
        assert!(apply_setting(&mut s, Setting::WfSpeed(0)));
        assert_eq!(s.wf_speed, 1);
        assert!(apply_setting(&mut s, Setting::WfSpeed(24)));
        assert_eq!(s.wf_speed, 24, "the range reaches 31 (T39.64)");
        assert!(apply_setting(&mut s, Setting::WfSpeed(99)));
        assert_eq!(s.wf_speed, 31);
        s.wf_speed = 40;
        assert_eq!(s.sanitized().wf_speed, 31);
    }

    /// T39.66: the vertical waterfall starts at 16 rows a second; a settings file that has a speed keeps it, one that has none gets 16.
    #[test]
    fn the_vertical_speed_default_is_16_and_a_stored_speed_stays() {
        assert_eq!(crate::settings::WF_SPEED_V_DEFAULT, 16);
        let none: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(none.wf_speed_v, 16);
        let stored: Settings = serde_json::from_str(r#"{"wf_speed_v":8}"#).unwrap();
        assert_eq!(stored.wf_speed_v, 8);
        assert_eq!(stored.sanitized().wf_speed_v, 8);
    }

    /// D-4: the vertical waterfall has its own speed (default 16 rows a second since T39.66); the speed of one direction does not change
    /// the other, and the setting shows the speed of the direction on the screen.
    #[test]
    fn each_direction_keeps_its_own_waterfall_speed() {
        let mut s = Settings::default();
        assert_eq!(s.wf_orient, "vertical");
        assert_eq!(s.wf_speed_now(), crate::settings::WF_SPEED_V_DEFAULT);
        assert!(apply_setting(&mut s, Setting::WfSpeed(3)));
        assert_eq!(
            (s.wf_speed, s.wf_speed_v),
            (8, 3),
            "the vertical speed changed"
        );
        assert!(apply_setting(
            &mut s,
            Setting::WfOrient("horizontal".into())
        ));
        assert_eq!(s.wf_speed_now(), 8, "the horizontal speed is the default");
        assert!(apply_setting(&mut s, Setting::WfSpeed(6)));
        assert_eq!((s.wf_speed, s.wf_speed_v), (6, 3));
        assert!(apply_setting(&mut s, Setting::WfOrient("vertical".into())));
        assert_eq!(s.wf_speed_now(), 3, "back to the vertical speed");
        s.wf_speed_v = 40;
        assert_eq!(s.sanitized().wf_speed_v, 31);
    }

    /// FUNC6.3: the letters on the waterfall are on until they are switched off, and the setting is one of the picture.
    #[test]
    fn the_letters_on_the_waterfall_are_a_setting_that_is_on() {
        let mut s = Settings::default();
        assert!(s.wf_letters);
        assert!(apply_setting(&mut s, Setting::WfLetters(false)));
        assert!(!s.wf_letters && !s.clone().sanitized().wf_letters);
        assert!(
            !apply_setting(&mut s, Setting::WfLetters(false)),
            "no change"
        );
    }

    /// T48.13: the Context tab shows the language model weight and the bonus for a known callsign that the engine gets. While "revise
    /// as it goes" is in force and its model is there, both are fixed, whatever the settings hold.
    #[test]
    fn the_context_tab_shows_the_weight_and_the_bonus_that_the_engine_gets() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-weights-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.exe_dir = None;
        app.cwd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
        app.model = Some(std::path::PathBuf::from("models/cw-v1-s-v7"));
        app.lm_available = true;
        app.extra.context = true;
        app.extra.context_rolling = true;
        app.extra.profile = ProfileChoice::General;
        (app.extra.lm_weight, app.extra.call_bonus) = (0.45, 7.5);
        let shown = |app: &CwApp| {
            let engine = app.extra.context_config(None, &app.cwd).unwrap();
            let (weight, bonus, fixed) = app.context_weights();
            assert_eq!((weight, bonus), (engine.lm_weight, engine.call_bonus));
            (weight, bonus, fixed)
        };
        let of_the_engine = (cw_engine::ROLLING_LM_WEIGHT, cw_engine::ROLLING_CALL_BONUS);
        assert_eq!(shown(&app), (of_the_engine.0, of_the_engine.1, true));
        let texts = context_tab_texts(&mut app);
        let has = |texts: &[String], t: &str| texts.iter().any(|x| x == t);
        assert!(has(&texts, txt().context_rolling_fixed), "{texts:?}");
        let (weight, bonus) = (decimal_text(0.2, 2), decimal_text(4.0, 1));
        assert!(has(&texts, &weight) && has(&texts, &bonus), "{texts:?}");
        // the switch off, or a contest area: the values of the settings, open to changes
        app.extra.context_rolling = false;
        assert_eq!(shown(&app), (0.45, 7.5, false));
        let texts = context_tab_texts(&mut app);
        assert!(!has(&texts, txt().context_rolling_fixed), "{texts:?}");
        let (weight, bonus) = (decimal_text(0.45, 2), decimal_text(7.5, 1));
        assert!(has(&texts, &weight) && has(&texts, &bonus), "{texts:?}");
        app.extra.context_rolling = true;
        app.extra.profile = ProfileChoice::Contest;
        assert_eq!(shown(&app), (0.45, 7.5, false));
        // the ragchew model is missing: the standard model with the values of the settings, and the tab says where the file belongs
        app.extra.profile = ProfileChoice::General;
        std::fs::create_dir_all(d.join("models")).unwrap();
        std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
        app.cwd = d.clone();
        assert_eq!(shown(&app), (0.45, 7.5, false));
        let texts = context_tab_texts(&mut app);
        let missing = format!("models/{}", cw_engine::ROLLING_LM_FILE);
        assert!(texts.iter().any(|x| x.contains(&missing)), "{texts:?}");
        // the model is there and the word list is not: the values of the engine, and the folder of the list
        std::fs::write(d.join(&missing), "{}").unwrap();
        assert_eq!(shown(&app), (of_the_engine.0, of_the_engine.1, true));
        let texts = context_tab_texts(&mut app);
        let missing = format!("data/{}", cw_engine::ROLLING_WORDS_FILE);
        assert!(texts.iter().any(|x| x.contains(&missing)), "{texts:?}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// T67.7: the Context tab has the switch of the second opinion after "Revise as it goes"; greyed out it says why, and a missing character
    /// model has its line under it; the change goes into the settings.
    #[test]
    fn the_context_tab_has_the_second_opinion_switch_with_its_reasons() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-second-tab-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.exe_dir = None;
        app.cwd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
        app.model = Some(std::path::PathBuf::from("models/cw-v1-s-v7"));
        app.lm_available = true;
        app.extra.context = true;
        app.extra.second_opinion = true;
        let has = |texts: &[String], t: &str| texts.iter().any(|x| x == t);
        let texts = context_tab_texts(&mut app);
        assert!(has(&texts, txt().second_opinion), "{texts:?}");
        let rolling = texts.iter().position(|x| x == txt().context_rolling);
        let second = texts.iter().position(|x| x == txt().second_opinion);
        assert!(rolling < second, "after Revise as it goes: {texts:?}");
        // in force: no reason, no missing line, but what waits for it and what does not; switched off by the person: nothing of it
        assert!(
            !has(&texts, txt().context_rolling_needs_context),
            "{texts:?}"
        );
        let missing = format!("models/{}", cw_engine::SECOND_LM_FILE);
        let no_lm = fill(txt().second_opinion_no_lm, &[&missing]);
        assert!(!has(&texts, &no_lm), "{texts:?}");
        assert!(has(&texts, txt().second_opinion_hint), "{texts:?}");
        app.extra.second_opinion = false;
        let texts = context_tab_texts(&mut app);
        assert!(!has(&texts, txt().second_opinion_hint), "{texts:?}");
        app.extra.second_opinion = true;
        // the context off: the reason of the context
        app.extra.context = false;
        let texts = context_tab_texts(&mut app);
        assert!(
            has(&texts, txt().context_rolling_needs_context),
            "{texts:?}"
        );
        // the context on but not usable
        app.extra.context = true;
        app.lm_available = false;
        let texts = context_tab_texts(&mut app);
        assert!(has(&texts, txt().context_rolling_inactive), "{texts:?}");
        app.lm_available = true;
        // RTTY: a reason of its own in place of the standing line
        app.extra.rtty_enabled = true;
        let texts = context_tab_texts(&mut app);
        assert!(has(&texts, txt().context_rtty), "{texts:?}");
        assert!(!has(&texts, txt().second_opinion_hint), "{texts:?}");
        app.extra.rtty_enabled = false;
        // the character model is missing: a weak line with the place of the file, the switch stays usable
        std::fs::create_dir_all(d.join("models")).unwrap();
        std::fs::write(d.join("models/lm-v1.json"), "{}").unwrap();
        app.cwd = d.clone();
        let texts = context_tab_texts(&mut app);
        assert!(!has(&texts, &no_lm), "{texts:?}");
        std::fs::remove_file(d.join("models/lm-v1.json")).unwrap();
        std::fs::write(d.join("models/other.json"), "{}").unwrap();
        app.extra.lm_path = "models/other.json".into();
        let texts = context_tab_texts(&mut app);
        assert!(has(&texts, &no_lm), "{texts:?}");
        assert!(!has(&texts, txt().second_opinion_hint), "{texts:?}");
        assert!(!has(&texts, txt().second_opinion_band), "{texts:?}");
        // the switch of the person is a setting of its own
        let mut s = Settings::default();
        assert!(apply_setting(&mut s, Setting::SecondOpinion(false)));
        assert!(!s.second_opinion);
        assert!(!apply_setting(&mut s, Setting::SecondOpinion(false)));
        std::fs::remove_dir_all(&d).ok();
    }

    /// T74.1b: "wait longer, correct better" stands under the second opinion; where it cannot work it is greyed out with the reason under it.
    #[test]
    fn the_context_tab_has_the_switch_of_later_sound_with_its_reasons() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-later-tab-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.exe_dir = None;
        app.cwd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
        app.model = Some(std::path::PathBuf::from("models/cw-v1-s-v7"));
        app.lm_available = true;
        app.extra.profile = ProfileChoice::General;
        app.mode = ModeChoice::Single;
        let count = |app: &mut CwApp, line: &str| {
            let texts = context_tab_texts(app);
            texts.iter().filter(|t| *t == line).count()
        };
        let texts = context_tab_texts(&mut app);
        let place = |t: &str| texts.iter().position(|x| x == t).unwrap();
        assert!(place(txt().second_opinion) < place(txt().later_sound));
        // off by default, and a click switches it on; the line under it says what it does before and after that (T67.50)
        assert_eq!(app.later_sound_off_reason(), None);
        assert!(!app.extra.later_sound);
        assert_eq!(count(&mut app, txt().later_sound_tip), 1);
        click_text(&mut app, txt().later_sound);
        assert!(app.extra.later_sound);
        assert_eq!(count(&mut app, txt().later_sound_tip), 1);
        // what it needs is off, or more than one station: the reason, and a click does nothing
        let refuses = |app: &mut CwApp, why: &'static str| {
            assert_eq!(app.later_sound_off_reason(), Some(why));
            assert!(count(app, why) >= 1, "{why}");
            click_text(app, txt().later_sound);
            assert!(app.extra.later_sound, "{why}");
        };
        app.extra.second_opinion = false;
        refuses(&mut app, txt().later_sound_needs);
        app.extra.second_opinion = true;
        app.extra.context_rolling = false;
        refuses(&mut app, txt().later_sound_needs);
        app.extra.context_rolling = true;
        app.mode = ModeChoice::Multi;
        refuses(&mut app, txt().later_sound_single);
        app.mode = ModeChoice::Single;
        app.extra.profile = ProfileChoice::Contest;
        refuses(&mut app, txt().context_rolling_general_only);
        app.extra.profile = ProfileChoice::General;
        app.extra.workspace = "learn".into();
        refuses(&mut app, txt().context_rolling_general_only);
        let live = |app: &CwApp| app.extra.context_config(None, &app.cwd).unwrap();
        assert!(!live(&app).second.unwrap().later_sound);
        app.extra.workspace = "ragchew".into();
        assert!(live(&app).second.unwrap().later_sound);
        app.extra.context = false;
        refuses(&mut app, txt().context_rolling_needs_context);
        // a missing model: no line that says what it does
        app.extra.context = true;
        assert_eq!(count(&mut app, txt().later_sound_tip), 1);
        app.cwd = d.clone();
        assert_eq!(count(&mut app, txt().later_sound_tip), 0);
        std::fs::remove_dir_all(&d).ok();
    }

    /// T67.19: in RTTY the switches of the Context tab are greyed out with the reason (RTTY has a switch of its own in the Decoder tab), and
    /// the contest of the exchange card can be chosen whatever the context of CW is.
    #[test]
    fn in_rtty_the_context_tab_keeps_the_contest_and_greys_out_the_switches_of_cw() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-rtty-tab-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.exe_dir = None;
        app.cwd = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
        app.model = Some(std::path::PathBuf::from("models/cw-v1-s-v7"));
        app.lm_available = true;
        let switches = |app: &CwApp| {
            (
                app.extra.context,
                app.extra.context_rolling,
                app.extra.second_opinion,
                app.extra.later_sound,
            )
        };
        let labels = [
            txt().context,
            txt().context_rolling,
            txt().second_opinion,
            txt().later_sound,
        ];
        // the Ragchew area: every click works in CW and none in RTTY
        app.extra.profile = ProfileChoice::General;
        for (rtty, works) in [(false, true), (true, false)] {
            app.extra.rtty_enabled = rtty;
            for (i, label) in labels.into_iter().enumerate() {
                app.extra.context = true;
                app.extra.context_rolling = true;
                app.extra.second_opinion = true;
                app.extra.later_sound = true;
                click_text(&mut app, label);
                let want: [bool; 4] = std::array::from_fn(|k| !(works && k == i));
                assert_eq!(<[bool; 4]>::from(switches(&app)), want, "{rtty} {label}");
            }
        }
        // the reason stands under the switches, in every area and whatever the context of CW is
        for profile in [
            ProfileChoice::General,
            ProfileChoice::Contest,
            ProfileChoice::Dx,
        ] {
            for context in [true, false] {
                app.extra.profile = profile;
                app.extra.context = context;
                let texts = context_tab_texts(&mut app);
                // (one line for the switches, T67.33a; the weights of the context, which RTTY does not use, have the reason of theirs)
                let count = |line: &str| texts.iter().filter(|t| *t == line).count();
                assert_eq!(count(txt().context_rtty), 1, "{texts:?}");
                assert_eq!(count(txt().second_opinion_cw), 1, "{texts:?}");
                // the Ragchew area says where the contest is chosen, the others do not need it
                let general = profile == ProfileChoice::General;
                assert_eq!(count(txt().ctx_area_general), usize::from(general));
                assert!(!texts
                    .iter()
                    .any(|t| t == txt().context_rolling_general_only));
            }
        }
        // the contest is the one of the exchange card: its list opens in both, also with the context switched off and with the classic decoder
        let entry = |id: &str, mode| cw_lang::contest::ContestEntry {
            mode,
            id: id.into(),
            name: id.into(),
            exchange: cw_lang::ExchangeFormat::RstAny,
            source: "https://x".into(),
            verified: Some("2026-12-26".into()),
            notes: String::new(),
            decoder_rule: cw_lang::contest::DecoderRule::Assisted,
            decoder_rule_note: String::new(),
            decoder_rule_source: String::new(),
            decoder_rule_kind: None,
            decoder_rule_date: None,
        };
        app.contest_entries = vec![
            entry("Alpha", cw_lang::contest::ContestMode::Cw),
            entry("Beta", cw_lang::contest::ContestMode::Cw),
            entry("Gamma", cw_lang::contest::ContestMode::Rtty),
            entry("Delta", cw_lang::contest::ContestMode::Rtty),
        ];
        app.extra.profile = ProfileChoice::Contest;
        for decoder in [DecoderChoice::NeuralSmall, DecoderChoice::Classic] {
            app.decoder_by_mode = [decoder; 2];
            for (rtty, context, chosen, other) in [
                (true, false, "Gamma", "Delta"),
                (true, true, "Gamma", "Delta"),
                (false, true, "Alpha", "Beta"),
                (false, false, "Alpha", "Beta"),
            ] {
                app.extra.rtty_enabled = rtty;
                app.extra.context = context;
                app.extra.contest_id = chosen.into();
                let after = click_text(&mut app, chosen);
                let what = format!("{decoder:?}, rtty {rtty}, context {context}");
                assert!(after.iter().any(|t| t == other), "{what}: {after:?}");
            }
        }
        std::fs::remove_dir_all(&d).ok();
    }

    /// Clicks on `label` in the Context tab and returns the texts drawn after it.
    fn click_text(app: &mut CwApp, label: &str) -> Vec<String> {
        click_in(app, label, |app, ui| app.tab_context(ui))
    }

    /// Clicks on `label` in what `draw` draws and returns the texts drawn after it.
    fn click_in(
        app: &mut CwApp,
        label: &str,
        draw: impl Fn(&mut CwApp, &mut egui::Ui),
    ) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut texts: Vec<(String, egui::Rect)> = Vec::new();
        let mut at = None;
        // two frames to settle, the pointer over the text, pressed, released, and two frames for what opens
        for step in 0..7 {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            let events = match (step, at) {
                (2, Some(p)) => vec![egui::Event::PointerMoved(p)],
                (3, Some(p)) => vec![button(p, true)],
                (4, Some(p)) => vec![button(p, false)],
                _ => Vec::new(),
            };
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| draw(app, ui));
            out.textures_delta.clear();
            texts = (out.shapes.iter())
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
            if step == 1 {
                at = texts
                    .iter()
                    .find(|(t, _)| t == label)
                    .map(|(_, r)| r.center());
                assert!(at.is_some(), "{label} is not drawn: {texts:?}");
            }
        }
        texts.into_iter().map(|(t, _)| t).collect()
    }

    /// R2 of version 0.0.8: whoever had "Also decode RTTY" on in v0.0.7 is told that it is gone, until "Band" has been told what to read or a
    /// run has shown the note.
    #[test]
    fn whoever_had_also_decode_rtty_on_is_told_that_it_is_gone() {
        let note = txt().band_no_both;
        let old: crate::sdr::SdrSettings =
            serde_json::from_str(r#"{"mode":"band","rtty":true}"#).unwrap();
        let mut app = band_app("no-both");
        let told = |app: &CwApp| app.band_contest_notes().contains(&note);
        let written = |app: &CwApp| {
            let s = serde_json::to_string(&app.extra.sdr).unwrap();
            s.contains(r#""rtty""#)
        };
        assert!(!told(&app) && !written(&app), "a new file");
        let again = |app: &mut CwApp| {
            app.extra.sdr.had_both = old.had_both;
            app.extra.sdr.band_rtty = false;
            assert!(told(app) && written(app));
        };
        // over the table of a stopped band the bar and Ctrl+Y say what the next Start reads
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        app.stop_band();
        app.band_ui.stopped = true; // (no signal in so short a run, so no table by itself)
        assert!(app.band_is_next());
        // what ends it: every way of saying what "Band" reads, also of saying what it reads already
        type Choice<'a> = (&'a str, Box<dyn Fn(&mut CwApp)>);
        let settings = |name: &'static str| -> Box<dyn Fn(&mut CwApp)> {
            Box::new(move |app: &mut CwApp| {
                click_in(app, name, |app, ui| app.tab_sdr(ui));
            })
        };
        let bar: Box<dyn Fn(&mut CwApp)> = Box::new(|app: &mut CwApp| {
            click_in(app, txt().mode_rtty, |app, ui| app.top_bar(ui));
        });
        let choices: [Choice; 4] = [
            ("Ctrl+Y", Box::new(CwApp::toggle_rtty)),
            ("CW in the settings, chosen already", settings("CW")),
            ("RTTY in the settings", settings("RTTY")),
            ("RTTY in the bar", bar),
        ];
        for (what, choose) in &choices {
            again(&mut app);
            choose(&mut app);
            app.extra.sdr.band_rtty = false;
            assert!(!told(&app) && !written(&app), "{what}");
        }
        // the lit button of the bar
        app.extra.sdr.had_both = true;
        app.extra.sdr.band_rtty = true;
        click_in(&mut app, txt().mode_rtty, |app, ui| app.top_bar(ui));
        assert!(app.extra.sdr.band_rtty && !app.extra.sdr.had_both);
        // an RTTY contest is told first
        let j = r#"{"version":1,"contests":[{"id":"r","name":"Romeo","mode":"rtty","exchange":{"zone":true},"source":"t","verified":"2026-12-01"}]}"#;
        let cat = cw_lang::contest::Catalogue::from_json(j, std::path::Path::new(".")).unwrap();
        app.contest_entries = cat.entries;
        app.extra.contest_id = "r".into();
        again(&mut app);
        assert_eq!(app.band_contest_notes(), [txt().band_rtty_contest, note]);
        app.extra.contest_id.clear();
        // it stands in the bar of a CW run, which Start does not end and Stop does
        again(&mut app);
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        let strip = crate::band_ui::texts_of(1600.0, |ui| app.band_strip(ui));
        assert!(strip.iter().any(|t| t == note), "{strip:?}");
        app.stop_band();
        assert!(!told(&app) && !written(&app), "seen in a run");
        // a run that read RTTY could not show it
        app.extra.sdr.had_both = true;
        app.extra.sdr.band_rtty = true;
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        app.stop_band();
        assert!(app.extra.sdr.had_both);
    }

    /// T67.16: while the second opinion is in force the N1MM tab says that N1MM gets the first reading.
    #[test]
    fn the_n1mm_tab_says_which_reading_n1mm_gets() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-n1mm-second-{}", std::process::id()));
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.decoder_by_mode = [DecoderChoice::NeuralSmall; 2];
        app.model = Some(std::path::PathBuf::from("models/cw-v1-s-v7"));
        app.lm_available = true;
        app.extra.context = true;
        app.extra.second_opinion = true;
        let said = |app: &mut CwApp| {
            let texts = tab_texts(app, |app, ui| app.tab_n1mm(ui));
            assert!(texts.iter().any(|t| t == txt().tnc_help), "{texts:?}");
            texts.iter().any(|t| t == txt().tnc_second)
        };
        assert!(said(&mut app));
        app.mode = ModeChoice::Multi;
        assert!(!said(&mut app), "it gets nothing");
        app.mode = ModeChoice::Single;
        app.extra.second_opinion = false;
        assert!(!said(&mut app), "switched off");
        app.extra.second_opinion = true;
        app.extra.rtty_enabled = true;
        assert!(!said(&mut app), "RTTY has none");
        std::fs::remove_dir_all(&d).ok();
    }

    /// The texts of the Context tab with its "Advanced" section open, as drawn.
    fn context_tab_texts(app: &mut CwApp) -> Vec<String> {
        app.advanced_open = true;
        tab_texts(app, |app, ui| app.tab_context(ui))
    }

    /// The texts that `tab` draws.
    fn tab_texts(app: &mut CwApp, tab: impl Fn(&mut CwApp, &mut egui::Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| tab(app, ui));
        out.textures_delta.clear();
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        };
        out.shapes.iter().filter_map(text).collect()
    }

    /// T62.3: a path row (label, field and "Browse") is two lines high, not the whole height that was left of the window.
    #[test]
    fn a_path_row_takes_the_height_of_its_lines_only() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-pathrow-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut app = CwApp::with_settings(Settings::default(), dir.join("settings.json"));
        let ctx = egui::Context::default();
        crate::glyphs::install(&ctx);
        let mut height = 0.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                let top = ui.cursor().top();
                app.path_field(
                    ui,
                    "Language model",
                    "models/lm-v1.json".to_string(),
                    Setting::LmPath,
                    PathField::Model,
                );
                height = ui.cursor().top() - top;
            },
        );
        out.textures_delta.clear();
        assert!(
            height > 10.0 && height < 80.0,
            "the row is {height} points high"
        );
    }

    #[test]
    fn the_settings_close_button_is_in_the_top_right_corner_on_a_small_window() {
        // T38.15: on 1024x600 and on a larger window the close button sits at the top right of the dialog, not on the
        // middle of the heading row
        for (w, h) in [(1024.0_f32, 600.0_f32), (1280.0, 800.0)] {
            let dir = cw_testkit::temp_dir()
                .join(format!("cw-app-settings-close-{}", std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            let mut app = CwApp::with_settings(Settings::default(), dir.join("settings.json"));
            app.settings_open = true;
            let ctx = egui::Context::default();
            crate::glyphs::install(&ctx);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w, h),
                )),
                time: Some(0.0),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let c = ui.ctx().clone();
                app.settings_window(&c);
            });
            out.textures_delta.clear();
            let (close, header) = ctx.data(|d| {
                (
                    d.get_temp::<egui::Rect>(egui::Id::unique("settings-close-rect")),
                    d.get_temp::<egui::Rect>(egui::Id::unique("settings-header-rect")),
                )
            });
            let close = close.expect("the close button is drawn");
            let header = header.expect("the heading row is drawn");
            // the button touches the right edge of the heading row and its top line
            assert!(
                (header.right() - close.right()).abs() <= 8.0,
                "{w}x{h}: right {} vs {}",
                close.right(),
                header.right()
            );
            assert!(
                (close.top() - header.top()).abs() <= 1.0,
                "{w}x{h}: top {} vs {}",
                close.top(),
                header.top()
            );
            // the close button is no higher than the heading row (it is not pushed into the frame above it)
            assert!(close.center().y <= header.top() + header.height() * 0.6);
        }
    }

    /// UX38-5: the close button stands in the top right corner of the dialog's frame (not beside a wider tab row), in Polish,
    /// German and Japanese, on 1024x600 and 760x560.
    #[test]
    fn the_settings_close_button_is_in_the_corner_of_the_dialog_frame_in_every_language() {
        for lang in [
            crate::strings::Lang::Pl,
            crate::strings::Lang::De,
            crate::strings::Lang::Ja,
        ] {
            for (w, h) in [(1024.0_f32, 600.0_f32), (760.0, 560.0)] {
                crate::strings::with_lang(lang, || {
                    let dir = cw_testkit::temp_dir()
                        .join(format!("cw-app-settings-corner-{}-{w}", std::process::id()));
                    std::fs::remove_dir_all(&dir).ok();
                    let mut app =
                        CwApp::with_settings(Settings::default(), dir.join("settings.json"));
                    app.settings_open = true;
                    let ctx = egui::Context::default();
                    crate::glyphs::install(&ctx);
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(w, h),
                        )),
                        time: Some(0.0),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| {
                        let c = ui.ctx().clone();
                        app.settings_window(&c);
                    });
                    out.textures_delta.clear();
                    let (close, modal) = ctx.data(|d| {
                        (
                            d.get_temp::<egui::Rect>(egui::Id::unique("settings-close-rect")),
                            d.get_temp::<egui::Rect>(egui::Id::unique("settings-modal-rect")),
                        )
                    });
                    let close = close.expect("the close button is drawn");
                    let modal = modal.expect("the dialog is drawn");
                    assert!(
                        modal.right() - close.right() <= 16.0,
                        "{lang:?} {w}x{h}: the close button ends {} px from the dialog's right edge (dialog {} .. {})",
                        modal.right() - close.right(),
                        modal.left(),
                        modal.right()
                    );
                    assert!(
                        (close.top() - modal.top()).abs() <= 24.0,
                        "{lang:?} {w}x{h}: the close button is not in the top corner"
                    );
                });
            }
        }
    }

    /// T67.46c, B9: on every tab, in every language, the title, the lines and the close button reach the right edge of the dialog: a row
    /// of a tab that is wider than the dialog does not leave them behind.
    #[test]
    fn the_title_and_the_lines_of_the_settings_go_over_the_whole_width_on_every_tab() {
        let mut left_behind = Vec::new();
        for lang in crate::strings::Lang::ALL {
            crate::strings::with_lang(lang, || {
                let dir = cw_testkit::temp_dir().join(format!(
                    "cw-app-settings-width-{}-{lang:?}",
                    std::process::id()
                ));
                std::fs::remove_dir_all(&dir).ok();
                let mut app = CwApp::with_settings(Settings::default(), dir.join("settings.json"));
                app.settings_open = true;
                let ctx = egui::Context::default();
                crate::glyphs::install(&ctx);
                for (i, tab) in SettingsTab::ALL.into_iter().enumerate() {
                    app.settings_tab = tab;
                    let mut before = 0.0_f32;
                    for f in 0..4 {
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1100.0, 700.0),
                            )),
                            time: Some((i * 4 + f) as f64 * 0.1),
                            ..Default::default()
                        };
                        let mut out = ctx.run_ui(input, |ui| {
                            let c = ui.ctx().clone();
                            app.settings_window(&c);
                        });
                        out.textures_delta.clear();
                        if f == 2 {
                            before = ctx
                                .data(|d| {
                                    d.get_temp::<egui::Rect>(egui::Id::unique(
                                        "settings-modal-rect",
                                    ))
                                })
                                .map_or(0.0, |r| r.width());
                        }
                    }
                    let rect = |id: &'static str| {
                        ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(id)))
                            .expect("drawn")
                    };
                    let (close, modal) = (rect("settings-close-rect"), rect("settings-modal-rect"));
                    assert!(
                        (modal.width() - before).abs() < 0.5,
                        "{lang:?} {tab:?}: the dialog grows with every frame"
                    );
                    let gap = modal.right() - close.right();
                    if gap > 16.0 {
                        left_behind.push(format!(
                            "{lang:?} {tab:?}: {gap:.0} of {:.0}",
                            modal.width()
                        ));
                    }
                }
            });
        }
        assert!(left_behind.is_empty(), "{left_behind:#?}");
    }

    #[test]
    fn the_settings_dialog_fits_a_small_window_and_keeps_its_size() {
        // 1024x600: the dialog ends inside the window with room above and below
        assert_eq!(settings_height(600.0), 540.0);
        assert!(settings_height(600.0) + SETTINGS_MARGIN_H <= 600.0);
        // a large window: the dialog stops growing at its largest height
        assert_eq!(settings_height(1080.0), SETTINGS_MAX_H);
        // a window smaller than the minimum still gets the minimum (the body scrolls)
        assert_eq!(settings_height(200.0), SETTINGS_MIN_H);
    }

    #[test]
    fn dimming_low_confidence_transmissions_is_on_by_default_and_a_setting() {
        let mut s = Settings::default();
        assert!(s.dim_low_confidence, "on by default (B2)");
        assert!(apply_setting(&mut s, Setting::DimLowConfidence(false)));
        assert!(!s.dim_low_confidence);
        assert!(!apply_setting(&mut s, Setting::DimLowConfidence(false)));
        // a file written before B2 has no such key: the default (on) applies, and a stored off survives a round trip
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.dim_low_confidence);
        let text = serde_json::to_string(&s).unwrap();
        assert!(
            !serde_json::from_str::<Settings>(&text)
                .unwrap()
                .dim_low_confidence
        );
    }

    #[test]
    fn the_time_of_a_paragraph_can_be_switched_off_in_the_settings() {
        let mut s = Settings::default();
        assert!(s.paragraph_timestamps, "on by default, as on the page");
        assert!(apply_setting(&mut s, Setting::ParagraphTimestamps(false)));
        assert!(!s.paragraph_timestamps);
        assert!(!apply_setting(&mut s, Setting::ParagraphTimestamps(false)));
    }

    #[test]
    fn the_waterfall_brightness_is_a_display_setting_with_a_default_and_limits() {
        // an old settings file has no such field: full brightness
        let old: Settings = serde_json::from_str(r#"{"wf_span": "cw"}"#).unwrap();
        assert_eq!(old.wf_brightness_pct, 100);
        let mut s = Settings::default();
        assert!(apply_setting(&mut s, Setting::WfBrightness(40)));
        assert_eq!(s.wf_brightness_pct, 40);
        assert!(!apply_setting(&mut s, Setting::WfBrightness(40)));
        s.wf_brightness_pct = 3;
        assert_eq!(
            s.clone().sanitized().wf_brightness_pct,
            WF_BRIGHTNESS_RANGE.0
        );
        s.wf_brightness_pct = 400;
        assert_eq!(s.sanitized().wf_brightness_pct, WF_BRIGHTNESS_RANGE.1);
    }

    #[test]
    fn every_setting_reaches_the_settings() {
        let mut s = Settings::default();
        assert!(apply_setting(&mut s, Setting::Afc(false)));
        assert!(!s.afc);
        assert!(apply_setting(&mut s, Setting::CaptureHz(150.0)));
        assert!((s.capture_hz - 150.0).abs() < 1e-9);
        assert!(apply_setting(&mut s, Setting::MaxChannels(4)));
        assert_eq!(s.max_channels, 4);
        assert!(apply_setting(&mut s, Setting::ModelsDir("m".into())));
        assert_eq!(s.models_dir, "m");
        assert!(!apply_setting(&mut s, Setting::Context(true)), "on already");
        assert!(apply_setting(&mut s, Setting::Context(false)));
        assert!(!s.context);
        assert!(apply_setting(&mut s, Setting::LmPath("a.json".into())));
        assert!(apply_setting(&mut s, Setting::ScpPath("b".into())));
        assert!(apply_setting(&mut s, Setting::CtyPath("c".into())));
        assert_eq!(
            (s.lm_path.as_str(), s.scp_path.as_str(), s.cty_path.as_str()),
            ("a.json", "b", "c")
        );
        assert!(apply_setting(&mut s, Setting::LmWeight(0.5)));
        assert!((s.lm_weight - 0.5).abs() < 1e-6);
        assert!(apply_setting(&mut s, Setting::CallBonus(6.0)));
        assert!((s.call_bonus - 6.0).abs() < 1e-6);
        assert!(apply_setting(&mut s, Setting::UncertainBelow(0.7)));
        assert!(apply_setting(&mut s, Setting::UnreadableBelow(0.2)));
        assert!(apply_setting(&mut s, Setting::ShowUnreadable(false)));
        assert!((s.uncertain_below - 0.7).abs() < 1e-6 && (s.unreadable_below - 0.2).abs() < 1e-6);
        assert!(!s.show_unreadable);
        assert!(apply_setting(&mut s, Setting::InputChannel("mix".into())));
        assert_eq!(s.input_channel, "mix");
        assert!(apply_setting(&mut s, Setting::InputChannel("both".into())));
        assert_eq!(s.input_channel, "left", "unknown text is limited");
        assert!(apply_setting(&mut s, Setting::HistoryChars(10)));
        assert_eq!(s.history_chars, 500, "limited");
        assert!(apply_setting(&mut s, Setting::ChipsMax(99)));
        assert_eq!(s.chips_max, 40);
        assert!(apply_setting(&mut s, Setting::ChipFade(10.0)));
        assert!((s.chip_fade_s - 90.0).abs() < 1e-9);
        assert!(apply_setting(&mut s, Setting::SegmentMin(1)));
        assert_eq!(s.session_segment_min, 5);
        assert!(apply_setting(&mut s, Setting::TuneStep(5.0)));
        assert!((s.tune_step_hz - 5.0).abs() < 1e-9);
        assert!(apply_setting(&mut s, Setting::TuneStep(500.0)));
        assert!((s.tune_step_hz - 50.0).abs() < 1e-9, "limited to 50 Hz");
        assert!(apply_setting(&mut s, Setting::TuneStep(f64::NAN)));
        assert!(
            (s.tune_step_hz - 10.0).abs() < 1e-9,
            "not a number: the default"
        );
        assert!(apply_setting(&mut s, Setting::TextSize(30.0)));
        assert!((s.text_size_pt - 30.0).abs() < 1e-6);
        assert!(
            !apply_setting(&mut s, Setting::Alternatives("inline".into())),
            "the default"
        );
        assert!(apply_setting(&mut s, Setting::Alternatives("off".into())));
        assert!(apply_setting(&mut s, Setting::AltMinProb(0.4)));
        assert!(apply_setting(&mut s, Setting::AltMaxConf(0.8)));
        assert_eq!(s.alternatives, "off");
        assert!((s.alt_min_prob - 0.4).abs() < 1e-6 && (s.alt_max_conf - 0.8).abs() < 1e-6);
        assert!(apply_setting(&mut s, Setting::Alternatives("junk".into())));
        assert_eq!(s.alternatives, "hover", "unknown text is limited");
        assert!(apply_setting(&mut s, Setting::WfSpan("cw".into())));
        assert_eq!(s.wf_span, "cw");
        assert!(apply_setting(&mut s, Setting::WfSpan("whatever".into())));
        assert_eq!(s.wf_span, "full", "unknown text is limited");
        assert!(apply_setting(&mut s, Setting::WfRange(30.0)));
        assert!((s.wf_range_db - 30.0).abs() < 1e-6);
        assert!(apply_setting(&mut s, Setting::Theme("light".into())));
        assert_eq!(s.theme, "light");
        assert!(apply_setting(&mut s, Setting::Theme("contrast".into())));
        assert_eq!(s.theme, "contrast", "the new palette survives the limits");
        assert!(apply_setting(&mut s, Setting::SafeColors(true)));
        assert!(s.safe_colors);
        assert!(apply_setting(&mut s, Setting::TncPort("COM16".into())));
        assert_eq!(s.tnc_port, "COM16");
        assert!(apply_setting(&mut s, Setting::MyCall("sp9xyz".into())));
        assert_eq!(s.my_call, "SP9XYZ");
        assert!(apply_setting(
            &mut s,
            Setting::WatchCalls(vec![" 3y0j ".into(), "3Y0J".into(), String::new()])
        ));
        assert_eq!(s.watch_calls, ["3Y0J"], "trimmed, upper case, no repeats");
        assert!(apply_setting(&mut s, Setting::AlertNear(false)));
        assert!(apply_setting(&mut s, Setting::AlertPartial(false)));
        assert!(apply_setting(&mut s, Setting::AlertAttention(false)));
        assert!(!s.alert_near && !s.alert_partial && !s.alert_attention);
        assert!(apply_setting(&mut s, Setting::AlertSound(true)));
        assert!(apply_setting(&mut s, Setting::AlertVolume(0.7)));
        assert!(apply_setting(
            &mut s,
            Setting::AlertDevice(Some("Speakers".into()))
        ));
        // the sound of a track of an IQ file has its own device, apart from the alarms
        assert!(apply_setting(
            &mut s,
            Setting::ListenDevice(Some("Monitor".into()))
        ));
        assert_eq!(s.listen_device.as_deref(), Some("Monitor"));
        assert_eq!(s.alert_device.as_deref(), Some("Speakers"));
        assert!(!apply_setting(
            &mut s,
            Setting::ListenDevice(Some("Monitor".into()))
        ));
        assert!(s.alert_sound && (s.alert_volume - 0.7).abs() < 1e-6);
        assert_eq!(s.alert_device.as_deref(), Some("Speakers"));
        assert!(apply_setting(&mut s, Setting::AlertVolume(9.0)));
        assert!((s.alert_volume - 1.0).abs() < 1e-6);
    }

    #[test]
    fn unchanged_value_reports_no_change_and_values_are_limited() {
        let mut s = Settings::default();
        assert!(!apply_setting(&mut s, Setting::Afc(true)));
        assert!(apply_setting(&mut s, Setting::MaxChannels(99)));
        assert_eq!(s.max_channels, 32);
        assert!(apply_setting(&mut s, Setting::TextSize(500.0)));
        assert!((s.text_size_pt - 48.0).abs() < 1e-6);
        // typed paths keep their spaces while the user is still typing
        assert!(apply_setting(&mut s, Setting::LmPath("models/x ".into())));
        assert_eq!(s.lm_path, "models/x ");
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        assert_eq!(truncate_chars("abc", 5), "abc");
        assert_eq!(truncate_chars("abcdef", 4), "abc…");
        assert_eq!(truncate_chars("żółć żółć", 5).chars().count(), 5);
    }

    #[test]
    fn tab_names_parse() {
        assert_eq!(SettingsTab::parse("n1mm"), Some(SettingsTab::N1mm));
        assert_eq!(SettingsTab::parse("audio"), Some(SettingsTab::Audio));
        assert_eq!(SettingsTab::parse("x"), None);
    }

    #[test]
    fn tabs_have_names() {
        for t in SettingsTab::ALL {
            assert!(!t.label().is_empty());
        }
    }

    #[test]
    fn numbers_have_the_decimal_mark_of_the_language() {
        use crate::strings::Lang;
        assert_eq!(decimal_text_in(45.0, 1, Lang::Pl), "45,0");
        assert_eq!(decimal_text_in(45.0, 1, Lang::En), "45.0");
        assert_eq!(decimal_text_in(0.3, 2, Lang::Pl), "0,30");
        assert_eq!(decimal_text_in(45.45, 2, Lang::Pl), "45,45");
        // typed with either mark
        assert_eq!(parse_decimal("45,45"), Some(45.45));
        assert_eq!(parse_decimal(" 0.3 "), Some(0.3));
        assert_eq!(parse_decimal("x"), None);
    }

    #[test]
    fn threshold_typed_as_share_or_percent() {
        // the same cases as `tools/web/test-settings-fields.mjs` (the page and the program take the same texts)
        let close =
            |s: &str, want: f64| parse_threshold(s).is_some_and(|v| (v - want).abs() < 1e-9);
        assert!(close("60", 0.6) && close("30", 0.3) && close("0,5", 0.5) && close("0.5", 0.5));
        assert!(close("1", 1.0) && close("100", 1.0) && close(" 0,25 ", 0.25) && close("0", 0.0));
        for refused in ["101", "-5", "1e5", "abc", "", "nan", "inf"] {
            assert_eq!(parse_threshold(refused), None, "{refused}");
        }
    }

    /// M66, T66.4: the level of the labels is a setting; an unset level is the old yes/no setting read by area, a preset gives the stored level
    /// up, and it survives a save and a load. The look of the cards is no setting since T66.15 (one look): a file that still has the key loads.
    #[test]
    fn the_label_level_is_a_setting_that_survives_a_round_trip() {
        use crate::waterfall_look::Preset;
        let mut s = Settings::default();
        assert!(s.wf_label_level.is_empty());
        // T66.12b: the default is the callsign (it was "callsign + points" in Contest before the points left the screen)
        assert_eq!(
            LabelLevel::resolve(&s.wf_label_level, s.wf_labels),
            LabelLevel::Call
        );
        assert!(apply_setting(&mut s, Setting::WfLabelLevel("full".into())));
        let json = serde_json::to_string(&s).expect("settings serialise");
        let back: Settings = serde_json::from_str(&json).expect("settings load");
        assert_eq!(back.wf_label_level, "full");
        assert!(apply_setting(&mut s, Setting::WfPreset(Preset::Calm)));
        assert!(
            s.wf_label_level.is_empty(),
            "a preset gives the stored level up"
        );
        // an old file has neither key
        let old: Settings = serde_json::from_str("{}").expect("old settings load");
        assert!(old.wf_label_level.is_empty());
        // T66.15: the key of the removed look of the cards is ignored
        let with_look: Settings =
            serde_json::from_str(r#"{"card_look":"old","wf_label_level":"full"}"#)
                .expect("settings with the old key load");
        assert_eq!(with_look.wf_label_level, "full");
    }

    /// T39.22: the look and the animation options are settings like the others: a change is stored, the presets set their
    /// values, an unknown look is the default one, and the values survive a save and a load.
    #[test]
    fn the_waterfall_look_and_animation_are_settings_that_survive_a_round_trip() {
        use crate::waterfall_look::Preset;
        let mut s = Settings::default();
        assert_eq!(s.wf_look, "classic", "the default look is classic (T39.27)");
        assert!(!s.wf_smooth_scroll && s.wf_smooth_image && s.wf_labels);
        assert!(!s.wf_bloom && !s.wf_edge_flash && s.wf_fade_pct == 0);
        assert!(apply_setting(&mut s, Setting::WfLook("neon".into())));
        assert!(!apply_setting(&mut s, Setting::WfLook("neon".into())));
        assert!(apply_setting(&mut s, Setting::WfFade(250)));
        assert_eq!(s.wf_fade_pct, 100, "limited");
        assert!(apply_setting(&mut s, Setting::WfPreset(Preset::Live)));
        assert!(s.wf_smooth_scroll && s.wf_bloom && s.wf_edge_flash && s.wf_labels);
        assert_eq!(s.wf_fade_pct, 50);
        assert!(apply_setting(&mut s, Setting::WfPreset(Preset::Crt)));
        assert!(
            !s.wf_smooth_scroll && !s.wf_smooth_image && s.wf_bloom && s.wf_labels,
            "the labels stay on (T39.26)"
        );
        assert_eq!(s.wf_fade_pct, 80);
        assert_eq!(s.wf_look, "neon", "a preset does not change the look");
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.wf_look, "neon");
        assert_eq!(back.wf_fade_pct, 80);
        assert!(!back.wf_smooth_scroll && !back.wf_smooth_image && back.wf_bloom && back.wf_labels);
        // an older file has none of them: the defaults; the removed look `default` is stored as classic
        let old: Settings = serde_json::from_str(r#"{"wf_span": "cw"}"#).unwrap();
        assert_eq!(
            (old.wf_look.as_str(), old.wf_smooth_image, old.wf_labels),
            ("classic", true, true)
        );
        let removed: Settings = serde_json::from_str(r#"{"wf_look": "default"}"#).unwrap();
        assert_eq!(
            removed.sanitized().wf_look,
            "classic",
            "the old default look maps to classic"
        );
        // the panel's state is a setting too: it is stored, and an older file opens it closed
        assert!(!old.wf_panel_open);
        assert!(apply_setting(&mut s, Setting::WfPanelOpen(true)));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(back.wf_panel_open);
        let wild: Settings =
            serde_json::from_str(r#"{"wf_look": "nope", "wf_fade_pct": 900}"#).unwrap();
        let wild = wild.sanitized();
        assert_eq!(wild.wf_look, "classic");
        assert_eq!(wild.wf_fade_pct, 100);
    }

    /// T67.33b: the device that plays the SDR (and the track of an IQ file) can be chosen in RTTY too; the settings of the CW receiver are not there.
    #[test]
    fn the_audio_tab_has_the_listening_device_in_rtty_too() {
        let d = std::env::temp_dir().join(format!("cw-app-listen-rtty-{}", std::process::id()));
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.advanced_open = true;
        for rtty in [false, true] {
            app.extra.rtty_enabled = rtty;
            let texts = tab_texts(&mut app, |app, ui| app.tab_audio(ui));
            let has = |t: &str| texts.iter().any(|x| x == t);
            assert!(has(txt().listen_device_label), "rtty {rtty}: {texts:?}");
            assert!(has(txt().listen_device_help), "rtty {rtty}: {texts:?}");
            assert_eq!(has(txt().afc), !rtty, "{texts:?}");
            assert_eq!(has(txt().capture_range), !rtty, "{texts:?}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    /// An app of the mode "Band" with the Demo, the context and the second opinion on, in the contest area.
    fn band_app(dir: &str) -> CwApp {
        let d = std::env::temp_dir().join(format!("cw-app-band-{dir}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut s = Settings::default();
        s.sdr.use_sdr = true;
        s.sdr.mode = crate::sdr::MODE_BAND.into();
        s.sdr.dial_hz = 7_048_000.0;
        s.second_opinion = true;
        s.switch_workspace(crate::workspace::Workspace::Contest);
        let mut app = CwApp::with_settings(s, d.join("settings.json"));
        app.exe_dir = None;
        app.cwd = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        app.model = Some(app.cwd.join(cw_iq::trackdec::DEFAULT_MODEL_DIR));
        app.lm_available = true;
        app.extra.context = true;
        app
    }

    /// T67.33b: under the switch of the second opinion stands what it does in the mode "Band", which has no callsign list, no notes and no N1MM.
    #[test]
    fn the_second_opinion_is_described_for_the_band_in_the_band_mode() {
        let mut app = band_app("second-hint");
        let said = |app: &mut CwApp| {
            let texts = context_tab_texts(app);
            [txt().second_opinion_hint, txt().second_opinion_band_hint]
                .map(|note| texts.iter().any(|t| t == note))
        };
        assert_eq!(said(&mut app), [false, true], "Start would run the band");
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        assert_eq!(said(&mut app), [false, true]);
        app.stop_band();
        app.extra.sdr.mode = crate::sdr::MODE_RECEIVER.into();
        assert_eq!(said(&mut app), [true, false]);
        app.extra.sdr.mode = crate::sdr::MODE_BAND.into();
        app.extra.sdr.use_sdr = false;
        assert_eq!(said(&mut app), [true, false]);
    }

    /// T67.33b: the band keeps the contest and the area of its start; the tab and the strip say so while others are chosen.
    #[test]
    fn a_contest_changed_while_the_band_runs_is_said_to_wait_for_the_next_start() {
        let j = r#"{"version":1,"contests":[
          {"id":"a","name":"Alpha","exchange":{"zone":true},"source":"t","verified":"2026-12-01"},
          {"id":"b","name":"Bravo","exchange":{"zone":true},"source":"t","verified":"2026-12-01"},
          {"id":"r","name":"Romeo","mode":"rtty","exchange":{"zone":true},"source":"t","verified":"2026-12-01"}]}"#;
        let cat = cw_lang::contest::Catalogue::from_json(j, std::path::Path::new(".")).unwrap();
        let mut app = band_app("contest");
        app.contest_entries = cat.entries;
        app.extra.contest_id = "a".into();
        // (whether the tab says it, whether the strip does)
        let said = |app: &mut CwApp, note: &str| {
            let tab = context_tab_texts(app);
            assert!(
                app.extra.profile != ProfileChoice::Contest
                    || tab.iter().any(|t| t == txt().contest_label),
                "{tab:?}"
            );
            let strip = crate::band_ui::texts_of(1600.0, |ui| app.band_strip(ui));
            [tab, strip].map(|texts| texts.iter().any(|t| t == note))
        };
        let (old, rtty) = (txt().band_profile_old, txt().band_rtty_contest);
        assert_eq!(said(&mut app, old), [false; 2], "nothing runs");
        app.start_band_with(true);
        app.wait_for_start();
        assert!(app.band.is_some(), "{:?}", app.ui_error);
        assert_eq!(said(&mut app, old), [false; 2]);
        app.extra.contest_id = "b".into();
        assert_eq!(said(&mut app, old), [true; 2]);
        // the exchange of a contest of one's own says nothing about one of the list
        app.extra.contest_id = "a".into();
        app.extra.exchange = ExchangeChoice::List;
        assert_eq!(said(&mut app, old), [false; 2]);
        app.extra.profile = ProfileChoice::General;
        assert_eq!(said(&mut app, old), [true; 2], "another area");
        app.extra.profile = ProfileChoice::Contest;
        // an RTTY contest: the band reads CW only, until the start with the switch of RTTY on
        assert_eq!(said(&mut app, rtty), [false; 2]);
        app.extra.contest_id = "r".into();
        assert_eq!(said(&mut app, rtty), [true; 2]);
        assert_eq!(
            said(&mut app, old),
            [true, false],
            "one at a time in the strip"
        );
        app.stop_band();
        assert_eq!(said(&mut app, old), [false; 2]);
        assert_eq!(
            said(&mut app, rtty),
            [true, false],
            "Start would run the band"
        );
        app.extra.sdr.band_rtty = true;
        assert_eq!(said(&mut app, rtty), [false; 2]);
        app.extra.sdr.band_rtty = false;
        app.extra.sdr.mode = crate::sdr::MODE_RECEIVER.into();
        assert_eq!(said(&mut app, rtty), [false; 2], "another mode");
        // without the context nothing of the contest reaches the decoders, so nothing waits
        app.extra.sdr.mode = crate::sdr::MODE_BAND.into();
        app.extra.second_opinion = false;
        app.extra.contest_id = "a".into();
        app.start_band_with(true);
        app.wait_for_start();
        app.extra.contest_id = "b".into();
        assert_eq!(said(&mut app, old), [false; 2]);
        app.stop_band();
    }
}
