//! Persistent settings (JSON) and their translation to the engine configuration.

use crate::strings::{fill, s as txt};
use crate::textpanel::{AltMode, AltPolicy};
use crate::theme::ThemeChoice;
use crate::workspace::Workspaces;
use cw_engine::{
    valid_call, Catalogue, ContextConfig, ContextProfile, DecoderKind, EngineConfig,
    ExchangeFormat, Mode,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Context profile chosen in the UI (M10); the details are in the other settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileChoice {
    /// Conversation and everything else (the language model and the callsign book).
    #[default]
    General,
    /// A contest, with an exchange format.
    Contest,
    /// An expedition, with its callsign.
    Dx,
}

impl ProfileChoice {
    /// Label in the interface.
    pub fn label(self) -> &'static str {
        match self {
            ProfileChoice::General => txt().ws_general,
            ProfileChoice::Contest => "Contest",
            ProfileChoice::Dx => "DX",
        }
    }
}

/// What follows the report in a contest exchange (the contest profile).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExchangeChoice {
    /// A CQ zone.
    Zone,
    /// A serial number.
    Serial,
    /// Any field.
    #[default]
    Any,
    /// An abbreviation from a list file.
    List,
}

impl ExchangeChoice {
    /// All choices in the order of the list.
    pub const ALL: [ExchangeChoice; 4] = [
        ExchangeChoice::Zone,
        ExchangeChoice::Serial,
        ExchangeChoice::List,
        ExchangeChoice::Any,
    ];

    /// Label in the interface.
    pub fn label(self) -> &'static str {
        match self {
            ExchangeChoice::Zone => txt().exch_zone,
            ExchangeChoice::Serial => txt().exch_serial,
            ExchangeChoice::List => txt().exch_list,
            ExchangeChoice::Any => txt().exch_any,
        }
    }
}

/// How doubtful characters of the text are marked (one choice in place of two thresholds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkingChoice {
    /// Nothing is marked.
    Off,
    /// Only the most doubtful characters are grey, the unreadable ones show as `?`.
    Soft,
    /// The default: grey below 0.6, `?` below 0.3.
    Strong,
    /// The thresholds were set by hand in the advanced section.
    Custom,
}

impl MarkingChoice {
    /// The presets in the order of the buttons.
    pub const PRESETS: [MarkingChoice; 3] = [
        MarkingChoice::Off,
        MarkingChoice::Soft,
        MarkingChoice::Strong,
    ];

    /// `(uncertain_below, unreadable_below, show_unreadable)` of a preset; `None` for `Custom`.
    pub fn values(self) -> Option<(f32, f32, bool)> {
        match self {
            MarkingChoice::Off => Some((0.0, 0.0, false)),
            MarkingChoice::Soft => Some((0.45, 0.2, true)),
            MarkingChoice::Strong => Some((0.6, 0.3, true)),
            MarkingChoice::Custom => None,
        }
    }

    /// Label in the interface.
    pub fn label(self) -> &'static str {
        match self {
            MarkingChoice::Off => txt().marking_off,
            MarkingChoice::Soft => txt().marking_soft,
            MarkingChoice::Strong => txt().marking_strong,
            MarkingChoice::Custom => txt().marking_custom,
        }
    }
}

/// The profile settings as they stand: what decides whether the engine has to be told again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileKey {
    profile: ProfileChoice,
    exchange: ExchangeChoice,
    list_path: String,
    dx_call: String,
    contest_id: String,
}

impl ProfileKey {
    /// The key of `s` (text fields trimmed, the callsign in upper case).
    pub fn of(s: &Settings) -> Self {
        ProfileKey {
            profile: s.profile,
            exchange: s.exchange,
            list_path: s.exchange_list_path.trim().to_string(),
            dx_call: s.dx_call.trim().to_uppercase(),
            contest_id: s.contest_id.trim().to_string(),
        }
    }

    /// The key without the fields its area does not use: two that are equal give the decoder the same context.
    pub fn in_force(mut self) -> Self {
        let contest = self.profile == ProfileChoice::Contest;
        let own = contest && self.contest_id.is_empty();
        if !contest {
            self.contest_id.clear();
        }
        if !own {
            self.exchange = ExchangeChoice::default();
        }
        if !own || self.exchange != ExchangeChoice::List {
            self.list_path.clear();
        }
        if self.profile != ProfileChoice::Dx {
            self.dx_call.clear();
        }
        self
    }
}

pub use crate::models::{
    default_decoder, exe_dir, find_book, find_file, find_model, DecoderChoice, ModeChoice,
};

/// The default speed of the horizontal waterfall, columns a second (T38.16; FUNC6.3: 8, was 4, so that the letters on the traces have room).
pub const WF_SPEED_DEFAULT: u32 = 8;
/// The default until FUNC6.3: a settings file of an older version that has it goes to the new one ([`Settings::load_checked`]).
const WF_SPEED_OLD_DEFAULT: u32 = 4;
/// The default speed of the vertical waterfall, rows a second (D-4, T38.16; T39.66: 16, was 8): a row is 1/256 of the picture, so 8
/// a second moved the picture 3.5 px a second at the smallest panel, 16 move it 7 px (`docs/results/t3966-pion-szybkosc.md`).
/// Whoever has a speed stored keeps it.
pub const WF_SPEED_V_DEFAULT: u32 = 16;

/// The lowest port the spot server accepts (below it are the ports of system services).
pub const SPOTS_PORT_MIN: u16 = 1024;

/// The address of `rigctld` the settings start with (its default port).
pub const DEFAULT_RIG_ADDR: &str = "127.0.0.1:4532";
/// The address of `flrig` the settings start with (its default XML-RPC port).
pub const DEFAULT_FLRIG_ADDR: &str = "127.0.0.1:12345";
/// The pitch of the listening tone of the radio the settings start with, Hz.
pub const DEFAULT_RIG_PITCH_HZ: f64 = 600.0;
/// The range of the pitch of the radio, Hz.
pub const RIG_PITCH_RANGE: (f64, f64) = (300.0, 1500.0);

/// The number of changed defaults a settings file can take over (see [`Settings::defaults_rev`]).
const DEFAULTS_REV: u32 = 3;

/// User settings; missing fields fall back to the defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Select the fixed RTTY receiver in place of the CW receiver.
    pub rtty_enabled: bool,
    /// Settings of the RTTY receiver, independent of the CW target.
    pub rtty: cw_rtty::RttyConfig,
    /// Input device name (`None` = system default).
    pub device: Option<String>,
    /// Decoder in single-signal mode: `"classic"`, `"neural-s"` or `"neural-l"`.
    pub decoder_single: String,
    /// Decoder in multi-signal mode (same values).
    pub decoder_multi: String,
    /// `"single"` or `"multi"`.
    pub mode: String,
    /// Tuning frequency in single-signal mode, Hz.
    pub target_hz: f64,
    /// Channel of a multi-channel input: `"left"` (default), `"right"` or `"mix"` (the mean).
    pub input_channel: String,
    /// Capture range around the target, Hz.
    pub capture_hz: f64,
    /// Maximum simultaneous channels in multi-signal mode (16 since 2026-12-23, was 8).
    pub max_channels: usize,
    /// Which change of a default the file has seen ([`DEFAULTS_REV`]); 0 in a file without it. The program stores every value, so
    /// a new default would otherwise never reach an existing file.
    #[serde(default)]
    pub defaults_rev: u32,
    /// Automatic frequency control.
    pub afc: bool,
    /// Directory with the model directories.
    pub models_dir: String,
    /// Characters below this confidence are drawn grey.
    pub uncertain_below: f32,
    /// Characters below this confidence are shown as `?` (when `show_unreadable` is on).
    pub unreadable_below: f32,
    /// Show `?` instead of characters below `unreadable_below`.
    pub show_unreadable: bool,
    /// Revise finished transmissions with the language model (neural decoder only).
    pub context: bool,
    /// Revise the text of a transmission as it goes, up to 12 s back, instead of after its end (M48, T48.5); on by default since
    /// T48.10 (a settings file that has the value keeps it), in force with the context on and the general profile only, with the
    /// configuration of `cw_engine::rolling_context`. One value for all areas: the other profiles ignore it.
    pub context_rolling: bool,
    /// Correct the text of an RTTY transmission after its end (T69.2); off until its checkpoint M69-1. Independent of `context`.
    pub rtty_context: bool,
    /// The second opinion (T67.7, SPEC §35): after a transmission of which the network is not sure, another decoder reads it once more
    /// from its sound and its text takes the place of the network's. On by default (T67.7; off for a while with T67.25, on again since T67.30);
    /// in force with the context on (and the neural decoder), in every area, with and without `context_rolling`; with it, hand keying is read
    /// again also when the network is sure.
    pub second_opinion: bool,
    /// "Wait longer, correct better" (T74.1b, SPEC §35 "Dźwięk za granicą"): a piece of a conversation is corrected when two seconds of the sound after it
    /// have come. Off by default, also for a settings file without the field; in force with `context_rolling` and
    /// `second_opinion` in force and one station.
    pub later_sound: bool,
    /// n-gram language model (the data command `lm-train`), searched like the models directory.
    pub lm_path: String,
    /// Callsign book (`MASTER.SCP`); optional, searched the same way.
    pub scp_path: String,
    /// Country file for the zone check of the contest profile (T10.4): the bundled copy by
    /// default, or the operator's own (e.g. N1MM's `wl_cty.dat`); searched the same way, with
    /// `databases/cty.dat` (the repository) as a fallback.
    pub cty_path: String,
    /// Weight of the language model.
    pub lm_weight: f32,
    /// Bonus for a known callsign.
    pub call_bonus: f32,
    /// Context profile (used when `context` is on).
    pub profile: ProfileChoice,
    /// Exchange format of the contest profile.
    pub exchange: ExchangeChoice,
    /// File with the abbreviations of the `list` exchange (one per line), searched like the models.
    pub exchange_list_path: String,
    /// The expedition's callsign of the DX profile (empty = none).
    pub dx_call: String,
    /// Contest of the catalogue for the contest profile (T10.7), by `id`; empty = Custom (the
    /// exchange chosen by hand).
    pub contest_id: String,
    /// Port for N1MM's CW Reader (TNC engine, SPEC §14), e.g. `COM16`; empty = off.
    /// Used in single-signal mode only.
    pub tnc_port: String,
    /// Where the frequency of the radio comes from (T40.5): `"off"` (default), `"manual"` (typed) or `"rigctld"` (Hamlib), `"flrig"`, `"n1mm"`.
    pub rig_source: String,
    /// Address of Hamlib `rigctld` (`host:port`); only this computer unless the operator says otherwise.
    pub rig_addr: String,
    /// Address of `flrig` (`host:port`, XML-RPC); only this computer unless the operator says otherwise.
    pub rig_flrig_addr: String,
    /// The typed frequency of the radio, Hz (source `manual`; 0 = none).
    pub rig_manual_hz: f64,
    /// What the display of the radio shows: `"signal"` (the signal heard at the pitch) or `"carrier"` (the carrier).
    pub rig_display: String,
    /// The pitch of the listening tone of the radio, Hz.
    pub rig_pitch_hz: f64,
    /// A click on the waterfall may tune the radio (T40.6; off by default).
    pub rig_tune: bool,
    /// The frequency axis of the waterfall shows radio frequencies (kHz) where the frequency of the radio is known.
    pub rig_axis_rf: bool,
    /// Listen to the UDP packets of N1MM Logger+ (FUNC2.3; off by default; only `127.0.0.1`).
    pub n1mm_enabled: bool,
    /// The UDP port N1MM sends to (1024 to 65535).
    pub n1mm_port: u16,
    /// Set the own callsign and the contest as N1MM has them (FUNC2.4).
    pub n1mm_follow: bool,
    /// Close the exchange card of a station when the contact with it is logged in N1MM; off: it is only marked.
    pub n1mm_close: bool,
    /// The own callsign N1MM gave last (empty: none): only another one is taken, also after a restart.
    pub n1mm_seen_call: String,
    /// The contest N1MM gave last, the same way.
    pub n1mm_seen_contest: String,
    /// Serve spots to a logger over a local telnet port (M41, T41.4c; off by default; only `127.0.0.1`).
    pub spots_enabled: bool,
    /// The TCP port of the spot server (1024 to 65535).
    pub spots_port: u16,
    /// Write a session log (events with UTC anchors) for every run of the engine (T15.20).
    pub session_log: bool,
    /// Also record the input audio in 60-minute segments next to the session log.
    pub session_audio: bool,
    /// Folder of the sessions; empty = `Documents/ModernCwDecoder/sessions`.
    pub session_dir: String,
    /// Day folders older than this many days are deleted at start (0 = never).
    pub session_keep_days: u32,
    /// Language of the interface: `"pl"` (default) or `"en"`.
    pub language: String,
    /// Colour palette: `"dark"` (default), `"light"`, `"system"` or `"contrast"`.
    pub theme: String,
    /// State colours (good, warning, error) readable with colour vision deficiency.
    pub safe_colors: bool,
    /// Size of the decoded text in points (12-48).
    pub text_size_pt: f32,
    /// Window position and size on closing: x, y, width, height (`None` = not stored yet).
    pub window: Option<[f32; 4]>,
    /// The active work area (`ragchew`, `contest`, `dx`); the flat fields `context`, `profile`,
    /// `contest_id`, `exchange`, `exchange_list_path`, `dx_call`, `text_size_pt`, `side_card`,
    /// `waterfall_px` and `paragraph_timestamps` hold its values (T15.13).
    pub workspace: String,
    /// The stored settings of the three areas; absent in files written before T15.13.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<Workspaces>,
    /// The card of the side panel in the active area (`qso`, `exchange`, `dx`).
    pub side_card: String,
    /// Show the time of each transmission in the active area.
    pub paragraph_timestamps: bool,
    /// Show the QSO notes card in the side panel of the Ragchew area (T24.5); on by default (a file
    /// that has a stored choice keeps it), the data is kept while the card is hidden.
    pub show_qso_notes: bool,
    /// Learn on Air (M49): what the delay counts, `words`, `chars` or `blind` (`cw_lang::reveal::RevealUnit`); absent in older files (words).
    pub learn_unit: String,
    /// Learn on Air: the delay, in the unit above (0..=5 words, 0..=20 characters); absent in older files (1).
    pub learn_lag: u8,
    /// Learn on Air: the mask on the screen is on; off shows all text at once (the text is the same either way).
    pub learn_mask: bool,
    /// Learn on Air (T49.4): the live monitor plays the input on the output device; off by default (with speakers the microphone
    /// would hear it).
    pub learn_monitor: bool,
    /// Learn on Air: the volume of the monitor, 0 to 1.
    pub learn_volume: f32,
    /// Learn on Air (T49.5): the speed of a replay, one of 1.0, 0.75, 0.5 and 0.35 (`cw_audio::monitor::SPEEDS`); absent in older files (1.0).
    pub learn_speed: f32,
    /// Learn on Air (T49.20): Farnsworth, the factor by which the gaps between the characters and between the words of a replay are made
    /// longer, one of 1.0 (off), 1.5, 2.0 and 3.0 (`cw_stretch::farnsworth::FACTORS`); absent in older files (1.0).
    pub learn_farns: f32,
    /// Learn on Air (T49.10): the own tone of the listening, on: the station followed is played at `learn_tone_hz` whatever tone it sends (the
    /// live sound, a replay and a slow one); off: at the tone it sends. Absent in older files (on).
    pub learn_tone_on: bool,
    /// Learn on Air (T49.22, T56.7): the "Stations" card (the level and the limits, the list) is folded to its bar; absent in older files (folded).
    pub learn_stations_collapsed: bool,
    /// Learn on Air (T56.7): the panel "Sound" (listening, volume, own tone, Farnsworth) is open; absent in older files (folded).
    pub learn_sound_open: bool,
    /// Learn on Air (T56.7): the panel "Hints" (the switches under the text) is open; absent in older files (folded).
    pub learn_aids_open: bool,
    /// The "Radar" card of the Contest area (M50) is folded to its bar; absent in older files (unfolded).
    pub radar_collapsed: bool,
    /// The exchange card of the Contest area is folded to its heading (review T66.12); absent in older files (unfolded).
    pub exchange_collapsed: bool,
    /// Smart S&P (M50, T50.3): the own speed in WPM the proposals are scored against (`cw_lang::sap::OWN_WPM_RANGE`); absent in older files (18).
    pub sap_own_wpm: f32,
    /// Smart S&P: the strategy, `easy`, `fast` or `quiet`; absent in older files (`easy`).
    pub sap_strategy: String,
    /// The forecast of the end of a QSO on the Radar card (M50, T50.5, an experiment measured on generated sessions only): off by default and
    /// absent in older files (off).
    pub radar_forecast: bool,
    /// The scoring settings of the Radar card (own speed, strategy, forecast) are unfolded (T50.10, P2); folded by default and absent in older
    /// files (folded).
    pub radar_settings_open: bool,
    /// Learn on Air (T49.10): the tone to play, Hz (`cw_stretch::shift::MIN_TARGET_HZ`..=`MAX_TARGET_HZ`); absent in older files (600).
    pub learn_tone_hz: f32,
    /// Learn on Air (T49.6): the dots-and-dashes bar of the key-down pattern is shown; on by default (absent in older files: on).
    pub learn_keybar: bool,
    /// Learn on Air (T49.12): the quiz after an exchange (which callsign did the station send?) is on; off by default (absent in older
    /// files: off), so that it never takes a learner by surprise.
    pub learn_quiz: bool,
    /// Learn on Air (T49.13): under a revealed callsign the line "where from" (country, CQ zone, prefix and suffix); on by default (absent in
    /// older files: on).
    pub learn_origin: bool,
    /// Learn on Air (T49.13): the optional hint: the country of a callsign that is still hidden by the mask; off by default (absent in older
    /// files: off).
    pub learn_origin_hint: bool,
    /// Learn on Air (T49.14): a repeat of an over (a CQ loop, a beacon) says "this is the N-th time" and stays hidden until "Show all"; on by
    /// default (absent in older files: on).
    pub learn_repeats: bool,
    /// Learn on Air (T49.15): the trace of speed and strength under the rows; on by default (absent in older files: on).
    pub learn_trace: bool,
    /// Learn on Air (T49.17): the class of the hand of the operator ("even" or "manual") under the rows; on by default (absent in older files: on).
    pub learn_hand: bool,
    /// Learn on Air (T49.16): the automatic pace (the sound slowed to the speed the learner reads, the delay caught up on by cutting silence);
    /// off by default (absent in older files: off).
    pub learn_auto: bool,
    /// Learn on Air (T49.8): the fastest speed the learner reads comfortably, WPM (the level of skill: 10, 18 or 28, or a manual value); the
    /// "Stations" card colours the speed by it. Absent in older files (18, the middle level).
    pub learn_max_wpm: f32,
    /// Learn on Air (T49.8): the weakest signal strength (`snr_db`) that is green on the "Stations" card, dB; absent in older files
    /// (`cw_lang::station_grade::S5_DB`).
    pub learn_min_snr: f32,
    /// Learn on Air: the output device of the monitor (`None`: the system default).
    pub monitor_device: Option<String>,
    /// Multi mode: every channel has a card of its own; on by default since T39.13 (a setting
    /// saved with the key keeps its value), and without effect in the other modes.
    pub per_channel_cards: bool,
    /// The callers of the DX station are read next to it in the DX area (FUNC3.3); off until it was tried on the air.
    pub dx_listen: bool,
    /// A listener who has no callsign and sends nothing: the bar and the exchange card stop asking for one (PL-7).
    pub listen_only: bool,
    /// Hidden card engine: `legacy` (the default,
    /// today's card), `shadow` (both cards run, today's one is shown) or `automaton` (the automaton is shown).
    pub card_engine: String,
    /// The operator's callsign for the "my callsign" alarm (empty = off).
    pub my_call: String,
    /// Watched callsigns (K4): an alarm like the one for `my_call`; the DX callsign of the DX
    /// area is watched as well while that area is on, without being listed.
    pub watch_calls: Vec<String>,
    /// Alarm for a callsign one typical mistake away.
    pub alert_near: bool,
    /// Alarm for a fragment of the callsign ending in `?`.
    pub alert_partial: bool,
    /// Flash the taskbar when an alarm comes and the window is in the background.
    pub alert_attention: bool,
    /// Runner-up readings of characters (T15.15): `off`, `hover` or `inline`.
    pub alternatives: String,
    /// Draw a closed transmission whose mean confidence is below `cw_engine::paragraph::DIM_BELOW` dimmed (B2); display only,
    /// on by default, and without effect for the classic decoder and RTTY.
    pub dim_low_confidence: bool,
    /// The runner-up must have at least this probability to be shown.
    pub alt_min_prob: f32,
    /// ... and the character a confidence below this.
    pub alt_max_conf: f32,
    /// Size of the bar window (T15.12), points (480 x 80 at least).
    pub compact_size: [f32; 2],
    /// Last rectangle of the bar window: x, y, width, height.
    pub compact_window: Option<[f32; 4]>,
    /// The bar keeps its title bar (`false`: dragged by its second row).
    pub compact_decorations: bool,
    /// The full window stays on top of other windows (`Ctrl+T`).
    pub always_on_top: bool,
    /// Height of the waterfall panel, points (60-400).
    pub waterfall_px: f32,
    /// Height of the waterfall panel in the horizontal view, points (60-400); `None` is the area's default (T39.40).
    pub waterfall_px_h: Option<f32>,
    /// Width of the side panel with the cards, points (`SIDE_PX_MIN`-`SIDE_PX_MAX`; T39.4).
    pub side_px: f32,
    /// Dynamic range of the waterfall colours, dB (25-70).
    pub wf_range_db: f32,
    /// Brightness of the waterfall picture, percent (20-100); the picture only, not the decoding.
    pub wf_brightness_pct: u32,
    /// Automatic level of the waterfall (T39.3, default on): the dark and the bright end follow the noise floor and the
    /// loud parts of each row, and the contrast setting is then an offset. Off: the contrast setting is the whole range.
    pub wf_auto: bool,
    /// Direction of the waterfall picture: `"vertical"` (time down, the default) or `"horizontal"` (time to the right, frequency
    /// down, the callsigns at the right edge; T39.2).
    pub wf_orient: String,
    /// Span of the waterfall picture: `"full"` (default), `"wide"` (200-2000 Hz) or `"cw"`
    /// (300-1200 Hz); a display setting only.
    pub wf_span: String,
    /// The look of the waterfall (T39.22): an id of `waterfall_look::LOOKS`; the default is `classic` (T39.27).
    pub wf_look: String,
    /// Rows slide in between the steps of the engine (`true`), or jump a row at a time (T39.22).
    pub wf_smooth_scroll: bool,
    /// The picture is smoothed when it is scaled (`true`, the default), or drawn as sharp cells (T39.22).
    pub wf_smooth_image: bool,
    /// Fade of the old rows, percent 0-100 (T39.22).
    pub wf_fade_pct: u32,
    /// Columns a second of the horizontal waterfall, 1 to 31 (T38.16); the default is slower than the decoder's rows.
    pub wf_speed: u32,
    /// The decoded text stands on the waterfall: letters on the traces of the horizontal view (FUNC6.3), words beside those of the vertical one
    /// (FUNC6.4).
    pub wf_letters: bool,
    /// Rows a second of the vertical waterfall, 1 to 31 (D-4): its own setting, kept apart from `wf_speed`.
    pub wf_speed_v: u32,
    /// A glow around the bright parts of the picture (T39.22).
    pub wf_bloom: bool,
    /// A flash at the edge where a station keys (T39.22).
    pub wf_edge_flash: bool,
    /// The labels at the tones of the waterfall: the callsigns, or the frequency and speed (T39.22).
    pub wf_labels: bool,
    /// The level of the labels (M66, T66.4): `off`, `call` or `full` (an old `points` is read as `call`, T66.12b); empty until chosen (then `wf_labels`
    /// says: [`cw_lang::wf_label::LabelLevel::resolve`]).
    pub wf_label_level: String,
    /// The settings panel of the waterfall is open (T39.23; a window beside the picture, not modal).
    pub wf_panel_open: bool,
    /// Characters of text kept per channel (the oldest are dropped in steps of 1000), 500-100000.
    pub history_chars: usize,
    /// Callsign chips shown at most, 4-40.
    pub chips_max: usize,
    /// Age in seconds at which a chip has faded completely (it starts fading after 60 s), 90-1800.
    pub chip_fade_s: f64,
    /// Length of a session audio file, minutes, 5-240.
    pub session_segment_min: u32,
    /// Step of the arrow keys and the wheel over the waterfall, Hz (1-50); Shift gives five steps.
    pub tune_step_hz: f64,
    /// Beep on an alarm (T15.10).
    pub alert_sound: bool,
    /// Volume of the alarm beep, 0 to 1.
    pub alert_volume: f32,
    /// Output device of the beep (`None` = the system default).
    pub alert_device: Option<String>,
    /// Output device of the sound of a track of an IQ recording (T43.8; `None` = the system default). Not the device of the alarms.
    pub listen_device: Option<String>,
    /// The SDR as a source of the signal (M44, T44.10).
    pub sdr: crate::sdr::SdrSettings,
}

/// Default size of the decoded text, points.
pub const DEFAULT_TEXT_SIZE_PT: f32 = 20.0;
/// The RTTY rates offered as buttons, Bd (the free field is in the advanced section).
pub const RTTY_BAUD_PRESETS: [f64; 3] = [45.45, 50.0, 75.0];
/// The RTTY shifts offered as buttons, Hz. The receiver supports 50 to 900 Hz (SPEC §17; 425 and 850 Hz
/// through the wide front end, decision 2026-11-30).
pub const RTTY_SHIFT_PRESETS: [f64; 5] = [85.0, 170.0, 200.0, 425.0, 850.0];

/// The preset that `value` is (within 0.005), if any.
pub fn preset_of(value: f64, presets: &[f64]) -> Option<f64> {
    presets.iter().copied().find(|p| (p - value).abs() < 0.005)
}

/// The most watched callsigns kept in the list.
pub const WATCH_MAX: usize = 40;

/// Splits what the operator typed (commas, spaces, semicolons) into upper-case entries.
pub fn parse_watch(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_uppercase)
        .collect()
}

/// The list as loaded or changed: upper case, trimmed, without empty entries or repeats, at most
/// [`WATCH_MAX`] entries of at most 20 characters.
pub fn clean_watch(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in list {
        let c = c.trim().to_uppercase();
        if c.is_empty() || c.chars().count() > 20 || out.contains(&c) {
            continue;
        }
        out.push(c);
        if out.len() == WATCH_MAX {
            break;
        }
    }
    out
}

/// Limits of the waterfall brightness, percent.
pub const WF_BRIGHTNESS_RANGE: (u32, u32) = (20, 100);
/// Default text kept per channel, characters.
pub const DEFAULT_HISTORY_CHARS: usize = 4000;
/// Limits of the text kept per channel, characters.
pub const HISTORY_CHARS_RANGE: (usize, usize) = (500, 100_000);
/// Default number of callsign chips.
pub const DEFAULT_CHIPS_MAX: usize = 12;
/// Limits of the number of chips.
pub const CHIPS_MAX_RANGE: (usize, usize) = (4, 40);
/// Default age at which a chip has faded completely, seconds.
pub const DEFAULT_CHIP_FADE_S: f64 = 300.0;
/// Limits of that age, seconds (a chip starts to fade after 60 s).
pub const CHIP_FADE_RANGE: (f64, f64) = (90.0, 1800.0);
/// Default length of a session audio file, minutes.
pub const DEFAULT_SEGMENT_MIN: u32 = 60;
/// Limits of that length, minutes.
pub const SEGMENT_MIN_RANGE: (u32, u32) = (5, 240);
/// Default step of the tuning keys and the wheel, Hz.
pub const DEFAULT_TUNE_STEP_HZ: f64 = 10.0;
/// Smallest and largest tuning step, Hz.
pub const TUNE_STEP_RANGE: (f64, f64) = (1.0, 50.0);
/// Smallest and largest size of the decoded text, points.
pub const TEXT_SIZE_RANGE: (f32, f32) = (12.0, 48.0);
/// Smallest window size (width, height), points.
pub const MIN_WINDOW: (f32, f32) = (640.0, 360.0);

/// True when a stored window rectangle (x, y, width, height) can be used: finite, not smaller
/// than the minimum size and, when the monitor size is known, with a visible part of it on the
/// screen (at least 100 points in each direction).
pub fn window_usable(w: [f32; 4], monitor: Option<(f32, f32)>) -> bool {
    rect_usable(w, MIN_WINDOW, monitor)
}

/// Like [`window_usable`] for a window with another minimum size (the bar, T15.12).
pub fn rect_usable(w: [f32; 4], min: (f32, f32), monitor: Option<(f32, f32)>) -> bool {
    if !w.iter().all(|v| v.is_finite()) {
        return false;
    }
    let [x, y, width, height] = w;
    if width < min.0 || height < min.1 {
        return false;
    }
    match monitor {
        Some((mw, mh)) => {
            x + width > 100.0 && y + height > 100.0 && x < mw - 100.0 && y < mh - 100.0
        }
        None => x.abs() < 20_000.0 && y.abs() < 20_000.0,
    }
}

/// Smallest width of the side panel with the cards, points (T39.4).
pub const SIDE_PX_MIN: f32 = 200.0;
/// Largest width of the side panel with the cards, points (T39.4).
pub const SIDE_PX_MAX: f32 = 520.0;
/// Width of the side panel before anyone drags it, points (the program's first width).
pub const SIDE_PX_DEFAULT: f32 = 300.0;

/// A stored width of the side panel limited to the range; a number that is not finite takes the default.
pub fn clamp_side_px(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(SIDE_PX_MIN, SIDE_PX_MAX)
    } else {
        SIDE_PX_DEFAULT
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            device: None,
            decoder_single: default_decoder().as_str().into(),
            decoder_multi: default_decoder().as_str().into(),
            mode: ModeChoice::Single.as_str().into(),
            target_hz: 600.0,
            rtty_enabled: false,
            rtty: Default::default(),
            input_channel: "left".into(),
            capture_hz: 100.0,
            max_channels: 16,
            defaults_rev: DEFAULTS_REV,
            afc: true,
            models_dir: "models".into(),
            uncertain_below: 0.6,
            unreadable_below: 0.3,
            show_unreadable: true,
            context: true,
            context_rolling: true,
            rtty_context: false,
            second_opinion: true,
            later_sound: false,
            lm_path: "models/lm-v1.json".into(),
            scp_path: "data/MASTER.SCP".into(),
            cty_path: "data/cty.dat".into(),
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ProfileChoice::General,
            exchange: ExchangeChoice::Any,
            exchange_list_path: String::new(),
            dx_call: String::new(),
            tnc_port: String::new(),
            contest_id: String::new(),
            rig_source: "off".into(),
            rig_addr: DEFAULT_RIG_ADDR.into(),
            rig_flrig_addr: DEFAULT_FLRIG_ADDR.into(),
            rig_manual_hz: 0.0,
            rig_display: "signal".into(),
            rig_pitch_hz: DEFAULT_RIG_PITCH_HZ,
            rig_tune: false,
            rig_axis_rf: false,
            n1mm_enabled: false,
            n1mm_port: crate::n1mm::DEFAULT_PORT,
            n1mm_follow: true,
            n1mm_close: true,
            n1mm_seen_call: String::new(),
            n1mm_seen_contest: String::new(),
            spots_enabled: false,
            spots_port: cw_spots::server::DEFAULT_PORT,
            session_log: true,
            session_audio: false,
            session_dir: String::new(),
            session_keep_days: 0,
            language: "pl".into(),
            theme: "dark".into(),
            safe_colors: false,
            text_size_pt: 24.0,
            workspace: "ragchew".into(),
            workspaces: None,
            side_card: "qso".into(),
            paragraph_timestamps: true,
            show_qso_notes: true,
            learn_unit: cw_lang::reveal::RevealUnit::default().as_str().into(),
            learn_lag: cw_lang::reveal::DEFAULT_LAG,
            learn_mask: true,
            learn_monitor: false,
            learn_volume: 0.5,
            learn_speed: 1.0,
            learn_farns: 1.0,
            learn_keybar: true,
            learn_quiz: false,
            learn_origin: true,
            learn_origin_hint: false,
            learn_repeats: true,
            learn_trace: true,
            learn_hand: true,
            learn_auto: false,
            learn_tone_on: true,
            learn_tone_hz: 600.0,
            learn_stations_collapsed: true,
            learn_sound_open: false,
            learn_aids_open: false,
            radar_collapsed: false,
            exchange_collapsed: false,
            sap_own_wpm: cw_lang::sap::DEFAULT_OWN_WPM,
            sap_strategy: cw_lang::sap::Strategy::Easy.as_str().into(),
            radar_forecast: false,
            radar_settings_open: false,
            learn_max_wpm: cw_lang::station_grade::Limits::default().max_wpm,
            learn_min_snr: cw_lang::station_grade::Limits::default().min_snr_db,
            monitor_device: None,
            // on by default (T39.13): the callsigns at the tones of the horizontal waterfall come from these cards
            per_channel_cards: true,
            dx_listen: false,
            listen_only: false,
            card_engine: "legacy".to_string(),
            window: None,
            my_call: String::new(),
            watch_calls: Vec::new(),
            alert_near: true,
            alert_partial: true,
            alert_attention: true,
            alert_sound: false,
            alternatives: "inline".into(),
            dim_low_confidence: true,
            alt_min_prob: 0.25,
            alt_max_conf: 0.9,
            compact_size: [900.0, 110.0],
            compact_window: None,
            compact_decorations: true,
            always_on_top: false,
            waterfall_px: 110.0,
            waterfall_px_h: None,
            side_px: SIDE_PX_DEFAULT,
            wf_range_db: 45.0,
            wf_brightness_pct: 100,
            wf_auto: true,
            wf_orient: "vertical".into(),
            wf_span: "full".into(),
            wf_look: "classic".into(),
            wf_smooth_scroll: false,
            wf_smooth_image: true,
            wf_fade_pct: 0,
            wf_speed: WF_SPEED_DEFAULT,
            wf_letters: true,
            wf_speed_v: WF_SPEED_V_DEFAULT,
            wf_bloom: false,
            wf_edge_flash: false,
            wf_labels: true,
            wf_label_level: String::new(),
            wf_panel_open: false,
            history_chars: DEFAULT_HISTORY_CHARS,
            chips_max: DEFAULT_CHIPS_MAX,
            chip_fade_s: DEFAULT_CHIP_FADE_S,
            session_segment_min: DEFAULT_SEGMENT_MIN,
            tune_step_hz: DEFAULT_TUNE_STEP_HZ,
            alert_volume: 0.3,
            alert_device: None,
            listen_device: None,
            sdr: crate::sdr::SdrSettings::default(),
        }
    }
}

/// Whether the text of a settings file has the setting `key`.
fn has_key(text: &str, key: &str) -> bool {
    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text)
        .is_ok_and(|file| file.contains_key(key))
}

/// Reads the settings file. An antivirus or a backup may hold the file for a moment, so a failed read is tried twice more; a
/// missing file and one with wrong contents are not.
fn read_settings_text(path: &Path) -> std::io::Result<String> {
    use std::io::ErrorKind;
    let read = || cw_core::limits::read_text_capped(path, cw_core::limits::MAX_SETTINGS_BYTES);
    for _ in 0..2 {
        match read() {
            Err(e) if !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
    read()
}

/// Renames a settings file that cannot be used to `<name>.bak`, so that the next save does not write over it. True when no such
/// file is in the way any more.
pub fn set_aside(path: &Path) -> bool {
    let mut bak = path.as_os_str().to_owned();
    bak.push(".bak");
    match std::fs::rename(path, PathBuf::from(bak)) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

impl Settings {
    /// The speed of the picture in the current direction (D-4): the horizontal `wf_speed` or the vertical `wf_speed_v`, in
    /// columns (horizontal) or rows (vertical) a second. The setting of the other direction is kept when the direction changes.
    pub fn wf_speed_now(&self) -> u32 {
        if self.wf_orient == "horizontal" {
            self.wf_speed
        } else {
            self.wf_speed_v
        }
    }

    /// Reads the file (a missing, empty or corrupt file gives the defaults) and also says what
    /// was wrong with a file that exists but cannot be used (empty files count as missing). A file that cannot be read at all
    /// (locked by another program, no rights, not UTF-8, too big) is told like a corrupt one: it holds somebody's settings.
    ///
    /// A file from before the letters on the waterfall (FUNC6.3) has the old default speed of the horizontal view written in it, also when nobody
    /// ever touched the setting: such a 4 becomes 8, once. Any other speed stays, and so does a 4 chosen later.
    pub fn load_checked(path: &Path) -> (Settings, Option<String>) {
        let text = match read_settings_text(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return (Settings::default(), None)
            }
            Err(e) => return (Settings::default(), Some(e.to_string())),
        };
        if text.trim().is_empty() {
            return (Settings::default(), None);
        }
        match serde_json::from_str::<Settings>(&text) {
            Ok(s) => {
                let mut s = s.with_new_defaults().sanitized();
                s.normalize_workspaces();
                if s.wf_speed == WF_SPEED_OLD_DEFAULT && !has_key(&text, "wf_letters") {
                    s.wf_speed = WF_SPEED_DEFAULT;
                }
                (s, None)
            }
            Err(e) => (Settings::default(), Some(e.to_string())),
        }
    }

    /// Takes over, once, a default that changed after the file was written: a stored 8 channels, the old default, becomes 16
    ///. Any other number stays, and so does an 8 chosen afterwards. The second opinion goes on:
    /// it was off by default for a while (T67.25), every setting is stored, and so a stored `false` does not tell who chose it (T67.30,
    /// decision of 2026-12-26). One switched off afterwards stays off.
    fn with_new_defaults(mut self) -> Settings {
        if self.defaults_rev < 1 && self.max_channels == 8 {
            self.max_channels = Settings::default().max_channels;
        }
        if self.defaults_rev < 3 {
            self.second_opinion = Settings::default().second_opinion;
        }
        self.defaults_rev = DEFAULTS_REV;
        self
    }

    /// Limits values that would make no sense for the engine.
    pub fn sanitized(mut self) -> Settings {
        let finite = |v: f64, default: f64| if v.is_finite() { v } else { default };
        // a stored pair that no longer fits: the centre is fitted, shift, rate and polarity are kept
        if !self.rtty.tuning_ok() {
            self.rtty = self.rtty.repaired();
        }
        if self.rtty_enabled {
            self.mode = "single".into();
        }
        self.input_channel = cw_audio::ChannelSelect::parse(&self.input_channel)
            .as_str()
            .into();
        self.target_hz = finite(self.target_hz, 600.0).clamp(
            cw_engine::waterfall::TUNE_MIN_HZ,
            cw_engine::waterfall::TUNE_MAX_HZ,
        );
        self.capture_hz = finite(self.capture_hz, 100.0).clamp(10.0, 500.0);
        self.max_channels = self.max_channels.clamp(1, 32);
        let unit = |v: f32, default: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                default
            }
        };
        self.lm_weight = if self.lm_weight.is_finite() {
            self.lm_weight.clamp(0.0, 5.0)
        } else {
            0.1
        };
        self.call_bonus = if self.call_bonus.is_finite() {
            self.call_bonus.clamp(0.0, 20.0)
        } else {
            4.0
        };
        self.sdr = self.sdr.clone().sanitized();
        let learn = self.learn_reveal();
        self.learn_unit = learn.unit.as_str().into();
        self.learn_lag = self.learn_lag.min(learn.unit.stored_max_lag());
        self.learn_tone_hz = if self.learn_tone_hz.is_finite() {
            self.learn_tone_hz.clamp(
                cw_stretch::shift::MIN_TARGET_HZ as f32,
                cw_stretch::shift::MAX_TARGET_HZ as f32,
            )
        } else {
            600.0
        };
        let sap = self.sap_profile();
        self.sap_own_wpm = sap.own_wpm;
        self.sap_strategy = sap.strategy.as_str().into();
        let limits = self.learn_limits();
        self.learn_max_wpm = limits.max_wpm;
        self.learn_min_snr = limits.min_snr_db;
        self.dx_call = self.dx_call.trim().to_uppercase();
        self.my_call = self.my_call.trim().to_uppercase();
        self.watch_calls = clean_watch(&self.watch_calls);
        let ok = |v: f32| v.is_finite() && (0.0..=20_000.0).contains(&v);
        self.compact_size = if ok(self.compact_size[0]) && ok(self.compact_size[1]) {
            [
                self.compact_size[0].max(480.0),
                self.compact_size[1].max(80.0),
            ]
        } else {
            [900.0, 110.0]
        };
        if self.compact_window.is_some_and(|w| {
            !w.iter().all(|v| v.is_finite() && v.abs() < 20_000.0) || w[2] < 480.0 || w[3] < 80.0
        }) {
            self.compact_window = None;
        }
        self.alternatives = AltMode::parse(&self.alternatives).as_str().into();
        let prob = |v: f32, d: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { d };
        self.alt_min_prob = prob(self.alt_min_prob, 0.25);
        self.alt_max_conf = prob(self.alt_max_conf, 0.9);
        self.waterfall_px = if self.waterfall_px.is_finite() {
            self.waterfall_px.clamp(60.0, 400.0)
        } else {
            170.0
        };
        self.waterfall_px_h = self
            .waterfall_px_h
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(60.0, 400.0));
        self.side_px = clamp_side_px(self.side_px);
        if !cw_engine::waterfall::SPAN_NAMES.contains(&self.wf_span.as_str()) {
            self.wf_span = "full".into();
        }
        self.wf_range_db = if self.wf_range_db.is_finite() {
            self.wf_range_db.clamp(25.0, 70.0)
        } else {
            45.0
        };
        self.wf_brightness_pct = self
            .wf_brightness_pct
            .clamp(WF_BRIGHTNESS_RANGE.0, WF_BRIGHTNESS_RANGE.1);
        if self.wf_orient != "horizontal" {
            self.wf_orient = "vertical".into();
        }
        if !crate::waterfall_look::LOOKS
            .iter()
            .any(|l| l.id == self.wf_look)
        {
            self.wf_look = "classic".into();
        }
        self.wf_fade_pct = self.wf_fade_pct.min(100);
        self.wf_speed = self
            .wf_speed
            .clamp(crate::waterfall::SPEED_MIN, crate::waterfall::SPEED_MAX);
        self.wf_speed_v = self
            .wf_speed_v
            .clamp(crate::waterfall::SPEED_MIN, crate::waterfall::SPEED_MAX);
        self.history_chars = self
            .history_chars
            .clamp(HISTORY_CHARS_RANGE.0, HISTORY_CHARS_RANGE.1);
        self.chips_max = self.chips_max.clamp(CHIPS_MAX_RANGE.0, CHIPS_MAX_RANGE.1);
        self.chip_fade_s = if self.chip_fade_s.is_finite() {
            self.chip_fade_s.clamp(CHIP_FADE_RANGE.0, CHIP_FADE_RANGE.1)
        } else {
            DEFAULT_CHIP_FADE_S
        };
        self.session_segment_min = self
            .session_segment_min
            .clamp(SEGMENT_MIN_RANGE.0, SEGMENT_MIN_RANGE.1);
        self.tune_step_hz = if self.tune_step_hz.is_finite() {
            self.tune_step_hz
                .round()
                .clamp(TUNE_STEP_RANGE.0, TUNE_STEP_RANGE.1)
        } else {
            DEFAULT_TUNE_STEP_HZ
        };
        self.alert_volume = if self.alert_volume.is_finite() {
            self.alert_volume.clamp(0.0, 1.0)
        } else {
            0.3
        };
        self.tnc_port = self.tnc_port.trim().to_string();
        // the source N1MM needs the data of N1MM
        let known = ["off", "manual", "rigctld", "flrig"].contains(&self.rig_source.as_str())
            || (self.rig_source == "n1mm" && self.n1mm_enabled);
        if !known {
            self.rig_source = "off".into();
        }
        if self.n1mm_port < SPOTS_PORT_MIN {
            self.n1mm_port = crate::n1mm::DEFAULT_PORT;
        }
        for seen in [&mut self.n1mm_seen_call, &mut self.n1mm_seen_contest] {
            // the reader cuts the texts of the packets at the same length
            *seen = seen.chars().take(64).collect();
        }
        self.rig_addr = self.rig_addr.trim().to_string();
        if self.rig_addr.is_empty() || self.rig_addr.len() > 255 {
            self.rig_addr = DEFAULT_RIG_ADDR.into();
        }
        self.rig_flrig_addr = self.rig_flrig_addr.trim().to_string();
        if self.rig_flrig_addr.is_empty() || self.rig_flrig_addr.len() > 255 {
            self.rig_flrig_addr = DEFAULT_FLRIG_ADDR.into();
        }
        if !(self.rig_manual_hz.is_finite()
            && (cw_rig::FREQ_MIN_HZ..=cw_rig::FREQ_MAX_HZ).contains(&self.rig_manual_hz))
        {
            self.rig_manual_hz = 0.0;
        }
        if !["signal", "carrier"].contains(&self.rig_display.as_str()) {
            self.rig_display = "signal".into();
        }
        self.rig_pitch_hz = if self.rig_pitch_hz.is_finite() {
            self.rig_pitch_hz
                .clamp(RIG_PITCH_RANGE.0, RIG_PITCH_RANGE.1)
        } else {
            DEFAULT_RIG_PITCH_HZ
        };
        if self.spots_port < SPOTS_PORT_MIN {
            self.spots_port = cw_spots::server::DEFAULT_PORT;
        }
        self.session_keep_days = self.session_keep_days.min(3650);
        self.language = crate::strings::Lang::parse(&self.language).code().into();
        self.text_size_pt = if self.text_size_pt.is_finite() {
            self.text_size_pt
                .clamp(TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1)
        } else {
            DEFAULT_TEXT_SIZE_PT
        };
        if ThemeChoice::parse(&self.theme).as_str() != self.theme {
            self.theme = ThemeChoice::parse(&self.theme).as_str().into();
        }
        if self.window.is_some_and(|w| !window_usable(w, None)) {
            self.window = None;
        }
        self.uncertain_below = unit(self.uncertain_below, 0.6);
        self.unreadable_below = unit(self.unreadable_below, 0.3).min(self.uncertain_below);
        self
    }

    /// Writes the file (creating its directory) through a temporary file, so a crash
    /// cannot leave a half-written settings file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // the stored copy of the active area is brought up to date before writing
        let mut synced = self.clone();
        synced.sync_workspace_store();
        let text = serde_json::to_string_pretty(&synced).map_err(std::io::Error::other)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        // on the disk before the rename: after a power cut the new name must not stand for an empty file
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    }

    /// How runner-up readings are shown.
    pub fn alt_policy(&self) -> AltPolicy {
        AltPolicy {
            // the RTTY decoder has no runner-up readings (T36.12)
            mode: if self.rtty_enabled {
                AltMode::Off
            } else {
                AltMode::parse(&self.alternatives)
            },
            min_prob: self.alt_min_prob,
            max_conf: self.alt_max_conf,
        }
    }

    /// The marking preset the thresholds match, or `Custom`.
    pub fn marking(&self) -> MarkingChoice {
        let near = |a: f32, b: f32| (a - b).abs() < 0.005;
        for p in MarkingChoice::PRESETS {
            if let Some((u, r, show)) = p.values() {
                let unreadable_ok = !show || near(self.unreadable_below, r);
                if show == self.show_unreadable && near(self.uncertain_below, u) && unreadable_ok {
                    return p;
                }
            }
        }
        MarkingChoice::Custom
    }

    /// Sets the thresholds of a preset (`Custom` changes nothing).
    pub fn set_marking(&mut self, c: MarkingChoice) {
        if let Some((u, r, show)) = c.values() {
            self.uncertain_below = u;
            self.unreadable_below = r;
            self.show_unreadable = show;
        }
    }

    /// The callsigns the alarm watches: the list plus, while the DX area is the active one, its
    /// DX callsign (when set). The page has the same rule.
    pub fn watch_effective(&self) -> Vec<String> {
        let mut v = self.watch_calls.clone();
        let dx = self.dx_call.trim().to_uppercase();
        if self.workspace_kind() == crate::workspace::Workspace::Dx
            && !dx.is_empty()
            && !v.contains(&dx)
        {
            v.push(dx);
        }
        v
    }

    /// The watched callsigns that alarm once and then stay quiet while they are heard: the DX callsign of the area when it is not
    /// also in the list the operator wrote himself (PD-3; the page has the same rule).
    pub fn watch_quiet(&self) -> Vec<String> {
        let dx = self.dx_call.trim().to_uppercase();
        if self.workspace_kind() == crate::workspace::Workspace::Dx
            && !dx.is_empty()
            && !self.watch_calls.contains(&dx)
        {
            vec![dx]
        } else {
            Vec::new()
        }
    }

    /// The palette choice.
    pub fn theme_choice(&self) -> ThemeChoice {
        ThemeChoice::parse(&self.theme)
    }

    /// The channel mode.
    pub fn mode_choice(&self) -> ModeChoice {
        ModeChoice::parse(&self.mode)
    }

    /// The decoder chosen for the current mode; unknown text means classic.
    pub fn decoder_choice(&self) -> DecoderChoice {
        let s = match self.mode_choice() {
            ModeChoice::Single => &self.decoder_single,
            ModeChoice::Multi => &self.decoder_multi,
        };
        DecoderChoice::parse(s).unwrap_or(DecoderChoice::Classic)
    }

    /// Engine mode for the current settings.
    pub fn engine_mode(&self) -> Mode {
        match self.mode_choice() {
            ModeChoice::Single => Mode::Single {
                target_hz: self.target_hz,
                capture_hz: self.capture_hz,
            },
            ModeChoice::Multi => Mode::Multi {
                max_channels: self.max_channels,
            },
        }
    }

    /// Decoder for the current mode; classic when the model is unknown or its directory is missing.
    pub fn decoder_kind(&self) -> DecoderKind {
        let exe = exe_dir();
        let cwd = std::env::current_dir().unwrap_or_default();
        self.decoder_kind_in(exe.as_deref(), &cwd)
    }

    /// Like [`Settings::decoder_kind`] with explicit search directories.
    pub fn decoder_kind_in(&self, exe_dir: Option<&Path>, cwd: &Path) -> DecoderKind {
        let model = self
            .decoder_choice()
            .model_name()
            .and_then(|n| find_model(&self.models_dir, n, exe_dir, cwd));
        match model {
            Some(model_dir) => DecoderKind::Neural { model_dir },
            None => DecoderKind::Classic,
        }
    }

    /// The context profile for these settings, and a message when something had to be given up
    /// (a list file that is missing or empty falls back to "any field", a callsign that is not
    /// one means no callsign).
    pub fn context_profile(
        &self,
        exe_dir: Option<&Path>,
        cwd: &Path,
    ) -> (ContextProfile, Option<String>) {
        match self.profile {
            ProfileChoice::General => (ContextProfile::General, None),
            ProfileChoice::Contest => {
                let any = ContextProfile::Contest {
                    exchange: ExchangeFormat::RstAny,
                };
                // a contest of the catalogue sets the exchange; an unknown id falls back to Custom
                let mut note = None;
                let id = self.contest_id.trim();
                if !id.is_empty() {
                    match load_catalogue(exe_dir, cwd) {
                        Ok(cat) => match cat.get(id) {
                            Some(e) => return (e.profile(), None),
                            None => note = Some(fill(txt().note_no_contest, &[id])),
                        },
                        Err(e) => note = Some(fill(txt().note_catalogue, &[&e])),
                    }
                }
                let exchange = match self.exchange {
                    ExchangeChoice::Zone => ExchangeFormat::RstZone,
                    ExchangeChoice::Serial => ExchangeFormat::RstSerial,
                    ExchangeChoice::Any => ExchangeFormat::RstAny,
                    ExchangeChoice::List => {
                        let loaded = find_file(&self.exchange_list_path, exe_dir, cwd)
                            .ok_or_else(|| {
                                fill(txt().note_list_missing, &[&self.exchange_list_path])
                            })
                            .and_then(|f| {
                                cw_core::limits::read_text_capped(
                                    &f,
                                    cw_core::limits::MAX_TEXT_FILE_BYTES,
                                )
                                .map_err(|e| e.to_string())
                            })
                            .and_then(|t| {
                                ExchangeFormat::list_from_text(&t).map_err(|e| e.to_string())
                            });
                        match loaded {
                            Ok(list) => ExchangeFormat::RstList(list),
                            Err(e) => {
                                return (any, Some(fill(txt().note_list_error, &[&e])));
                            }
                        }
                    }
                };
                (ContextProfile::Contest { exchange }, note)
            }
            ProfileChoice::Dx => {
                let call = self.dx_call.trim().to_uppercase();
                if call.is_empty() {
                    (ContextProfile::Dx { dx_call: None }, None)
                } else if valid_call(&call) {
                    (
                        ContextProfile::Dx {
                            dx_call: Some(call),
                        },
                        None,
                    )
                } else {
                    (
                        ContextProfile::Dx { dx_call: None },
                        Some(fill(txt().note_bad_dx_call, &[&call])),
                    )
                }
            }
        }
    }

    /// The country file: the configured one, else `databases/cty.dat` (each looked up next to the
    /// executable, then in the working directory).
    pub fn cty_file(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
        find_file(&self.cty_path, exe_dir, cwd)
            .or_else(|| find_file("databases/cty.dat", exe_dir, cwd))
    }

    /// The language model of the "revise as it goes" configuration (T48.10): next to the configured model file, else
    /// `models/lm-ragchew-open-v2.json` (next to the executable, then in the working directory).
    pub fn rolling_lm_file(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
        let name = cw_engine::ROLLING_LM_FILE;
        find_file(&self.lm_path, exe_dir, cwd)
            .map(|p| p.with_file_name(name))
            .filter(|p| p.is_file())
            .or_else(|| find_file(&format!("models/{name}"), exe_dir, cwd))
    }

    /// The character model of the second opinion: `lm-v1.json` next to the configured language model file, else in `models/` (each
    /// looked up next to the executable, then in the working directory).
    pub fn second_lm_file(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
        let name = cw_engine::SECOND_LM_FILE;
        find_file(&self.lm_path, exe_dir, cwd)
            .map(|p| p.with_file_name(name))
            .filter(|p| p.is_file())
            .or_else(|| find_file(&format!("models/{name}"), exe_dir, cwd))
    }

    /// The second opinion for a context: `None` when the switch is off or the character model file is missing (never a failed
    /// start). `at_once` is how many readings may run at the same time (0 = no limit). It reads whole transmissions, as for the tracks
    /// of a band; [`Settings::context_config`] has it read parts.
    fn second_opinion_for(
        &self,
        at_once: usize,
        exe_dir: Option<&Path>,
        cwd: &Path,
    ) -> Option<cw_engine::SecondOpinion> {
        if !self.second_opinion {
            return None;
        }
        Some(cw_engine::SecondOpinion {
            lm_path: self.second_lm_file(exe_dir, cwd)?,
            at_once,
            talk: false,
            in_parts: false,
            later_sound: false,
            one_station: false,
            foreign: None,
        })
    }

    /// A data file of the "revise as it goes" configuration: `data/<name>` (the package), else `databases/<name>` (the repository).
    fn rolling_data_file(name: &str, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
        find_file(&format!("data/{name}"), exe_dir, cwd)
            .or_else(|| find_file(&format!("databases/{name}"), exe_dir, cwd))
    }

    /// The English word list of the "revise as it goes" configuration, if it is there.
    pub fn rolling_words_file(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<PathBuf> {
        Self::rolling_data_file(cw_engine::ROLLING_WORDS_FILE, exe_dir, cwd)
    }

    /// The callsigns of ordinary traffic (T67.68) for a decoder of one station or, with `many`, of many: the file, when it is there and the
    /// profile of the settings uses it. The engine leaves out a file that is no such list.
    pub fn active_calls_file(
        &self,
        many: bool,
        exe_dir: Option<&Path>,
        cwd: &Path,
    ) -> Option<PathBuf> {
        (self.wants_active_calls(many))
            .then(|| crate::models::find_active_calls(exe_dir, cwd))
            .flatten()
    }

    /// Whether the profile of these settings uses the callsigns of ordinary traffic. Cheap: every frame asks it.
    pub fn wants_active_calls(&self, many: bool) -> bool {
        self.profile == ProfileChoice::General
            && cw_engine::active_calls_wanted(&ContextProfile::General, many)
    }

    /// Which files of the "revise as it goes" configuration are there (the Context tab says what is missing).
    pub fn rolling_setup(&self, exe_dir: Option<&Path>, cwd: &Path) -> RollingSetup {
        if self.rolling_lm_file(exe_dir, cwd).is_none() {
            RollingSetup::NoModel
        } else if self.rolling_words_file(exe_dir, cwd).is_none() {
            RollingSetup::NoWordList
        } else {
            RollingSetup::Full
        }
    }

    /// The context configuration for a file decoding (IQ) and for what must not revise as it goes: switched on and the language
    /// model file exists (looked up next to the executable, then in the working directory); never segments, never the values of
    /// `cw_engine::rolling_context`.
    pub fn context_config_plain(
        &self,
        exe_dir: Option<&Path>,
        cwd: &Path,
    ) -> Option<ContextConfig> {
        if !self.context {
            return None;
        }
        let lm_path = find_file(&self.lm_path, exe_dir, cwd)?;
        let cty_path = self.cty_file(exe_dir, cwd);
        Some(ContextConfig {
            second: self.second_opinion_for(0, exe_dir, cwd),
            cty_path,
            lm_path,
            scp_path: find_book(&self.scp_path, exe_dir, cwd),
            active_path: self.active_calls_file(true, exe_dir, cwd),
            lm_weight: self.lm_weight,
            call_bonus: self.call_bonus,
            profile: self.context_profile(exe_dir, cwd).0,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            // the program has no control for the mode models yet (not a UI change)
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
        })
    }

    /// Whether "wait longer, correct better" is on in this work area: the Ragchew area only (the Learn area has the same profile).
    pub fn waits_for_later_sound(&self) -> bool {
        self.later_sound && self.workspace_kind() == crate::workspace::Workspace::Ragchew
    }

    /// The context configuration of the live engine when it is switched on and the language model file exists. With "revise as it
    /// goes" (on, general profile only) it is the configuration of `cw_engine::rolling_context` (T48.13): the model
    /// `lm-ragchew-open-v2`, the word lists, the fixed weights. A missing ragchew model leaves the segments and today's model,
    /// weight and no word bonus; a missing word list leaves its values without the word bonus ([`Settings::rolling_setup`]).
    /// A contest or DX area is as before.
    pub fn context_config(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<ContextConfig> {
        let second = self.second_opinion_for(live_second_readings(), exe_dir, cwd);
        let many = self.mode_choice() == ModeChoice::Multi;
        let base = ContextConfig {
            active_path: self.active_calls_file(many, exe_dir, cwd),
            // the live engine, one station or many: the text is read in parts, so that the corrections come soon; not where another station
            // spoils it, which an engine for many ignores
            second: second.map(|s| cw_engine::SecondOpinion {
                in_parts: true,
                later_sound: self.waits_for_later_sound(),
                one_station: true,
                ..s
            }),
            ..self.context_config_plain(exe_dir, cwd)?
        };
        if !(self.context_rolling && self.profile == ProfileChoice::General) {
            return Some(base);
        }
        let Some(lm) = self.rolling_lm_file(exe_dir, cwd) else {
            return Some(ContextConfig {
                rolling: true,
                ..base
            });
        };
        // beside the model of the English conversations; without it every conversation is read as an English one
        let foreign = Some(lm.with_file_name(cw_engine::FOREIGN_LM_FILE)).filter(|p| p.is_file());
        let base = ContextConfig {
            second: base
                .second
                .map(|s| cw_engine::SecondOpinion { foreign, ..s }),
            ..base
        };
        let words = self.rolling_words_file(exe_dir, cwd);
        let abbrev = Self::rolling_data_file(cw_engine::ROLLING_ABBREV_FILE, exe_dir, cwd);
        Some(cw_engine::rolling_context(base, lm, words, abbrev))
    }

    /// The context configuration of the mode "Band" (live SDR, T67.7): that of an IQ file when the context and the second opinion
    /// are both on, else `None` (no context at all, as before). The second readings have no limit of their own (`at_once: 0`,
    /// T44.36): the searches of a live band run in place on the threads of its pool, so those threads are the limit. A limit
    /// below their number made a thread wait (the whole step of the band waited with it) and then left the reading out, so the
    /// events depended on the time.
    pub fn context_config_band(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<ContextConfig> {
        if !self.second_opinion {
            return None;
        }
        let base = self.context_config_plain(exe_dir, cwd)?;
        base.second.as_ref()?;
        Some(base)
    }

    /// The context configuration of the RTTY receiver: the callsign book (looked up as for the CW context), so that the callsign
    /// candidates get the marks `√` and `≈` (T52.4), and with the switch `rtty_context` on and the language model file there, what
    /// the text is corrected with after a transmission (T69.2, `cw_engine::rtty_context`). The "Context" switch of CW does not matter;
    /// `None` when there is nothing to give.
    pub fn rtty_context_config(&self, exe_dir: Option<&Path>, cwd: &Path) -> Option<ContextConfig> {
        let scp_path = find_book(&self.scp_path, exe_dir, cwd);
        let lm = self
            .rtty_context
            .then(|| find_file(&self.lm_path, exe_dir, cwd))
            .flatten();
        let Some(lm_path) = lm else {
            // no language model named: the engine reads the book alone
            scp_path.as_ref()?;
            return Some(cw_engine::rtty_context(
                PathBuf::new(),
                scp_path,
                ContextProfile::General,
            ));
        };
        let id = self.contest_id.trim();
        let catalogue = (self.profile == ProfileChoice::Contest && !id.is_empty())
            .then(|| load_catalogue(exe_dir, cwd).ok())
            .flatten();
        let chosen = catalogue.as_ref().and_then(|c| c.get(id));
        Some(cw_engine::rtty_context(
            lm_path,
            scp_path,
            cw_engine::rtty_profile(chosen),
        ))
    }

    /// The context configuration the engine of the given receiver gets: for RTTY
    /// [`Settings::rtty_context_config`], for the CW channels [`Settings::context_config`].
    pub fn receiver_context(
        &self,
        rtty: bool,
        exe_dir: Option<&Path>,
        cwd: &Path,
    ) -> Option<ContextConfig> {
        if rtty {
            self.rtty_context_config(exe_dir, cwd)
        } else {
            self.context_config(exe_dir, cwd)
        }
    }

    /// Engine configuration for a capture at `sample_rate` (spectrum rows are enabled: the GUI draws them).
    pub fn to_engine_config(&self, sample_rate: u32) -> EngineConfig {
        EngineConfig {
            rtty: self.rtty_enabled.then(|| self.rtty.clone()),
            sample_rate,
            mode: self.engine_mode(),
            decoder: self.decoder_kind(),
            afc: self.afc,
            emit_spectrum: true,
            capture_features: false,
            context: self.receiver_context(
                self.rtty_enabled,
                exe_dir().as_deref(),
                &std::env::current_dir().unwrap_or_default(),
            ),
        }
    }
}

/// Which files of the "revise as it goes" configuration are there (T48.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollingSetup {
    /// The ragchew model and the word list: the whole configuration.
    Full,
    /// No word list: the configuration without the word bonus.
    NoWordList,
    /// No ragchew model: segments with the model, weight and word list of before.
    NoModel,
}

/// Where the contest catalogue is looked for: `data\contests.json` next to the program (the
/// package) or `contests/contests.json` in the working directory (the repository).
pub const CATALOGUE_PATHS: [&str; 2] = ["data/contests.json", "contests/contests.json"];

/// The contest catalogue (T10.7) with the operator's own entries
/// (`%APPDATA%\ModernCwDecoder\contests.json`, if present) merged over it.
pub fn load_catalogue(exe_dir: Option<&Path>, cwd: &Path) -> Result<Catalogue, String> {
    let path = CATALOGUE_PATHS
        .iter()
        .find_map(|p| find_file(p, exe_dir, cwd))
        .ok_or_else(|| txt().catalogue_missing.to_string())?;
    let mut cat = Catalogue::from_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let user = settings_path().with_file_name("contests.json");
    if user.is_file() {
        let u = Catalogue::from_file(&user).map_err(|e| format!("{}: {e}", user.display()))?;
        cat.merge_user(u);
    }
    Ok(cat)
}

/// `%APPDATA%\ModernCwDecoder\settings.json`; without `APPDATA` next to the executable.
pub fn settings_path() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(a) if !a.is_empty() => PathBuf::from(a)
            .join("ModernCwDecoder")
            .join("settings.json"),
        _ => exe_dir().unwrap_or_default().join("settings.json"),
    }
}

/// How many second readings of the live engine may run at the same time: half of `threads`, at least 1 (T67.7). The band mode
/// does not use it: its readings run on the threads of the band's pool ([`Settings::context_config_band`]).
pub fn second_readings_for(threads: usize) -> usize {
    (threads / 2).max(1)
}

/// [`second_readings_for`] with the processor's threads.
fn live_second_readings() -> usize {
    second_readings_for(std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod hostile_tests;
