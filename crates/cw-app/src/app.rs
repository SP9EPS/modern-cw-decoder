//! The application window: device selection, start/stop, panels.

use crate::alert::{Sounder, SounderFactory};
use crate::alert_ui::alert_history;
use crate::callpanel::{show_calls, CallPanel, PanelCtx};
use crate::demo;
use crate::settings::{
    exe_dir, find_file, find_model, load_catalogue, migrate_decoder, settings_path, DecoderChoice,
    ModeChoice, ProfileChoice, ProfileKey, Settings,
};
use crate::settings_ui::{Setting, SettingsTab};
use crate::source::RingSource;
use crate::state::AppState;
use crate::strings::{fill, s as txt};
use crate::textpanel::{show_table, Policy};
use crate::theme::{Theme, ThemeChoice};
use crate::tnc::TncOutput;
use crate::transcript::{copy_text, show_transcript, TranscriptCtx, TranscriptView};
use cw_audio::{list_input_devices, Capture, DeviceInfo};
use cw_engine::wav::{read_wav, read_wav_channel};
use cw_engine::{Command, ContextProfile, DecoderKind, EngineEvent, FileSource, Mode, Worker};
use cw_lang::calls::CallBook;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How long the status bar says "copied".
const COPIED_SHOWN: Duration = Duration::from_millis(1500);
/// How long the status bar keeps a note about the RTTY tuning.
pub(crate) const RTTY_NOTE_SHOWN: Duration = Duration::from_secs(6);
const REPAINT: Duration = Duration::from_millis(33);
/// Closed channels stay in the state for an hour (single view); the table hides them after 30 s itself.
pub(crate) const KEEP_CLOSED_S: f64 = 3600.0;
/// Text is trimmed in steps of this many characters, so the view does not creep on every character.
pub(crate) const TRIM_STEP: usize = 1000;
/// How long "Undo" is offered after Clear, seconds (the page has the same).
pub(crate) const CLEAR_UNDO_S: f32 = 10.0;

/// What the last frame of the main layout painted, for the tests of the layout (RU6-1).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LayoutProbe {
    /// Height of the scroll area of the callsigns and the alarms.
    pub calls_h: f32,
    /// Height left for the text under it.
    pub text_h: f32,
}

/// The main window.
pub struct CwApp {
    /// What the last frame painted (tests only).
    #[cfg(test)]
    pub(crate) layout_probe: LayoutProbe,
    pub(crate) state: AppState,
    pub(crate) worker: Option<Worker>,
    pub(crate) events: Option<Receiver<EngineEvent>>,
    pub(crate) capture: Option<Capture>,
    /// The SDR that is the source of the signal now (M44).
    pub(crate) sdr: Option<crate::sdr::SdrRun>,
    /// What the window keeps for the SDR besides the settings.
    pub(crate) sdr_ui: crate::sdr_ui::SdrUi,
    /// The band mode of the SDR (T44.11): the thread that scans the whole stream and decodes the signals.
    pub(crate) band: Option<crate::band::BandRun>,
    /// What the window keeps for the band mode.
    pub(crate) band_ui: crate::band_ui::BandUi,
    pub(crate) devices: Vec<DeviceInfo>,
    pub(crate) device: Option<String>,
    pub(crate) mode: ModeChoice,
    pub(crate) freq_hz: f64,
    /// Remembered decoder choice per mode (single, multi).
    pub(crate) decoder_by_mode: [DecoderChoice; 2],
    pub(crate) exe_dir: Option<PathBuf>,
    pub(crate) cwd: PathBuf,
    /// Settings fields without a control in the window (capture range, channel limit, AFC, models directory).
    pub(crate) extra: Settings,
    /// Where the settings are stored, and what was stored last.
    pub(crate) settings_path: PathBuf,
    pub(crate) last_saved: Settings,
    /// Cached lookup of the small and large model directories (refreshed with the device list).
    pub(crate) models: [Option<PathBuf>; 2],
    /// Whether the language model file exists (refreshed with the models).
    pub(crate) lm_available: bool,
    /// The profile settings last applied to the engine (what a change is compared with).
    pub(crate) profile_applied: ProfileKey,
    /// The profile and its warning for the current settings; read from disk (an exchange list)
    /// only when the settings change, not on every frame.
    pub(crate) profile_note: Option<(ContextProfile, Option<String>)>,
    /// Frequency last sent to a running engine.
    pub(crate) sent_freq_hz: f64,
    /// The recording in progress (the WAV file; the transcript goes next to it).
    pub(crate) rec_path: Option<PathBuf>,
    /// Path of the WAV file chosen in the dialog (or dropped on the window) last.
    pub(crate) wav_path: String,
    /// The control of the file that plays: pause, jumps and the place in it (T55.6); `None` for a capture.
    pub(crate) file_ctl: Option<cw_engine::FileControl>,
    /// The file that was played last, for its bar and for Start to go on from where it stopped (T55.6, T62.2).
    pub(crate) file_resume: Option<FileResume>,
    /// Where the slider of the file bar is dragged to, seconds, until it is let go.
    pub(crate) file_scrub: Option<f64>,
    /// The IQ recording that is open (T43.2): its panel stands in the place of the audio waterfall.
    pub(crate) iq_file: Option<crate::iq_file::IqOpen>,
    /// The wide-band view of the open IQ file: the build of its index and the picture (T43.3c).
    pub(crate) wide: Option<crate::wide_wf_ui::WideUi>,
    /// What a screenshot run sets in the view when it is made (`--iq-view` and the others).
    pub(crate) wide_preset: Option<demo::WidePreset>,
    /// Where the indexes of the wide-band views are kept (the cache folder of the program; the tests use their own).
    pub(crate) wide_cache: PathBuf,
    /// The frequency typed for an IQ file that went to audio ("Open as audio"), for when the same file is opened as IQ again.
    pub(crate) iq_typed_center: Option<(PathBuf, String)>,
    /// The next frame puts the keyboard focus on Start (after "Open as audio").
    pub(crate) focus_start: bool,
    /// A two-channel file plays as audio (its left channel) and can be opened as IQ (T43.2b): its path; the status bar offers
    /// "Open as IQ" while it stands. Cleared when another source starts or an IQ recording is opened.
    pub(crate) iq_offer: Option<PathBuf>,
    /// The IQ panel is drawn although a source runs (`--iq`, for the screenshots: the scene goes on behind the panel).
    pub(crate) iq_over_scene: bool,
    /// The view and the RTTY receiver that were chosen before an IQ file took the window (an IQ file is read in the "All" view); they come back
    /// when the file closes or a live source starts.
    pub(crate) mode_before_iq: Option<(ModeChoice, bool)>,
    /// The UTC anchor the open IQ file gave the window (the time of its first frame, when it says it), to take back when it closes.
    pub(crate) iq_anchor_set: Option<Option<f64>>,
    /// The file dialog of the "Open WAV..." buttons.
    pub(crate) wav_picker: crate::wavpicker::WavPicker,
    /// The dialog of the "Browse…" buttons of the path fields (its own picker: it never shares a dialog with the WAV one).
    pub(crate) path_picker: crate::wavpicker::WavPicker,
    /// The path field whose "Browse…" button opened the dialog in `path_picker`.
    pub(crate) path_target: Option<crate::pathpicker::PathField>,
    /// A file dialog that has the main window as its parent, made on the thread of the window in every frame
    /// (the dialog runs on a thread of its own and cannot ask the window for its handle).
    pub(crate) dialog_parent: Option<rfd::FileDialog>,
    /// Sample rate of the running source (capture or file).
    pub(crate) source_rate: Option<u32>,
    /// True while the frequency field is dragged or edited (nothing is saved meanwhile).
    pub(crate) freq_editing: bool,
    /// The RTTY settings the engine runs with: `extra.rtty` is copied here when no field is being
    /// dragged or typed in, so a drag does not retune the engine on every frame.
    pub(crate) rtty_applied: cw_rtty::RttyConfig,
    /// The RTTY receiver the running engine has (`None` = CW channels).
    pub(crate) rtty_sent: Option<cw_rtty::RttyConfig>,
    /// The AFC setting the running engine has (a change is sent as `Command::SetAfc`, no restart).
    pub(crate) afc_sent: bool,
    /// Whether the running engine reports the key-down stretches (`Command::SetKeyRuns`, T49.6); false after a new worker starts.
    pub(crate) keyruns_sent: bool,
    /// The callsign being typed in the bar (T24.2); `None` = shown, not edited.
    pub(crate) my_call_edit: Option<String>,
    /// Focus the callsign field in the next frame.
    pub(crate) my_call_fresh: bool,
    pub(crate) ui_error: Option<String>,
    /// The errors of the banner as they were when Esc or its button closed it (T39.44).
    pub(crate) error_closed: Option<String>,
    /// When the level was last above the quiet and the silent limits (the level words, T39.46).
    pub(crate) level_clock: crate::statusbar::LevelClock,
    /// Decoded text to N1MM's CW Reader (T12.5).
    pub(crate) tnc: TncOutput,
    /// The helper thread that reads the radio through `rigctld` (T40.5); `None` while the source is not `rigctld`.
    pub(crate) rig: Option<crate::rig::RigLink>,
    /// The address the thread was started for (a changed address starts a new one).
    pub(crate) rig_for: Option<String>,
    /// The fields of the tab "Radio" as typed (copied to the settings when the editing ends).
    pub(crate) rig_addr_edit: String,
    /// The same for the address of `flrig`.
    pub(crate) rig_flrig_edit: String,
    /// A tuning of the radio asked for and not yet confirmed (T40.6).
    pub(crate) rig_pending: Option<crate::rig::PendingTune>,
    /// The signal frequency of the radio the SDR dial last followed (so that the operator can move the dial between two moves of the radio).
    pub(crate) sdr_follow_last: Option<f64>,
    /// A note of the radio for the status bar (a refusal or a failure of the tuning) and when it was made.
    pub(crate) rig_note: Option<(String, std::time::Instant)>,
    /// The frequency and mode last written to the session log (T40.6), to write the next record only when they change.
    pub(crate) rig_logged: Option<(f64, &'static str)>,
    /// See `rig_addr_edit`: the typed frequency, kHz.
    pub(crate) rig_manual_edit: String,
    /// The spot server for a logger (M41, T41.4c); `None` while the setting is off or the server could not start.
    pub(crate) spots: Option<crate::spots_link::SpotsLink>,
    /// What the running server was started for (port, node); a change starts it anew.
    pub(crate) spots_for: Option<(u16, String)>,
    /// Why the server did not start (text of the error), while the setting wants it.
    pub(crate) spots_error: Option<crate::spots_link::SpotsStartError>,
    /// A changed wanted state of the server and since when it has stayed so (the restart waits for it to settle).
    pub(crate) spots_pending: Option<(Option<(u16, String)>, std::time::Instant)>,
    /// The anchor of the window's clock the feed was started for (a new capture has a new one).
    pub(crate) spots_anchor: Option<f64>,
    /// The contest catalogue for the list (id, name, verified), read at start (T10.7).
    pub(crate) contests: Vec<(String, String, bool)>,
    /// The entries behind the list (for the rules of a contest, T15.21).
    pub(crate) contest_entries: Vec<cw_lang::contest::ContestEntry>,
    /// Why the catalogue could not be read, if it could not.
    pub(crate) contests_error: Option<String>,
    /// The TNC port field as typed; copied to the settings when the editing ends.
    pub(crate) tnc_edit: String,
    /// The port of the spot server as typed (applied when the field loses focus).
    pub(crate) spots_port_edit: String,
    /// The watch list as typed in the settings window.
    pub(crate) watch_edit: String,
    /// Entries of the watch list that are not callsigns (shown in red).
    pub(crate) watch_invalid: Vec<String>,
    /// The watched callsigns the alarm was last configured with (the list and the DX callsign).
    pub(crate) watch_applied: Vec<String>,
    /// The quiet watched callsigns the alarm was last configured with (the DX callsign of the area, PD-3).
    pub(crate) quiet_applied: Vec<String>,
    /// What the last Clear took away, kept for "Undo" until [`CLEAR_UNDO_S`] seconds pass.
    /// The (channel, time) of an alarm clicked in the side panel; the text goes there.
    pub(crate) alert_goto: Option<(u32, f64)>,
    pub(crate) clear_undo: Option<(crate::state::TextSnapshot, Instant)>,
    /// The monitor of the sound of a live input: the listening, the replay and the pause of the Learn area (M49, T49.4).
    pub(crate) monitor: Option<crate::monitor::Monitor>,
    /// "Magic selection" (M50, T50.7): the rectangle of the waterfall, its sound and its re-reading, next to the main reading.
    pub(crate) magnify: crate::magnify::MagnifyState,
    /// The text of the Learn area follows the sound while it is not the live sound; "show all" lets go of it until the next replay.
    pub(crate) learn_follow: bool,
    /// The automatic pace of the Learn area (T49.16): the readings of the speed of the followed station and the limit.
    pub(crate) pacer: cw_lang::autopace::Pacer,
    /// The channel the readings of the pace are of.
    pub(crate) pacer_channel: Option<u32>,
    /// The stream time of the last reading given to the pace.
    pub(crate) pacer_t: f64,
    /// The automatic pace was on in the last frame (to give the speed back when it is switched off).
    pub(crate) auto_on: bool,
    /// No plan of the pace before this moment.
    pub(crate) auto_next: Instant,
    /// The length of the replay button used last, seconds (the key `,` repeats it).
    pub(crate) replay_secs: f64,
    /// The last fragment chosen for a replay was "from the last word" (the loop plays that one; T49.11).
    pub(crate) replay_word: bool,
    /// The text of a loop stays hidden until `R` (T49.11).
    pub(crate) loop_hidden: bool,
    /// What the monitor was last told about the own tone (T49.10): the tone of the station in tenths of a hertz and the tone to play.
    pub(crate) tone_sent: Option<(Option<i64>, Option<i64>)>,
    /// What the monitor was last told about Farnsworth (T49.20): the channel, the factor in hundredths and the newest end of its key
    /// stretches in half seconds; `None` while it is off.
    pub(crate) farns_sent: Option<(Option<u32>, i64, i64)>,
    /// How many times the alarm matchers were built again (a test looks that a frame does not).
    pub(crate) alert_builds: u32,
    /// Serial ports found by the last enumeration (T24.8b); read on opening the tab and on "Refresh".
    pub(crate) tnc_ports: crate::portlist::PortList,
    /// The first-run tutorial while it is shown (T24.7).
    pub(crate) tutorial: Option<crate::tutorial::Tutorial>,
    /// "Disconnect" was pressed: the port stays closed until "Connect" (T24.8a).
    pub(crate) tnc_disconnected: bool,
    /// The last TNC port failure, for the state next to the port field.
    pub(crate) tnc_error: Option<String>,
    pub(crate) texture: Option<egui::TextureHandle>,
    pub(crate) texture_version: u64,
    /// The language the fonts of the window were ordered for.
    pub(crate) applied_font_lang: Option<crate::strings::Lang>,
    /// The picture of the texture was drawn in amber (the night palette).
    pub(crate) texture_amber: bool,
    /// The level settings the picture was drawn with (Auto, contrast bits): a change draws the history again (T39.3).
    pub(crate) texture_levels: (bool, u32),
    /// Whether the texture is the horizontal picture (T39.2).
    pub(crate) texture_horizontal: bool,
    /// The look and the fade the picture was drawn with (T39.22).
    pub(crate) texture_style: (String, u32),
    /// The picture was drawn with the smoothed image (T39.22).
    pub(crate) texture_smooth: bool,
    /// The glow was on when the picture was drawn (T39.22).
    pub(crate) texture_bloom: bool,
    /// The glow of the picture (T39.22), when it is on.
    pub(crate) bloom_tex: Option<egui::TextureHandle>,
    /// The time (UI seconds) of the newest row of the picture, and the time between two rows (T39.22: smooth scrolling).
    pub(crate) wf_row_at: f64,
    pub(crate) wf_row_gap: f64,
    /// The bottom left corner of the waterfall (the fallback of the place where its settings panel opens, T39.23, T39.28).
    pub(crate) wf_anchor: egui::Pos2,
    /// Where the settings panel of the waterfall is now (its top right corner): set by the window after each frame, so a drag
    /// keeps the place; `None` while the panel is shut, so the next opening starts at the right edge again (T39.28).
    pub(crate) wf_panel_pos: Option<egui::Pos2>,
    /// The number of the settings panel's openings so far: each opening is a new window for egui (T39.28).
    pub(crate) wf_panel_epoch: u32,
    /// Whether the keyboard focus was inside the settings panel at the end of the last frame (T39.29). egui takes the focus
    /// away when Esc is pressed, before the panel is drawn, so Esc asks what the focus was on the frame before.
    pub(crate) wf_panel_focus_in: bool,
    /// The layer of the settings panel's window as the last frame drew it; `None` while it is shut (T39.29).
    pub(crate) wf_panel_layer: Option<egui::LayerId>,
    /// The rectangle of the button "Waterfall" on the bar under the waterfall; the tutorial's step 6 marks it (T39.26).
    pub(crate) wf_panel_button_rect: egui::Rect,
    /// The rectangle of the button "RTTY" on the top bar; the tutorial's step 7 marks it (S-8).
    pub(crate) rtty_button_rect: egui::Rect,
    /// Demo run with an optional screenshot (T15.2); `None` in normal use.
    demo: Option<DemoRun>,
    /// The palette in use.
    pub(crate) theme: Theme,
    /// The palette choice last handed to `egui`.
    pub(crate) applied_theme: Option<ThemeChoice>,
    /// Whether the colour-blind-safe state colours were handed to `egui`.
    pub(crate) applied_safe: bool,
    /// Window rectangle (x, y, width, height) seen last frame, saved on exit.
    pub(crate) window_now: Option<[f32; 4]>,
    /// Set once the stored window position was checked against the monitor.
    pub(crate) window_checked: bool,
    /// The settings window is open.
    pub(crate) settings_open: bool,
    /// The exchange line is drawn in the bar (D-6): X works in the bar only then. Set while the bar is drawn, so the key reads the
    /// state of the last frame: it lags one frame behind the picture (not seen by the eye); cleared at the start of each compact
    /// frame (CR38b-1), so a bar of two rows, which draws no line, leaves it false.
    pub(crate) bar_exchange_shown: bool,
    /// The speed of the waterfall written on the picture for a moment after a key (T38.16): the text and the time it ends.
    pub(crate) wf_note: Option<(String, f64)>,
    /// The "Advanced" sections start open (screenshots: `--open-advanced`).
    pub(crate) advanced_open: bool,
    /// The callsign panel: the chips in their places, the freeze under the pointer, the order picked last (T38.17).
    pub(crate) call_panel: CallPanel,
    /// The full window or the bar (T15.12).
    pub(crate) window_mode: crate::compact::WindowMode,
    /// Frequency under the pointer when the waterfall menu was opened.
    pub(crate) menu_freq: Option<f64>,
    /// The alarm beep (opened on first use), its factory and the last error opening it.
    pub(crate) sounder: Option<Box<dyn Sounder>>,
    pub(crate) sound_factory: SounderFactory,
    pub(crate) sound_error: Option<String>,
    /// Names of the output devices for the beep.
    pub(crate) output_devices: Vec<String>,
    /// The callsign book of the alarm and the context (read with the models).
    pub(crate) scp_book: Option<CallBook>,
    /// What was found when the callsign book was looked for (T24.6).
    pub(crate) book_report: crate::bookinfo::BookReport,
    /// UI clock, seconds (egui time), set every frame.
    pub(crate) ui_time_s: f64,
    /// The country file for callsign tooltips (loaded with the models).
    pub(crate) cty: Option<cw_lang::cty::CtyTable>,
    /// The session log of the running engine (T15.20).
    pub(crate) session: Option<crate::session::SessionLog>,
    /// "Marked" in the status bar until this instant.
    pub(crate) mark_notice: Option<(bool, Instant)>,
    /// The window for the real text of a bad place, with the text typed so far.
    pub(crate) mark_window: Option<crate::session_ui::MarkWindow>,
    /// The control that gets the keyboard focus back after a modal window closed, and the frames to wait (T61.2).
    pub(crate) focus_restore: Option<(egui::Id, u8)>,
    /// The callsign copied by a click and when (status bar, 1.5 s).
    pub(crate) copied: Option<(String, Instant)>,
    /// The last note about the RTTY tuning (a rejected change, a mark moved to fit a shift) and when.
    pub(crate) rtty_note: Option<(RttyNote, Instant)>,
    /// Scroll state of the transcript (single-signal view).
    pub(crate) transcript: TranscriptView,
    /// Scroll state of the full transcript under the multi-signal table.
    pub(crate) transcript_multi: TranscriptView,
    /// The channel chosen in the multi-signal table.
    pub(crate) multi_selected: Option<u32>,
    /// System UTC (Unix seconds) at stream time 0 of the running capture; `None` for files.
    pub(crate) utc_anchor: Option<f64>,
    /// Tab shown in the settings window.
    pub(crate) settings_tab: crate::settings_ui::SettingsTab,
    /// A change needs `SetMode` sent to the running engine.
    pub(crate) pending_mode_send: bool,
    /// True while a numeric field of the settings is dragged (nothing is saved meanwhile).
    pub(crate) settings_editing: bool,
    /// Name of the running input for the status bar.
    pub(crate) input_name: String,
}

#[cfg(test)]
thread_local! {
    /// The clock of one test thread (a test that needs a known "now" sets it).
    pub(crate) static TEST_NOW: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// System UTC now as Unix seconds (the application may read the clock; the libraries may not).
pub(crate) fn system_unix_s() -> Option<f64> {
    #[cfg(test)]
    if let Some(t) = TEST_NOW.with(std::cell::Cell::get) {
        return Some(t);
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

/// A key that changes the size of the decoded text (`Ctrl` with `+`, `-` or `0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeKey {
    /// `Ctrl` + `+`: 2 pt larger.
    Bigger,
    /// `Ctrl` + `-`: 2 pt smaller.
    Smaller,
    /// `Ctrl` + `0`: the default size.
    Reset,
}

impl SizeKey {
    /// The new size for the current one, within the allowed range.
    pub fn apply(self, current: f32) -> f32 {
        use crate::settings::{DEFAULT_TEXT_SIZE_PT, TEXT_SIZE_RANGE};
        let v = match self {
            SizeKey::Bigger => current + 2.0,
            SizeKey::Smaller => current - 2.0,
            SizeKey::Reset => DEFAULT_TEXT_SIZE_PT,
        };
        v.clamp(TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1)
    }
}

/// Takes the text-size shortcut out of the frame's input, if one was pressed.
fn consume_size_key(i: &mut egui::InputState) -> Option<SizeKey> {
    use egui::{Key, Modifiers};
    let m = Modifiers::COMMAND;
    if i.consume_key(m, Key::Plus) || i.consume_key(m, Key::Equals) {
        Some(SizeKey::Bigger)
    } else if i.consume_key(m, Key::Minus) {
        Some(SizeKey::Smaller)
    } else if i.consume_key(m, Key::Num0) {
        Some(SizeKey::Reset)
    } else {
        None
    }
}

/// State of a `--demo` run that ends with a screenshot.
struct DemoRun {
    seconds: f64,
    shot: PathBuf,
    started: Instant,
    /// Filled by the screenshot callback (it runs outside `ui`).
    captured: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
    requested: bool,
    /// `--try-tone`: typed into the frequency field just before the shot, so that its note is on the screen (T39.61).
    try_tone: Option<f64>,
    /// `--learn replay|loop`: the acts of the Learn area done two seconds of stream before the shot (T49.19); emptied when done.
    learn_acts: Vec<crate::learn_ui::LearnAct>,
    /// `--magnify`: "Magic selection" opens and confirms three seconds of stream before the shot (T50.7); false when done.
    magnify: bool,
}

impl CwApp {
    /// Creates the app with the stored settings and reads the device list.
    pub fn new() -> Self {
        let path = settings_path();
        let first_run = crate::tutorial::is_first_run(&path);
        let (mut settings, problem) = Settings::load_checked(&path);
        if first_run && problem.is_none() {
            // the first start: the language of the system when it is one of ours (English otherwise); a stored choice
            // is never replaced
            settings.language = crate::strings::Lang::detect().code().into();
        }
        let mut app = Self::with_settings(settings, path.clone());
        if first_run {
            app.start_tutorial();
        }
        if let Some(e) = problem {
            // keep the unreadable file instead of silently overwriting it
            let mut bak = path.as_os_str().to_owned();
            bak.push(".bak");
            let kept = std::fs::rename(&path, PathBuf::from(&bak)).is_ok();
            app.ui_error = Some(fill(
                txt().settings_unreadable,
                &[&e, if kept { txt().settings_backup_note } else { "" }],
            ));
        }
        app
    }

    /// Creates the app from given settings, which are saved to `path` when they change.
    pub fn with_settings(settings: Settings, path: PathBuf) -> Self {
        // an unknown decoder name means classic, as in `Settings::decoder_choice`
        let decoder = |s: &str| DecoderChoice::parse(s).unwrap_or(DecoderChoice::Classic);
        let profile_key = ProfileKey::of(&settings);
        let extra_rtty = settings.rtty.clone();
        let mut app = CwApp {
            state: {
                // the speed of the picture is the setting from the start (T38.16)
                let mut state = AppState::default();
                state.waterfall = crate::waterfall::WfHistory::with_speed(settings.wf_speed_now());
                state
            },
            worker: None,
            events: None,
            capture: None,
            sdr: None,
            sdr_ui: crate::sdr_ui::SdrUi::default(),
            band: None,
            band_ui: crate::band_ui::BandUi::default(),
            devices: Vec::new(),
            device: settings.device.clone(),
            mode: settings.mode_choice(),
            freq_hz: settings.target_hz.clamp(
                cw_engine::waterfall::TUNE_MIN_HZ,
                cw_engine::waterfall::TUNE_MAX_HZ,
            ),
            decoder_by_mode: [
                decoder(&settings.decoder_single),
                decoder(&settings.decoder_multi),
            ],
            exe_dir: exe_dir(),
            cwd: std::env::current_dir().unwrap_or_default(),
            extra: settings.clone(),
            tnc: TncOutput::default(),
            rig: None,
            rig_for: None,
            rig_addr_edit: settings.rig_addr.clone(),
            rig_flrig_edit: settings.rig_flrig_addr.clone(),
            rig_pending: None,
            sdr_follow_last: None,
            rig_note: None,
            rig_logged: None,
            rig_manual_edit: crate::settings_ui::manual_text(settings.rig_manual_hz),
            spots: None,
            spots_for: None,
            spots_error: None,
            spots_pending: None,
            spots_anchor: None,
            contests: Vec::new(),
            contest_entries: Vec::new(),
            contests_error: None,
            tnc_edit: settings.tnc_port.clone(),
            spots_port_edit: settings.spots_port.to_string(),
            watch_edit: settings.watch_calls.join(", "),
            watch_invalid: Vec::new(),
            watch_applied: Vec::new(),
            quiet_applied: Vec::new(),
            alert_goto: None,
            clear_undo: None,
            monitor: None,
            magnify: crate::magnify::MagnifyState::default(),
            learn_follow: true,
            pacer: cw_lang::autopace::Pacer::new(),
            pacer_channel: None,
            pacer_t: 0.0,
            auto_on: false,
            auto_next: Instant::now(),
            replay_secs: 10.0,
            replay_word: false,
            loop_hidden: false,
            tone_sent: None,
            farns_sent: None,
            alert_builds: 0,
            tnc_ports: crate::portlist::PortList::default(),
            tutorial: None,
            tnc_disconnected: false,
            tnc_error: None,
            settings_path: path,
            last_saved: settings,
            models: [None, None],
            lm_available: false,
            profile_applied: profile_key,
            profile_note: None,
            sent_freq_hz: 600.0,
            rec_path: None,
            wav_path: String::new(),
            file_ctl: None,
            file_resume: None,
            file_scrub: None,
            iq_file: None,
            wide: None,
            wide_preset: None,
            wide_cache: crate::wide_wf::cache_root(),
            iq_typed_center: None,
            focus_start: false,
            iq_over_scene: false,
            mode_before_iq: None,
            iq_anchor_set: None,
            iq_offer: None,
            wav_picker: crate::wavpicker::WavPicker::default(),
            path_picker: crate::wavpicker::WavPicker::default(),
            path_target: None,
            dialog_parent: None,
            source_rate: None,
            freq_editing: false,
            rtty_applied: extra_rtty,
            rtty_sent: None,
            afc_sent: true,
            keyruns_sent: false,
            my_call_edit: None,
            my_call_fresh: false,
            ui_error: None,
            error_closed: None,
            level_clock: crate::statusbar::LevelClock::default(),
            texture: None,
            texture_version: u64::MAX,
            applied_font_lang: None,
            texture_amber: false,
            texture_levels: (false, 0),
            texture_horizontal: false,
            texture_style: (String::new(), 0),
            texture_smooth: true,
            texture_bloom: false,
            bloom_tex: None,
            wf_row_at: 0.0,
            wf_row_gap: 0.0,
            wf_anchor: egui::Pos2::ZERO,
            wf_panel_pos: None,
            wf_panel_epoch: 0,
            wf_panel_focus_in: false,
            wf_panel_layer: None,
            wf_panel_button_rect: egui::Rect::NOTHING,
            rtty_button_rect: egui::Rect::NOTHING,
            demo: None,
            theme: Theme::dark(),
            applied_theme: None,
            applied_safe: false,
            window_now: None,
            window_checked: false,
            settings_open: false,
            bar_exchange_shown: false,
            wf_note: None,
            advanced_open: false,
            call_panel: CallPanel::default(),
            window_mode: crate::compact::WindowMode::Full,
            menu_freq: None,
            sounder: None,
            sound_factory: crate::alert::open_beeper,
            sound_error: None,
            output_devices: Vec::new(),
            scp_book: None,
            book_report: crate::bookinfo::BookReport::Unknown,
            ui_time_s: 0.0,
            cty: None,
            session: None,
            mark_notice: None,
            mark_window: None,
            focus_restore: None,
            copied: None,
            rtty_note: None,
            transcript: TranscriptView::default(),
            transcript_multi: TranscriptView::default(),
            #[cfg(test)]
            layout_probe: LayoutProbe::default(),
            multi_selected: None,
            utc_anchor: None,
            settings_tab: crate::settings_ui::SettingsTab::Audio,
            pending_mode_send: false,
            settings_editing: false,
            input_name: String::new(),
        };
        app.sent_freq_hz = app.freq_hz;
        app.refresh_models();
        let large = app.models[1].is_some();
        for c in &mut app.decoder_by_mode {
            *c = migrate_decoder(*c, large);
        }
        app.refresh_devices();
        app.refresh_contests();
        app.output_devices = cw_audio::list_output_devices().unwrap_or_default();
        app.purge_sessions();
        app
    }

    /// Starts a demo scene (T15.2): simulated audio through the normal engine. Settings go to a
    /// temporary file, never to the user's own. With `args.shot` the audio runs faster than real
    /// time and the window is captured and closed at `args.demo_seconds`.
    pub fn demo(args: &demo::Args) -> Result<Self, String> {
        if args.demo.is_none() && args.open.is_none() && !args.sdr && !args.band {
            return Err("no demo or file selected".into());
        }
        let name = args.demo.unwrap_or(demo::DemoName::Ragchew);
        let dir = std::env::temp_dir().join(format!("cw-app-demo-{}", std::process::id()));
        let mut settings = Settings {
            theme: args.theme.clone().unwrap_or_else(|| "dark".into()),
            my_call: args
                .my_call
                .clone()
                .unwrap_or_else(|| demo::DEMO_MY_CALL.into()),
            language: args.lang.clone().unwrap_or_else(|| "pl".into()),
            ..Settings::default()
        }
        .sanitized();
        settings.normalize_workspaces();
        if let Some(w) = args.workspace {
            settings.switch_workspace(w);
        }
        if let Some((id, exchange)) = name.contest() {
            settings.contest_id = id.into();
            settings.exchange = exchange;
        }
        if let Some(x) = args.exchange {
            // the exchange of the option, not the catalogue's contest (RU-19)
            settings.contest_id = String::new();
            settings.exchange = x;
        }
        if let Some(m) = args.mode {
            settings.mode = m.as_str().to_string();
        }
        // the look of the waterfall (T39.22): for the screenshots of the looks and the ready sets
        if let Some(id) = &args.wf_look {
            settings.wf_look = id.clone();
        }
        if let Some(o) = &args.wf_orient {
            settings.wf_orient = o.clone();
        }
        if let Some(span) = &args.wf_span {
            settings.wf_span = span.clone();
        }
        if let Some(hz) = args.tone_hz {
            settings.target_hz = hz;
        }
        if args.wf_panel {
            settings.wf_panel_open = true;
        }
        if let Some(px) = args.wf_px {
            settings.waterfall_px = px;
        }
        if let Some(p) = &args.wf_anim {
            let set = match p.as_str() {
                "live" => crate::waterfall_look::Preset::Live,
                "crt" => crate::waterfall_look::Preset::Crt,
                _ => crate::waterfall_look::Preset::Calm,
            };
            let a = set.animation();
            settings.wf_smooth_scroll = a.smooth_scroll;
            settings.wf_smooth_image = a.smooth_image;
            settings.wf_fade_pct = a.fade_pct;
            settings.wf_bloom = a.bloom;
            settings.wf_edge_flash = a.edge_flash;
            settings.wf_labels = a.labels;
        }
        settings.per_channel_cards = args.per_channel;
        settings.context_rolling = args.rolling;
        settings.radar_forecast = args.forecast;
        // the settings of the Learn area for the screenshots (T49.19)
        let has = |w: &str| args.learn.iter().any(|x| x == w);
        if has("chars") {
            settings.learn_unit = "chars".into();
        }
        if has("blind") {
            settings.learn_unit = "blind".into();
        }
        settings.learn_mask = !has("nomask");
        settings.learn_quiz = has("quiz");
        settings.learn_monitor = has("monitor");
        settings.learn_auto = has("auto");
        if has("slow") {
            settings.learn_speed = 0.5;
        }
        if has("farns") {
            settings.learn_farns = 2.0;
        }
        settings.learn_stations_collapsed = !has("stations");
        settings.learn_sound_open = has("sound");
        settings.learn_aids_open = has("aids");
        settings.learn_keybar = !has("nokeybar");
        settings.learn_trace = !has("notrace");
        settings.learn_hand = !has("nohand");
        let mut learn_acts = Vec::new();
        if has("replay") || has("loop") {
            learn_acts.push(crate::learn_ui::LearnAct::Replay(5.0));
        }
        if has("loop") {
            learn_acts.push(crate::learn_ui::LearnAct::Loop);
        }
        if name == demo::DemoName::Weak {
            // the context's corrections hide runner-ups (T15.15, rule 5): show the raw text
            settings.context = false;
        }
        if name == demo::DemoName::Rtty {
            settings.rtty_enabled = true;
        }
        let mut app = Self::with_settings(settings, dir.join("settings.json"));
        let (mut samples, rate) = match &args.open {
            Some(path) => read_wav(path).map_err(|e| format!("{}: {e}", path.display()))?,
            None => (demo::demo_audio(name), demo::DEMO_RATE),
        };
        let speed = if args.shot.is_some() {
            demo::SHOT_SPEED
        } else {
            1.0
        };
        if let (Some(secs), Some(shot)) = (args.demo_seconds, &args.shot) {
            samples.truncate((secs * f64::from(rate)) as usize);
            app.demo = Some(DemoRun {
                seconds: secs,
                shot: shot.clone(),
                started: Instant::now(),
                captured: Default::default(),
                requested: false,
                try_tone: args.try_tone,
                learn_acts,
                magnify: args.magnify,
            });
        }
        // as the demo's own name: scene windows are not translated
        app.input_name = if args.open.is_some() { "file" } else { "demo" }.into();
        // a two-channel file played as the scene offers "Open as IQ" in the status bar, as a file opened in the window does (T43.2b)
        if let Some(path) = &args.open {
            if matches!(
                cw_iq::info::probe_path(path),
                cw_iq::info::Probe::Audio { iq_offer: true, .. }
            ) {
                app.iq_offer = Some(path.clone());
            }
        }
        app.configure_alerts();
        if args.compact {
            // the window was created at the bar's size by `main`
            app.window_mode = crate::compact::WindowMode::Compact;
        }
        if let Some(tab) = args.open_settings {
            app.settings_open = true;
            app.settings_tab = tab;
        }
        app.advanced_open = args.open_advanced;
        if args.tutorial {
            app.start_tutorial();
            // the screenshots of a later step (T39.24): `--tutorial-step N` opens it there
            if let (Some(t), Some(n)) = (app.tutorial.as_mut(), args.tutorial_step) {
                t.step = match n {
                    2 => crate::tutorial::Step::Audio,
                    3 => crate::tutorial::Step::Mode,
                    4 => crate::tutorial::Step::Areas,
                    5 => crate::tutorial::Step::Marks,
                    6 => crate::tutorial::Step::Panel,
                    7 => crate::tutorial::Step::Rtty,
                    _ => crate::tutorial::Step::Call,
                };
            }
        }
        // the panel of an IQ recording over the scene (T43.2, for the screenshots; the scene keeps running behind it)
        if let Some(path) = &args.iq {
            // as "Open as IQ" would open it, so that the panel of a file that plays as audio can be shown too
            match cw_iq::info::probe_path_as(path, cw_iq::info::OpenMode::AsIq) {
                cw_iq::info::Probe::Iq { info } => {
                    let mut open = crate::iq_file::IqOpen::new(*info);
                    open.path = Some(path.clone());
                    if let Some(text) = &args.iq_center {
                        open.center_text = text.clone();
                    }
                    app.iq_file = Some(open);
                    app.iq_over_scene = true;
                    app.wide_preset = Some(demo::WidePreset {
                        view: args.iq_view,
                        peak: args.iq_plane.as_deref() == Some("peak"),
                        cursor: args.iq_cursor,
                        info_open: args.iq_info,
                        wait_pct: args.iq_wait,
                        decode: args.iq_decode,
                    });
                }
                other => {
                    return Err(format!(
                        "{}: not an IQ recording that opens ({other:?})",
                        path.display()
                    ))
                }
            }
        }
        // the scene of the demo SDR: the simulated receiver in real time stands in for the audio of the scene
        if args.band {
            app.extra.sdr.use_sdr = true;
            app.extra.sdr.mode = crate::sdr::MODE_BAND.into();
            app.extra.sdr.dial_hz = 7_048_000.0;
            app.start_band();
            return match app.ui_error.take() {
                Some(e) => Err(e),
                None => Ok(app),
            };
        }
        if args.sdr {
            app.extra.sdr.use_sdr = true;
            app.start_sdr();
            return match app.ui_error.take() {
                Some(e) => Err(e),
                None => Ok(app),
            };
        }
        let mut cfg = app.current_settings().to_engine_config(rate);
        cfg.decoder = app.effective_decoder();
        cfg.rtty = app.effective_rtty();
        app.rtty_sent = cfg.rtty.clone();
        app.afc_sent = cfg.afc;
        app.keyruns_sent = false;
        // the scene has a monitor too, so that the Learn area shows its sound controls (T49.4)
        let source = app.tap_source(
            Box::new(demo::DemoSource::with_rate(samples, speed, rate)),
            rate,
        );
        match Worker::spawn(cfg, source) {
            Ok((worker, events)) => {
                app.worker = Some(worker);
                app.events = Some(events);
                app.source_rate = Some(rate);
                Ok(app)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Drives the screenshot of a demo run: request it when due, write it when it arrives, close.
    pub(crate) fn demo_tick(&mut self, ctx: &egui::Context) {
        let stream_s = self.state.stream_time_s;
        // typed again on each frame up to the shot, so that the note (six seconds) is on the screen when it is taken
        let typed = self
            .demo
            .as_ref()
            .filter(|r| !r.requested)
            .and_then(|r| r.try_tone);
        if let Some(hz) = typed {
            self.take_cw_tone(hz, false);
        }
        // the acts of the Learn area two seconds of stream before the shot, so that the monitor has sound to replay (T49.19)
        let acts = match self.demo.as_mut() {
            Some(r) if !r.learn_acts.is_empty() && stream_s >= r.seconds - 2.0 => {
                std::mem::take(&mut r.learn_acts)
            }
            _ => Vec::new(),
        };
        for a in acts {
            self.learn_act(a);
        }
        if let Some(r) = self
            .demo
            .as_mut()
            .filter(|r| r.magnify && stream_s >= r.seconds - 3.0)
        {
            r.magnify = false;
            self.magnify_toggle();
            self.magnify_confirm();
        }
        let wide_ready = self.wide_shot_ready();
        let Some(run) = &mut self.demo else { return };
        let image = run.captured.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = image {
            if let Err(e) = demo::write_ppm(&run.shot, &img) {
                eprintln!("{}: {e}", run.shot.display());
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // a few frames after the target time, so the last events are drawn
        let wall = run.started.elapsed().as_secs_f64();
        if !run.requested && demo::shot_due(stream_s, run.seconds, wall) && wide_ready {
            run.requested = true;
            let slot = run.captured.clone();
            ctx.request_screenshot(move |img| {
                if let Ok(mut g) = slot.lock() {
                    *g = Some(img);
                }
            });
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    /// Reads the contest catalogue for the list (T10.7); an unreadable catalogue leaves only
    /// Custom and says why on the list.
    pub(crate) fn refresh_contests(&mut self) {
        match load_catalogue(self.exe_dir.as_deref(), &self.cwd) {
            Ok(c) => {
                self.contests = c
                    .entries
                    .iter()
                    .map(|e| (e.id.clone(), e.name.clone(), e.is_verified()))
                    .collect();
                self.contest_entries = c.entries.clone();
                self.contests_error = (!c.errors.is_empty()).then(|| {
                    c.errors
                        .iter()
                        .map(|(i, m)| format!("wpis {i}: {m}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                });
            }
            Err(e) => {
                self.contests.clear();
                self.contest_entries.clear();
                self.contests_error = Some(e);
            }
        }
    }

    /// The settings as the window currently shows them.
    pub(crate) fn current_settings(&self) -> Settings {
        Settings {
            device: self.device.clone(),
            decoder_single: self.decoder_by_mode[0].as_str().into(),
            decoder_multi: self.decoder_by_mode[1].as_str().into(),
            mode: self.mode.as_str().into(),
            target_hz: self.freq_hz,
            ..self.extra.clone()
        }
    }

    /// Fills `profile_note` (the profile as the engine will use it) when it is empty. The
    /// exchange card labels its fields from it, so it must exist without the settings window.
    pub(crate) fn ensure_profile_note(&mut self) {
        if self.profile_note.is_none() {
            self.profile_note = Some(
                self.current_settings()
                    .context_profile(self.exe_dir.as_deref(), &self.cwd),
            );
        }
    }

    /// The entry of the chosen contest, if the catalogue has it.
    pub(crate) fn contest_entry(&self) -> Option<&cw_lang::contest::ContestEntry> {
        let id = self.extra.contest_id.trim();
        (!id.is_empty())
            .then(|| self.contest_entries.iter().find(|e| e.id == id))
            .flatten()
    }

    /// The warning of the status bar about the many-signals mode, if one applies.
    pub(crate) fn rule_warning(&self) -> Option<&'static str> {
        if self.extra.profile != ProfileChoice::Contest || self.extra.rtty_enabled {
            return None;
        }
        let e = self.contest_entry()?;
        crate::rules::multi_mode_warning(e.decoder_rule, self.mode == ModeChoice::Multi)
    }

    /// Tells a running engine about a changed profile: only when the profile settings really
    /// differ from what it has (every send rebuilds its scorers).
    pub(crate) fn sync_context(&mut self) {
        let now = ProfileKey::of(&self.extra);
        if now != self.profile_applied {
            self.profile_applied = now;
            self.profile_note = None;
            if self.worker.is_some() {
                self.send_context();
            }
        }
    }

    /// Sends the context configuration of the current settings to the running engine. Without "revise as it goes" in force the
    /// "settled up to" times are forgotten, so the text looks as it did before the option (T48.5).
    pub(crate) fn send_context(&mut self) {
        // what the engine runs now decides: the RTTY receiver takes the callsign book only (T52.4)
        let cfg = self.current_settings().receiver_context(
            self.rtty_sent.is_some(),
            self.exe_dir.as_deref(),
            &self.cwd,
        );
        self.send(Command::SetContext(cfg));
        self.sync_rolling_state();
    }

    /// The reason "revise as it goes" is not in force, or `None` when it is (T48.5). The reasons, in the order they are told: an IQ
    /// file is being decoded (the file has no revising on the way), the area is a contest or DX one, the person switched the context
    /// off, the context is on but cannot work (not the neural decoder, no language model file). The switch of the Context tab
    /// is greyed out with the text of the reason under it; the page says the same.
    pub(crate) fn rolling_off_reason(&self) -> Option<&'static str> {
        let neural = matches!(self.effective_decoder(), DecoderKind::Neural { .. });
        if self.wide_view_shown() {
            Some(txt().context_rolling_iq)
        } else if self.extra.profile != ProfileChoice::General {
            Some(txt().context_rolling_general_only)
        } else if !self.extra.context {
            Some(txt().context_rolling_needs_context)
        } else if !(self.lm_available && neural) {
            Some(txt().context_rolling_inactive)
        } else {
            None
        }
    }

    /// Whether the switch is on and in force now, with or without a running engine: the weight of the language model is then fixed
    /// (T48.10) and the Context tab says which files of the configuration are missing.
    pub(crate) fn rolling_wanted_now(&self) -> bool {
        self.extra.context_rolling && self.rolling_off_reason().is_none()
    }

    /// Whether the running engine session revises as it goes: the switch is on and in force, and an engine is running (an RTTY
    /// session has no context). What the engine was given is the same condition, so the screen dims exactly the text it will settle.
    pub(crate) fn rolling_in_force(&self) -> bool {
        self.worker.is_some()
            && self.extra.context_rolling
            && self.effective_rtty().is_none()
            && self.rolling_off_reason().is_none()
    }

    /// Tells the state whether the session revises as it goes (T48.5): a channel without a "settled up to" time yet is dimmed
    /// whole while it does, and nothing stays dimmed when it does not (the option off, another area, an IQ file, or no session:
    /// an interrupted session leaves no text dimmed for good).
    pub(crate) fn sync_rolling_state(&mut self) {
        let on = self.rolling_in_force();
        self.state.set_rolling_active(on);
    }

    /// Switches the work area: the settings of the area change, a running engine gets the new
    /// profile (no stop, no clearing of the text) and the transcript gets a line saying from
    /// when the other profile is in force.
    pub(crate) fn switch_workspace(&mut self, to: crate::workspace::Workspace) {
        if to == self.extra.workspace_kind() {
            return;
        }
        // a loop of the Learn area (T49.11) has its controls only there: leaving the area ends it, as on the page
        if let Some(m) = self.monitor.as_ref().filter(|m| m.view().looping) {
            m.send(crate::monitor::Cmd::LoopEnd);
        }
        let context_before = self.extra.context;
        self.extra.switch_workspace(to);
        self.sync_context();
        if self.extra.context != context_before && self.worker.is_some() {
            self.send_context();
        }
        self.profile_note = None;
        let detail = self.workspace_detail();
        let text = fill(txt().ws_divider, &[self.workspace_label(to), &detail]);
        self.state.dividers.push(crate::state::Divider {
            t_s: self.state.stream_time_s,
            text,
        });
    }

    /// The name of an area in the interface.
    pub(crate) fn workspace_label(&self, w: crate::workspace::Workspace) -> &'static str {
        use crate::workspace::Workspace;
        match w {
            Workspace::Ragchew => txt().ws_ragchew,
            Workspace::Contest => txt().ws_contest,
            Workspace::Dx => txt().ws_dx,
            Workspace::Learn => txt().ws_learn,
        }
    }

    /// What the active profile is about, for the divider line: the contest, the expedition, or
    /// the general profile.
    fn workspace_detail(&self) -> String {
        match self.extra.profile {
            ProfileChoice::General => txt().ws_general.to_string(),
            ProfileChoice::Contest => self
                .contests
                .iter()
                .find(|c| c.0 == self.extra.contest_id)
                .map_or_else(|| self.extra.exchange.label().to_string(), |c| c.1.clone()),
            ProfileChoice::Dx => {
                if self.extra.dx_call.is_empty() {
                    ProfileChoice::Dx.label().to_string()
                } else {
                    self.extra.dx_call.clone()
                }
            }
        }
    }

    /// Creates the "my callsign" matcher from the settings (at the start of a run and when the
    /// callsign or an alarm option changes).
    pub(crate) fn configure_alerts(&mut self) {
        let (call, near, partial) = (
            self.extra.my_call.clone(),
            self.extra.alert_near,
            self.extra.alert_partial,
        );
        self.state
            .alert
            .configure(&call, near, partial, self.scp_book.as_ref());
        self.alert_builds += 1;
        self.watch_applied = self.extra.watch_effective();
        self.quiet_applied = self.extra.watch_quiet();
        self.state.alert.set_quiet(&self.quiet_applied);
        self.watch_invalid = self
            .state
            .alert
            .configure_watch(&self.watch_applied, self.scp_book.as_ref());
    }

    /// Re-arms the alarm when the watched callsigns changed since it was configured: the list,
    /// and the DX callsign of the area (typed, accepted from a suggestion or loaded). Cheap enough
    /// to call every frame.
    pub(crate) fn sync_watch(&mut self) {
        if self.extra.watch_effective() != self.watch_applied
            || self.extra.watch_quiet() != self.quiet_applied
        {
            self.configure_alerts();
        }
    }

    /// Clears the text, the chips and the cards; "Undo" takes it back for [`CLEAR_UNDO_S`] seconds.
    pub(crate) fn clear_text(&mut self) {
        // a clear of an empty text must not replace the snapshot of the clear before it (T51.1), nor move its ten seconds
        if self.state.text_is_empty()
            && self
                .clear_undo
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed().as_secs_f32() <= CLEAR_UNDO_S)
        {
            return;
        }
        let snap = self.state.snapshot_text();
        self.state.clear_text();
        // the zone check of the running engine forgets its CQ station too (L8-a15)
        self.send(Command::ForgetZoneStations);
        self.clear_undo = Some((snap, Instant::now()));
    }

    /// Takes back the last [`CwApp::clear_text`] when its time has not run out.
    pub(crate) fn undo_clear_text(&mut self) {
        if let Some((snap, at)) = self.clear_undo.take() {
            if at.elapsed().as_secs_f32() <= CLEAR_UNDO_S {
                self.state.restore_text(snap);
            }
        }
    }

    /// Per-frame look: palette, text-size shortcuts and the window rectangle.
    pub(crate) fn look_tick(&mut self, ctx: &egui::Context) {
        // the language takes effect in the same frame, without a restart (T15.23)
        let lang = crate::strings::Lang::parse(&self.extra.language);
        crate::strings::set_lang(lang);
        // the order of the CJK fonts follows the language (the Han shapes differ)
        if self.applied_font_lang != Some(lang) {
            ctx.set_fonts(crate::glyphs::definitions(lang));
            self.applied_font_lang = Some(lang);
        }
        let choice = self.extra.theme_choice();
        let safe = self.extra.safe_colors;
        if self.applied_theme != Some(choice) || self.applied_safe != safe {
            Theme::apply_with(ctx, choice, safe);
            self.applied_theme = Some(choice);
            self.applied_safe = safe;
        }
        self.theme = Theme::current_with(ctx, choice, safe);
        self.ui_time_s = ctx.input(|i| i.time);
        // the clocks of the level words and of the silent input (T39.46, T23.5)
        let running = self.worker.is_some() && self.state.stream_time_s > 0.0;
        self.level_clock
            .tick(self.ui_time_s, running, self.state.input_peak_dbfs);
        if let Some(key) = ctx.input_mut(consume_size_key) {
            self.extra.text_size_pt = key.apply(self.extra.text_size_pt);
        }
        let (inner, outer, monitor) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.monitor_size)
        });
        if let (Some(inner), Some(outer)) = (inner, outer) {
            let rect = [outer.min.x, outer.min.y, inner.width(), inner.height()];
            if !self.window_checked {
                if let Some((w, h)) = monitor.map(|m| (m.x, m.y)) {
                    self.window_checked = true;
                    if !crate::settings::window_usable(rect, Some((w, h))) {
                        // restored outside the screen: bring it back
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                            40.0, 40.0,
                        )));
                    }
                }
            }
            if rect.iter().all(|v| v.is_finite()) {
                self.window_now = Some(rect);
            }
        }
    }

    /// True while a modal window is open (the Settings, the tutorial, the window of Ctrl+Shift+B): the one rule behind "the keys of
    /// the page do nothing under a modal window" (T61.1). Only Esc, the keys of the window itself and, under the Settings, the keys that
    /// close or switch them (`Ctrl+,`, `Ctrl+F1`) work then.
    pub(crate) fn modal_open(&self) -> bool {
        self.settings_open || self.tutorial.is_some() || self.mark_window.is_some()
    }

    /// Whether an input is being decoded now (the engine thread or the band decoder runs).
    pub(crate) fn receiving(&self) -> bool {
        self.worker.is_some() || self.band.is_some()
    }

    /// Whether a shortcut action may run under a modal window: only the two that belong to the Settings (and only under them).
    fn modal_allows(&self, action: &crate::shortcuts::Action) -> bool {
        use crate::shortcuts::Action;
        self.settings_open
            && self.tutorial.is_none()
            && self.mark_window.is_none()
            && matches!(action, Action::OpenSettings | Action::About)
    }

    /// Runs the shortcuts of the frame (T15.4).
    pub(crate) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        use crate::shortcuts::{action_for, freq_after, Action};
        // the focus goes back to the control that opened a window that has closed (T61.2)
        if let Some((id, wait)) = self.focus_restore {
            if wait == 0 {
                ctx.memory_mut(|m| m.request_focus(id));
                self.focus_restore = None;
            } else {
                self.focus_restore = Some((id, wait - 1));
            }
        }
        // a text field being edited keeps the keys; a button or a group of buttons that has the focus does not (L8-e1)
        let editing = ctx.text_edit_focused();
        // a button of a group of buttons has the focus: the arrows choose inside the group, they do not tune
        let drawn = crate::group::Groups::begin_frame(ctx);
        let in_group = crate::group::Groups::arrow_has_focus(ctx, &drawn);
        // Esc on a group button gives the focus back, so that the arrows tune again (no window open)
        if in_group
            && !self.settings_open
            && self.mark_window.is_none()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            if let Some(f) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(f));
            }
        }
        // one Esc does one thing (T49.19, as on the page): the error banner first, then the question of the quiz, then the loop
        let modal = self.modal_open();
        let mut esc = !editing && !modal && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        // Esc puts the error banner away when no other window is open and no text field is edited (T39.44)
        if esc && !self.visible_errors().is_empty() {
            self.close_error_banner();
            esc = false;
        }
        let learn_esc = esc && self.extra.workspace_kind() == crate::workspace::Workspace::Learn;
        // Esc closes the question of the quiz of the Learn area (T49.12)
        if learn_esc && self.state.quiz.visible().is_some() {
            self.state.quiz.dismiss();
        } else if learn_esc {
            // Esc ends the loop of the Learn area (T49.11)
            if let Some(m) = self.monitor.as_ref().filter(|m| m.view().looping) {
                m.send(crate::monitor::Cmd::LoopEnd);
            }
        }
        // Esc closes the settings (About is one of their tabs) when no text field is being edited (as on the page; L6-B4)
        if self.settings_open && !editing && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.settings_open = false;
        }
        let in_group = in_group
            && ctx
                .memory(|m| m.focused())
                .is_some_and(|f| drawn.contains(&f));
        // the keys of the IQ view come first; the keys it takes are not tuning or speed keys there
        let mut pressed = pressed_keys(ctx);
        if !modal && self.wide_view_shown() && !editing && !in_group {
            let now = ctx.input(|i| i.time);
            let wide: Vec<(egui::Key, egui::Modifiers)> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } if crate::wide_wf_ui::WIDE_KEYS.contains(key) => Some((*key, *modifiers)),
                        _ => None,
                    })
                    .collect()
            });
            for (key, mods) in wide {
                self.wide_key(key, mods, now);
            }
            pressed.retain(|(k, _)| {
                !matches!(
                    k,
                    egui::Key::ArrowLeft
                        | egui::Key::ArrowRight
                        | egui::Key::End
                        | egui::Key::Plus
                        | egui::Key::Equals
                        | egui::Key::Minus
                        | egui::Key::OpenBracket
                        | egui::Key::CloseBracket
                )
            });
        }
        // the open panel of "Magic selection" (T50.7) takes the arrows, Enter, Space, S and Esc; the tuning and the speed of the Learn area wait
        if !modal && self.magnify.open && !editing {
            let keys: Vec<(egui::Key, egui::Modifiers)> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            repeat: false,
                            ..
                        } if !modifiers.command && !modifiers.alt => Some((*key, *modifiers)),
                        _ => None,
                    })
                    .collect()
            });
            let mut taken: Vec<egui::Key> = Vec::new();
            for (key, mods) in keys {
                if key == egui::Key::Escape && self.settings_open {
                    continue;
                }
                if self.magnify_key(key, mods) {
                    taken.push(key);
                }
            }
            pressed.retain(|(k, _)| !taken.contains(k));
        }
        for (key, mods) in pressed {
            let arrow = matches!(
                key,
                egui::Key::ArrowLeft
                    | egui::Key::ArrowRight
                    | egui::Key::ArrowUp
                    | egui::Key::ArrowDown
                    | egui::Key::Home
                    | egui::Key::End
            );
            let action = action_for(key, mods, editing || (in_group && arrow));
            // T61.1: under a modal window the keys of the page do nothing (the arrows only move the focus inside the window)
            if modal && !action.as_ref().is_some_and(|a| self.modal_allows(a)) {
                continue;
            }
            match action {
                Some(Action::StartStop) => self.toggle_run(),
                Some(Action::ClearText) => self.clear_text(),
                // a mark belongs to a run (the session log, the 15 s before it): not while nothing is received, as on the page (T62.3)
                Some(Action::MarkBad) if self.receiving() => self.mark_bad(""),
                Some(Action::MarkBadWithText) if self.receiving() => self.open_mark_window(ctx),
                Some(Action::CopyNewestCall) => self.copy_newest_call(ctx),
                Some(Action::OpenSettings) => {
                    if self.window_mode == crate::compact::WindowMode::Compact {
                        // the bar has no Settings: the full window comes back and opens them (T62.4)
                        self.set_window_mode(ctx, crate::compact::WindowMode::Full);
                        self.settings_open = true;
                    } else {
                        self.settings_open = !self.settings_open;
                    }
                }
                Some(Action::About) => {
                    // Ctrl+F1 opens the settings on their About tab; again closes them (as the page does)
                    if self.window_mode == crate::compact::WindowMode::Compact {
                        self.set_window_mode(ctx, crate::compact::WindowMode::Full);
                        self.settings_open = true;
                        self.settings_tab = SettingsTab::About;
                    } else if self.settings_open && self.settings_tab == SettingsTab::About {
                        self.settings_open = false;
                    } else {
                        self.settings_open = true;
                        self.settings_tab = SettingsTab::About;
                    }
                }
                Some(Action::ToggleCompact) => {
                    let to = self.window_mode.toggled();
                    self.set_window_mode(ctx, to);
                }
                Some(Action::ToggleOnTop) => self.toggle_always_on_top(ctx),
                // an IQ file works in the "All" mode only (T43.3c)
                Some(Action::ToggleMode) if !self.wide_view_shown() => self.toggle_one_many(),
                Some(Action::ToggleRtty) if !self.wide_view_shown() => self.toggle_rtty(),
                Some(Action::ToEnd) => {
                    self.transcript.jump = true;
                    self.transcript_multi.jump = true;
                    // the Learn area has its own field of rows: End goes to its newest row (T61.3)
                    if self.extra.workspace_kind() == crate::workspace::Workspace::Learn {
                        crate::learn_ui::request_rows_jump(ctx);
                    }
                }
                Some(Action::Workspace(w)) => self.switch_workspace(w),
                // Z opens "Magic selection" (or closes it): the last seconds round the tuning (T50.7)
                Some(Action::Magnify) => self.magnify_toggle(),
                // X swaps the roles of the exchange on the card (T38.19): the exchange must be on the screen in any form (the side
                // panel, the one-line form of a narrow window, the bar; D-2) and a swap must be possible now (UX38-7, UX38-10)
                Some(Action::SwapRoles) if self.swap_key_applies() => {
                    self.swap_exchange_roles();
                }
                // 1 to 4 answer the quiz while a question is open (T49.12)
                Some(Action::LearnQuiz(i))
                    if self.extra.workspace_kind() == crate::workspace::Workspace::Learn
                        && self.state.quiz.visible().is_some() =>
                {
                    self.learn_act(crate::learn_ui::LearnAct::QuizAnswer(i));
                }
                // the reveal delay and "show all" of the Learn area; elsewhere the keys do nothing (M49)
                Some(Action::LearnLag(d))
                    if self.extra.workspace_kind() == crate::workspace::Workspace::Learn =>
                {
                    self.learn_step_lag(d);
                }
                Some(Action::LearnShowAll)
                    if self.extra.workspace_kind() == crate::workspace::Workspace::Learn =>
                {
                    self.learn_show_all();
                }
                Some(
                    a @ (Action::LearnReplay
                    | Action::LearnWord
                    | Action::LearnPause
                    | Action::LearnLive
                    | Action::LearnLoop
                    | Action::LearnSpeed),
                ) if self.extra.workspace_kind() == crate::workspace::Workspace::Learn
                    && self.monitor.is_some() =>
                {
                    let act = match a {
                        Action::LearnReplay => crate::learn_ui::LearnAct::Replay(self.replay_secs),
                        Action::LearnWord => crate::learn_ui::LearnAct::Word,
                        Action::LearnPause => crate::learn_ui::LearnAct::Pause,
                        Action::LearnLoop => crate::learn_ui::LearnAct::Loop,
                        Action::LearnSpeed => crate::learn_ui::LearnAct::Speed(
                            crate::learn_ui::next_speed(self.extra.learn_speed),
                        ),
                        _ => crate::learn_ui::LearnAct::Live,
                    };
                    self.learn_act(act);
                }
                // the queue "Next Best Station" of the Contest area only (T50.4, T50.11); elsewhere the keys do nothing (the trimmed card
                // of the DX area has the buttons, not the keys)
                Some(Action::Sap(kind))
                    if crate::run::sap_keys_area(self.extra.workspace_kind())
                        && self.state.radar_on
                        // no panel of the cards (a narrow window), no queue on the screen: the keys do nothing (T57.4)
                        && ctx.content_rect().width() >= crate::cards::SIDE_MIN_WINDOW =>
                {
                    let epoch = self.state.sap.queue().view().epoch;
                    self.sap_act(kind, None, epoch);
                }
                // Space pauses or resumes the audio file that plays (T57.1, D3): not while a control has the focus (a button takes Space
                // itself), not in the view of an IQ file (its Space plays the decoded text)
                Some(Action::FilePause)
                    if !self.wide_view_shown()
                        && self.file_ctl.is_some()
                        && ctx.memory(|m| m.focused()).is_none() =>
                {
                    if let Some(ctl) = &self.file_ctl {
                        ctl.pause(!ctl.is_paused());
                    }
                }
                Some(Action::WfSpeed(d)) if self.wf_speed_key_applies() => {
                    let now = ctx.input(|i| i.time);
                    self.step_wf_speed(d, now);
                }
                // PgUp/PgDn move the dial of a received SDR (not the tone): the keys of the wide-band view keep them there
                Some(Action::SdrDial(k)) if self.sdr.is_some() && !self.wide_view_shown() => {
                    self.sdr_set_dial(self.extra.sdr.dial_hz + k * 1000.0);
                }
                Some(Action::FreqSteps(n)) if self.mode == ModeChoice::Single => {
                    let d = n * self.extra.tune_step_hz;
                    if self.extra.rtty_enabled {
                        self.set_rtty_center(self.extra.rtty.center_hz + d);
                    } else {
                        self.freq_hz = freq_after(self.freq_hz, d);
                        self.clear_cw_note();
                        self.pending_mode_send = true;
                    }
                }
                _ => {}
            }
        }
    }

    /// Ctrl+Shift+C (T39.45): the newest callsign goes to the clipboard and the status bar says so, as a click on a chip does. In a
    /// contest the station of the exchange card counts first.
    pub(crate) fn copy_newest_call(&mut self, ctx: &egui::Context) {
        let contest_call = if self.extra.workspace_kind() == crate::workspace::Workspace::Contest {
            self.exchange_areas().caller.call
        } else {
            None
        };
        if let Some(call) = crate::callpanel::newest_callable(
            &self.state.calls,
            contest_call.as_deref(),
            &self.extra.my_call,
        ) {
            ctx.copy_text(call.clone());
            self.copied = Some((call, Instant::now()));
        }
    }

    /// Switches between one signal and every signal: the one function behind the top bar, the
    /// shortcut and the settings window (T24.3). The engine is told in the same frame
    /// (`pending_mode_send`) and the mode is saved with the other settings.
    pub(crate) fn set_mode(&mut self, mode: ModeChoice) {
        // a note about the tuning of the receiver that was left does not belong to the new one
        self.rtty_note = None;
        self.extra.rtty_enabled = false;
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        // text of earlier signals does not belong to the other view
        self.state.channels.retain(|c| !c.closed);
        self.pending_mode_send = true;
    }

    /// One signal or every signal (Ctrl+M and the bar): the Assisted mode of the contest is not
    /// passed on the way to RTTY. From RTTY it goes back to one signal.
    pub(crate) fn toggle_one_many(&mut self) {
        if self.extra.rtty_enabled || self.mode != ModeChoice::Single {
            self.set_mode(ModeChoice::Single);
        } else {
            self.set_mode(ModeChoice::Multi);
        }
    }

    /// CW or RTTY (Ctrl+Y): RTTY off goes back to one signal.
    pub(crate) fn toggle_rtty(&mut self) {
        if self.extra.rtty_enabled {
            self.set_mode(ModeChoice::Single);
        } else {
            self.set_rtty(true);
        }
    }

    /// Switches the fixed RTTY receiver on or off (T36.12). RTTY is a one-signal view; the engine
    /// is rebuilt by `sync_engine` because the effective decoder changes.
    pub(crate) fn set_rtty(&mut self, on: bool) {
        if self.extra.rtty_enabled == on {
            return;
        }
        self.rtty_note = None;
        if on {
            self.mode = ModeChoice::Single;
        }
        self.extra.rtty_enabled = on;
        // text of earlier signals does not belong to the other view
        self.state.channels.retain(|c| !c.closed);
    }

    /// Takes a tuning change of the RTTY pair (`None` = the change would put a tone outside 100-3900 Hz): the
    /// pair is rejected as a whole, nothing is clamped, and the status bar says so. Returns whether it was taken.
    pub(crate) fn take_rtty(&mut self, next: Option<cw_rtty::RttyConfig>) -> bool {
        match next {
            Some(c) => {
                self.extra.rtty = c;
                true
            }
            None => {
                self.rtty_note = Some((RttyNote::OutOfBand, Instant::now()));
                false
            }
        }
    }

    /// Puts the mark tone at `hz` (a click in the waterfall, the mark field), shift and polarity kept. A tone
    /// outside 100-3900 Hz rejects the change.
    pub(crate) fn set_rtty_mark(&mut self, hz: f64) -> bool {
        let next = self.extra.rtty.with_mark(hz);
        self.take_rtty(next)
    }

    /// Moves both tones together so that the centre is `hz` (the wheel and the arrow keys); rejected like
    /// [`CwApp::set_rtty_mark`].
    pub(crate) fn set_rtty_center(&mut self, hz: f64) -> bool {
        let next = self.extra.rtty.with_center(hz);
        self.take_rtty(next)
    }

    /// Sets a free shift (the field of the advanced section); rejected like [`CwApp::set_rtty_mark`].
    pub(crate) fn set_rtty_shift(&mut self, hz: f64) -> bool {
        let next = self.extra.rtty.with_shift(hz);
        self.take_rtty(next)
    }

    /// A shift preset: the mark tone stays (the space tone moves); the centre is fitted so that both tones fit, and a note says
    /// where the mark went when that moved it.
    pub(crate) fn pick_rtty_shift(&mut self, hz: f64) {
        // the mark stays where it is; only a pair that would not fit
        // moves the mark
        let mark = self.extra.rtty.mark_hz();
        self.extra.rtty = self.extra.rtty.with_shift_fitted(hz);
        if (self.extra.rtty.mark_hz() - mark).abs() > 0.5 {
            self.rtty_note = Some((RttyNote::Moved(self.extra.rtty.mark_hz()), Instant::now()));
        }
    }

    /// Takes a CW tone from the frequency field (T39.61): inside 200-3500 Hz it is the new tuning; a drag or an arrow key
    /// (`stepping`) past an edge stops at the edge; a value that was typed outside the range is not taken (the old tuning stays) and the status bar says
    /// so, as for an RTTY tone out of band. Returns whether the tuning was set.
    pub(crate) fn take_cw_tone(&mut self, hz: f64, stepping: bool) -> bool {
        use cw_engine::waterfall::{TUNE_MAX_HZ, TUNE_MIN_HZ};
        if hz.is_finite() && (TUNE_MIN_HZ..=TUNE_MAX_HZ).contains(&hz) {
            self.freq_hz = hz;
            self.clear_cw_note();
            return true;
        }
        if stepping && hz.is_finite() {
            self.freq_hz = hz.clamp(TUNE_MIN_HZ, TUNE_MAX_HZ);
            self.clear_cw_note();
            return true;
        }
        self.note_cw_out_of_range();
        false
    }

    /// Drops the note "tone out of range" when a later tuning is taken (field, click, menu, arrows, wheel; T39.61): it
    /// describes the tuning that was refused, not the one in force now. Notes of other kinds stay.
    pub(crate) fn clear_cw_note(&mut self) {
        if matches!(self.rtty_note, Some((RttyNote::CwOutOfRange(_), _))) {
            self.rtty_note = None;
        }
    }

    /// Says in the status bar that a tone outside 200-3500 Hz was refused (typed, or clicked in the dimmed part of the
    /// waterfall) and which tuning stays (T39.61).
    pub(crate) fn note_cw_out_of_range(&mut self) {
        self.rtty_note = Some((RttyNote::CwOutOfRange(self.freq_hz), Instant::now()));
    }

    /// The text of the note about the RTTY tuning, while it is shown.
    pub(crate) fn rtty_note_text(&self) -> Option<String> {
        let (note, at) = self.rtty_note.as_ref()?;
        if at.elapsed() >= RTTY_NOTE_SHOWN {
            return None;
        }
        Some(match note {
            RttyNote::OutOfBand => txt().tone_out_of_band.to_string(),
            RttyNote::Moved(mark) => fill(txt().rtty_fit_note, &[&format!("{mark:.0}")]),
            RttyNote::CwOutOfRange(kept) => fill(
                txt().cw_tone_range,
                &[
                    &format!("{:.0}", cw_engine::waterfall::TUNE_MIN_HZ),
                    &format!("{:.0}", cw_engine::waterfall::TUNE_MAX_HZ),
                    &format!("{kept:.0}"),
                ],
            ),
        })
    }

    /// Tells a running engine what the bars changed: the mode or tuning, and the decoder.
    pub(crate) fn sync_engine(&mut self, eff_before: DecoderKind) {
        if !self.freq_editing && !self.settings_editing {
            self.rtty_applied = self.extra.rtty.clone();
        }
        if self.worker.is_none() {
            self.pending_mode_send = false;
            return;
        }
        if self.pending_mode_send {
            self.pending_mode_send = false;
            // the receive frequency moved: the automaton's cards are empty (CRB2-1, as the page's retune on a new frequency)
            if (self.freq_hz - self.sent_freq_hz).abs() > f64::EPSILON {
                self.state.retune();
            }
            self.sent_freq_hz = self.freq_hz;
            self.send(Command::SetMode(self.engine_mode()));
        }
        // the engine is rebuilt only when the effective decoder really changes
        let eff_after = self.effective_decoder();
        if eff_after != eff_before {
            self.state.last_error = None;
            self.send(Command::SetDecoder(eff_after));
        }
        // the key-down stretches for the bar of the Learn area (T49.6): only while that bar is in view
        let key_runs = self.extra.workspace_kind() == crate::workspace::Workspace::Learn
            && (self.extra.learn_keybar
                || self.extra.learn_auto
                || self.extra.learn_hand
                || self.extra.learn_farns > 1.001);
        if key_runs != self.keyruns_sent {
            self.keyruns_sent = key_runs;
            self.send(Command::SetKeyRuns(key_runs));
        }
        // AFC is live: the running channels take it at once, nothing is closed
        if self.extra.afc != self.afc_sent {
            self.afc_sent = self.extra.afc;
            self.send(Command::SetAfc(self.extra.afc));
        }
        let rtty = self.effective_rtty();
        if rtty != self.rtty_sent {
            if rtty.is_some() != self.rtty_sent.is_some() {
                self.note_receiver_change(rtty.is_some());
            }
            self.state.last_error = None;
            self.rtty_sent = rtty.clone();
            // the context goes with the receiver in one rebuild: for RTTY the book of the marks (T52.4)
            let context = self.current_settings().receiver_context(
                rtty.is_some(),
                self.exe_dir.as_deref(),
                &self.cwd,
            );
            self.send(Command::SetReceiver(rtty, context));
        }
    }

    /// Puts a line between the text of two receivers in the transcript: they must not run into
    /// each other (the text stays; the line says which receiver the text below comes from and when).
    pub(crate) fn note_receiver_change(&mut self, rtty: bool) {
        let name = if rtty { txt().mode_rtty } else { "CW" };
        let clock = crate::cards::clock_for(self.utc_anchor, self.state.stream_time_s);
        self.state.dividers.push(crate::state::Divider {
            t_s: self.state.stream_time_s,
            text: fill(txt().rx_divider, &[name, &clock]),
        });
    }

    pub(crate) fn engine_mode(&self) -> Mode {
        self.current_settings().engine_mode()
    }

    /// Saves the settings when something changed since the last save.
    pub(crate) fn save_if_changed(&mut self) {
        if !self.freq_editing
            && !self.settings_editing
            && !self.tutorial.as_ref().is_some_and(|t| t.first_run)
            && self.current_settings() != self.last_saved
        {
            self.save_now();
        }
    }

    /// Writes the settings file.
    pub(crate) fn save_now(&mut self) {
        let now = self.current_settings();
        if let Err(e) = now.save(&self.settings_path) {
            self.ui_error = Some(fill(txt().settings_save_error, &[&e.to_string()]));
        }
        self.last_saved = now;
    }

    pub(crate) fn refresh_devices(&mut self) {
        match list_input_devices() {
            Ok(d) => {
                self.devices = d;
                self.ui_error = None;
            }
            Err(e) => {
                self.devices.clear();
                self.ui_error = Some(e.to_string());
            }
        }
    }

    pub(crate) fn mode_index(&self) -> usize {
        match self.mode {
            ModeChoice::Single => 0,
            ModeChoice::Multi => 1,
        }
    }

    pub(crate) fn refresh_models(&mut self) {
        self.lm_available =
            find_file(&self.extra.lm_path, self.exe_dir.as_deref(), &self.cwd).is_some();
        // the country file is read once, also without the contest profile (callsign tooltips)
        self.cty = self
            .extra
            .cty_file(self.exe_dir.as_deref(), &self.cwd)
            .and_then(|p| cw_lang::cty::CtyTable::load(&p).ok());
        (self.book_report, self.scp_book) =
            crate::bookinfo::probe(&self.extra.scp_path, self.exe_dir.as_deref(), &self.cwd);
        for (i, choice) in [DecoderChoice::NeuralSmall, DecoderChoice::NeuralLarge]
            .into_iter()
            .enumerate()
        {
            self.models[i] = choice.model_name().and_then(|n| {
                find_model(
                    &self.extra.models_dir,
                    n,
                    self.exe_dir.as_deref(),
                    &self.cwd,
                )
            });
        }
    }

    pub(crate) fn model_path(&self, choice: DecoderChoice) -> Option<PathBuf> {
        match choice {
            DecoderChoice::Classic => None,
            DecoderChoice::NeuralSmall => self.models[0].clone(),
            DecoderChoice::NeuralLarge => self.models[1].clone(),
        }
    }

    pub(crate) fn available(&self, choice: DecoderChoice) -> bool {
        choice.model_name().is_none() || self.model_path(choice).is_some()
    }

    /// The RTTY receiver the engine should run: `None` = the CW channels. The settings are the
    /// applied copy, so a drag of a field does not retune the engine on every frame.
    pub(crate) fn effective_rtty(&self) -> Option<cw_rtty::RttyConfig> {
        self.extra.rtty_enabled.then(|| self.rtty_applied.clone())
    }

    /// The chosen decoder, or the classic one when its model is missing.
    pub(crate) fn effective_decoder(&self) -> DecoderKind {
        let choice = self.decoder_by_mode[self.mode_index()];
        match self.model_path(choice) {
            Some(model_dir) => DecoderKind::Neural { model_dir },
            None => DecoderKind::Classic,
        }
    }

    /// Whether the dimming of low-confidence transmissions (B2) can apply to what runs: the neural CW decoder only (the scale of
    /// the confidence of the classic decoder and of RTTY is another one and was not measured), and not in the Multi mode (its view
    /// is a list of channels, not of transmissions).
    pub(crate) fn dim_applicable(&self) -> bool {
        self.mode == ModeChoice::Single
            && self.effective_rtty().is_none()
            && matches!(self.effective_decoder(), DecoderKind::Neural { .. })
    }

    /// Why the dimming switch is greyed out: the Multi mode on its own (the receiver is the neural CW decoder) has a reason of its
    /// own, anything else is the scale of the confidence of the classic decoder and of RTTY.
    pub(crate) fn dim_inactive_reason(&self) -> &'static str {
        if self.mode == ModeChoice::Multi
            && self.effective_rtty().is_none()
            && matches!(self.effective_decoder(), DecoderKind::Neural { .. })
        {
            txt().dim_multi_tip
        } else {
            txt().dim_inactive_tip
        }
    }

    /// Why the callsign panel shows no `√`/`≈` marks, in words; `None` when nothing stands in
    /// the way (T24.6).
    pub(crate) fn marks_note(&self) -> Option<String> {
        use crate::bookinfo::{BookReport, MarksBlock};
        let neural = matches!(self.effective_decoder(), DecoderKind::Neural { .. });
        let why = match self.marks_blocker_now(neural)? {
            MarksBlock::ContextOff => txt().marks_off_context.to_string(),
            MarksBlock::LmMissing => txt().marks_off_lm.to_string(),
            MarksBlock::ClassicDecoder => txt().marks_off_classic.to_string(),
            MarksBlock::BookUnavailable => match &self.book_report {
                BookReport::Unreadable { path, error } => fill(
                    txt().marks_off_book_unreadable,
                    &[&path.display().to_string(), error],
                ),
                _ => fill(txt().marks_off_book, &[&self.extra.scp_path]),
            },
        };
        Some(why)
    }

    /// What stands in the way of the marks now: for the CW channels the chain of [`marks_blocker`]; for the RTTY receiver the
    /// book alone (T52.4: no context and no model there, so only a book that is missing or unreadable keeps the marks away).
    ///
    /// [`marks_blocker`]: crate::bookinfo::marks_blocker
    fn marks_blocker_now(&self, neural: bool) -> Option<crate::bookinfo::MarksBlock> {
        use crate::bookinfo::{marks_blocker, MarksBlock};
        if self.extra.rtty_enabled {
            return (!matches!(self.book_report, crate::bookinfo::BookReport::Loaded { .. }))
                .then_some(MarksBlock::BookUnavailable);
        }
        marks_blocker(
            self.extra.context,
            self.lm_available,
            neural,
            &self.book_report,
        )
    }

    /// [`CwApp::marks_note`] without the path of the book, for the body of the Context tab (the
    /// path and the reason are in the tooltip of the note).
    pub(crate) fn marks_note_short(&self) -> Option<String> {
        use crate::bookinfo::BookReport;
        let full = self.marks_note()?;
        let neural = matches!(self.effective_decoder(), DecoderKind::Neural { .. });
        let book_only =
            self.marks_blocker_now(neural) == Some(crate::bookinfo::MarksBlock::BookUnavailable);
        if !book_only {
            return Some(full);
        }
        Some(
            match &self.book_report {
                BookReport::Unreadable { .. } => txt().marks_off_book_unreadable_short,
                _ => txt().marks_off_book_short,
            }
            .to_string(),
        )
    }

    /// The short status-bar text next to [`CwApp::marks_note`]: "Callsign book: none" when the
    /// book is the reason, the general text otherwise.
    pub(crate) fn marks_status_text(&self) -> &'static str {
        use crate::bookinfo::MarksBlock;
        let neural = matches!(self.effective_decoder(), DecoderKind::Neural { .. });
        match self.marks_blocker_now(neural) {
            Some(MarksBlock::BookUnavailable) => txt().marks_off_book_status,
            _ => txt().marks_off_status,
        }
    }

    /// The error of the banner (T39.44) when the chosen model is missing and the classic decoder is used.
    pub(crate) fn missing_model_message(&self) -> Option<String> {
        if self.extra.rtty_enabled {
            return None;
        }
        let choice = self.decoder_by_mode[self.mode_index()];
        if self.available(choice) {
            return None;
        }
        Some(fill(
            txt().model_missing,
            &[choice.model_name().unwrap_or("")],
        ))
    }

    /// An empty state for a new session or file. The picture keeps the speed of the setting (T38.16): a state made by
    /// `AppState::default()` alone would fall back to the old speed of one column per decoder row.
    pub(crate) fn fresh_state(&self) -> AppState {
        let mut state = AppState::default();
        state.waterfall.set_rows_per_s(self.extra.wf_speed_now());
        state
    }

    pub(crate) fn start(&mut self) {
        // a new attempt shows its error again, even when it is the one the banner was closed for (T39.57)
        self.error_closed = None;
        // the bar of an ended file goes with the first start of a capture
        self.file_resume = None;
        // a capture is not the file: a failed start leaves no offer of "Open as IQ" either (the page does the same)
        self.iq_offer = None;
        if crate::sdr_ui::band_wanted(&self.extra.sdr) {
            self.start_band();
            return;
        }
        if crate::sdr_ui::sdr_wanted(&self.extra.sdr) {
            self.start_sdr();
            return;
        }
        let (capture, consumer) = match Capture::start_with(
            self.device.as_deref(),
            cw_audio::ChannelSelect::parse(&self.extra.input_channel),
        ) {
            Ok(x) => x,
            Err(e) => {
                self.ui_error = Some(e.to_string());
                return;
            }
        };
        self.input_name = self
            .device
            .clone()
            .unwrap_or_else(|| txt().device_default.into());
        let mut cfg = self
            .current_settings()
            .to_engine_config(capture.sample_rate());
        cfg.decoder = self.effective_decoder();
        cfg.rtty = self.effective_rtty();
        self.rtty_sent = cfg.rtty.clone();
        self.afc_sent = cfg.afc;
        self.keyruns_sent = false;
        let source = self.tap_source(Box::new(RingSource(consumer)), capture.sample_rate());
        match Worker::spawn(cfg, source) {
            Ok((worker, events)) => {
                self.wide_detach();
                self.state = self.fresh_state();
                self.configure_alerts();
                self.utc_anchor = system_unix_s();
                self.sent_freq_hz = self.freq_hz;
                self.worker = Some(worker);
                self.events = Some(events);
                self.source_rate = Some(capture.sample_rate());
                self.start_session(capture.sample_rate());
                self.capture = Some(capture);
                self.iq_offer = None;
                self.ui_error = None;
            }
            Err(e) => {
                self.monitor = None;
                self.ui_error = Some(e.to_string());
            }
        }
    }

    /// Passes the audio of a live input on to the engine and to the monitor of the Learn area (T49.4): the monitor thread starts
    /// with the input and plays, replays and pauses a copy of it; the engine gets the audio as it always did.
    pub(crate) fn tap_source(
        &mut self,
        source: Box<dyn cw_engine::AudioSource>,
        rate: u32,
    ) -> Box<dyn cw_engine::AudioSource> {
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(rate as usize * 4);
        // the times of a selection are those of the earlier stream: "Magic selection" starts over (T50.7)
        self.magnify_close();
        self.monitor = Some(crate::monitor::Monitor::spawn(
            consumer,
            rate,
            self.extra.monitor_device.clone(),
            self.extra.learn_volume,
            self.extra.learn_monitor,
        ));
        if let Some(m) = &self.monitor {
            m.send(crate::monitor::Cmd::Speed(self.extra.learn_speed));
        }
        self.tone_sent = None; // the new monitor is told the tone on the next frame
        self.farns_sent = None; // and Farnsworth
        self.learn_follow = true;
        Box::new(crate::monitor::TapSource::new(source, producer))
    }

    /// Opens the file dialog of the "Open WAV..." buttons; the file plays when it is chosen. The window is
    /// drawn again when the dialog closes.
    pub(crate) fn open_wav_dialog(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        let parent = self.dialog_parent.take();
        self.wav_picker
            .open(PathBuf::from(self.wav_path.trim()), parent, move || {
                ctx.request_repaint();
            });
    }

    /// True while a file or folder dialog is open: the buttons that open one wait for it.
    pub(crate) fn dialog_open(&self) -> bool {
        self.wav_picker.is_open() || self.path_picker.is_open()
    }

    /// Opens the dialog of a path field's "Browse…" button; the chosen path goes into the field when it closes.
    pub(crate) fn open_path_dialog(
        &mut self,
        ctx: &egui::Context,
        field: crate::pathpicker::PathField,
        current: &str,
    ) {
        let ctx = ctx.clone();
        let parent = self.dialog_parent.take();
        self.path_target = Some(field);
        crate::pathpicker::open(
            &mut self.path_picker,
            field,
            PathBuf::from(current.trim()),
            parent,
            move || ctx.request_repaint(),
        );
    }

    /// Puts the path chosen in a "Browse…" dialog into its field. A dialog that was cancelled changes nothing.
    pub(crate) fn apply_chosen_path(&mut self) {
        // the dialog cannot open on this system: the field stays usable for typing, nothing else is said
        let _ = self.path_picker.take_not_opened();
        let chosen = self.path_picker.poll();
        let field = self.path_target.take();
        let (Some(path), Some(field)) = (chosen, field) else {
            return;
        };
        let value = path.display().to_string();
        match field {
            crate::pathpicker::PathField::Model => self.change(Setting::LmPath(value)),
            crate::pathpicker::PathField::Scp => self.change(Setting::ScpPath(value)),
            crate::pathpicker::PathField::Cty => self.change(Setting::CtyPath(value)),
            crate::pathpicker::PathField::ExchangeList => self.extra.exchange_list_path = value,
            crate::pathpicker::PathField::ModelsDir => {
                self.change(Setting::ModelsDir(value));
                self.refresh_models();
            }
            crate::pathpicker::PathField::SessionDir => self.change(Setting::SessionDir(value)),
        }
    }

    /// A file dropped on the window (`dropped`) or chosen in the dialog plays at once.
    pub(crate) fn play_chosen_file(&mut self, dropped: Option<PathBuf>) {
        let chosen = dropped.or_else(|| self.wav_picker.poll());
        if self.wav_picker.take_not_opened() {
            self.ui_error = Some(txt().no_file_dialog.to_string());
        }
        if let Some(path) = chosen {
            self.wav_path = path.display().to_string();
            self.ui_error = None;
            self.state.last_error = None;
            self.start_file();
        }
    }

    /// Plays a WAV file at real-time speed through the decoder (no sound is played), or opens it as an IQ recording when it is one.
    pub(crate) fn start_file(&mut self) {
        self.start_file_as(FileOpen::Auto);
    }

    /// "Open as IQ" for the file that plays as audio and offers it (the status bar).
    pub(crate) fn open_offered_as_iq(&mut self) {
        if let Some(path) = self.iq_offer.take() {
            self.wav_path = path.display().to_string();
            self.start_file_as(FileOpen::AsIq);
            // the next thing to do is the frequency (the field is there when the file does not say it)
            if let Some(open) = self.iq_file.as_mut() {
                open.focus_center = open.info.center_hz.is_none();
            }
        }
    }

    /// "Open as audio" for the open IQ file (its panel): the file plays as audio, its left channel, as a plain WAV file does.
    pub(crate) fn open_iq_as_audio(&mut self) {
        let Some(open) = self.iq_file.as_ref() else {
            return;
        };
        let Some(path) = open.path.clone() else {
            return;
        };
        // what was typed for the frequency waits for the way back to IQ
        self.iq_typed_center =
            (!open.center_text.trim().is_empty()).then(|| (path.clone(), open.center_text.clone()));
        self.wav_path = path.display().to_string();
        self.start_file_as(FileOpen::AsAudio);
        // the keyboard goes on to Start (the button that was clicked is gone with the panel)
        if self.iq_file.is_none() {
            self.focus_start = true;
        }
    }

    /// [`CwApp::start_file`] with the way the person asked for ([`FileOpen`]).
    pub(crate) fn start_file_as(&mut self, how: FileOpen) {
        // a new attempt shows its error again, even when it is the one the banner was closed for (T39.57)
        self.error_closed = None;
        // every attempt starts without the offer of the file before: it comes back only for the file that is opened now
        self.iq_offer = None;
        // a file that goes on from where it stopped (T62.2): its path, its place and the offer it came with
        let resume = if how == FileOpen::Resume {
            self.file_resume.take()
        } else {
            None
        };
        if let Some(r) = &resume {
            self.wav_path = r.path.display().to_string();
        }
        let path = self.wav_path.trim().to_string();
        // an IQ recording is not played: it opens in its own panel (T43.2); a file the IQ reader does not take goes on as audio.
        // Asked to open as audio, the file is not looked at (it is one the IQ reader took, so it can be offered back as IQ).
        let probe = match how {
            FileOpen::AsAudio => cw_iq::info::Probe::Audio {
                problem: None,
                iq_offer: true,
            },
            // the file was read as audio before: it is not looked at again, and the offer it had is the one it keeps
            FileOpen::Resume => cw_iq::info::Probe::Audio {
                problem: None,
                iq_offer: resume.as_ref().is_some_and(|r| r.offer),
            },
            FileOpen::Auto => cw_iq::info::probe_path(Path::new(&path)),
            FileOpen::AsIq => {
                cw_iq::info::probe_path_as(Path::new(&path), cw_iq::info::OpenMode::AsIq)
            }
        };
        let (problem, iq_offer) = match probe {
            cw_iq::info::Probe::Iq { info } => {
                self.open_iq_file(*info, PathBuf::from(&path));
                return;
            }
            cw_iq::info::Probe::Refused { refusal } => {
                self.ui_error = Some(format!(
                    "{}: {}",
                    file_name_of(&path),
                    crate::iq_file::refusal_text(&refusal)
                ));
                return;
            }
            // what is wrong with the file as a WAV file, for the message when the audio reader cannot read it either
            cw_iq::info::Probe::Audio { problem, iq_offer } => (problem, iq_offer),
            cw_iq::info::Probe::HeaderTooLong => (None, false),
        };
        // a two-channel file that does not play as audio (not closed, a rate the decoder does not take, a card that does not
        // start) can still be opened as IQ: the offer stays, unless an IQ file is open (then the panel is the way back)
        let offer = iq_offer.then(|| PathBuf::from(&path));
        let kept = offer.clone().filter(|_| self.iq_file.is_none());
        // the header says the rate before a byte of the data is read: a file of 2 GiB is not read to find that it cannot play
        if let Ok((rate, _)) = cw_engine::wav::wav_info(Path::new(&path)) {
            if !cw_core::limits::AUDIO_SAMPLE_RATES.contains(&rate) {
                self.ui_error = Some(fill(
                    txt().wav_failed,
                    &[
                        &file_name_of(&path),
                        &fill(txt().wav_rate, &[&rate.to_string()]),
                    ],
                ));
                self.iq_offer = kept;
                return;
            }
        }
        // load first: a bad path must not stop a running capture
        let channel = cw_engine::wav::WavChannel::parse(&self.extra.input_channel);
        let (samples, rate) = match read_wav_channel(Path::new(&path), channel) {
            Ok(x) => x,
            Err(e) => {
                // a file that cannot be read now keeps the place it had
                self.file_resume = resume.clone().or(self.file_resume.take());
                self.iq_offer = kept;
                self.ui_error = Some(fill(
                    txt().wav_failed,
                    &[
                        &file_name_of(&path),
                        &crate::iq_file::wav_reason(
                            problem,
                            e.to_string().trim_start_matches("wav error: "),
                        ),
                    ],
                ));
                return;
            }
        };
        // a file opened over a sound-card capture stops the capture and plays on; the text, the chips and the exchange
        // stay, and a line says where the file starts
        // (a second file opened while such a file plays, or after it, keeps that text too: L5-4)
        let over_capture = (self.worker.is_some() && self.live_source())
            || self.state.has_earlier_session()
            || resume.is_some();
        if self.worker.is_some() {
            self.stop();
        }
        self.input_name = txt().input_file.into();
        let mut cfg = self.current_settings().to_engine_config(rate);
        cfg.decoder = self.effective_decoder();
        cfg.rtty = self.effective_rtty();
        self.rtty_sent = cfg.rtty.clone();
        self.afc_sent = cfg.afc;
        self.keyruns_sent = false;
        let start_frame = resume
            .as_ref()
            .map_or(0, |r| usize::try_from(r.frame).unwrap_or(0));
        let (source, control) = FileSource::with_control(samples, rate, true, start_frame);
        match Worker::spawn(cfg, Box::new(source)) {
            Ok((worker, events)) => {
                if over_capture {
                    // the file starts where the wall clock is now on the time axis of the capture (the idle time between
                    // the two is in it), so its UTC times are right
                    let wall_pos = self
                        .utc_anchor
                        .zip(system_unix_s())
                        .map_or(0.0, |(anchor, now)| now - anchor);
                    let at = self.state.begin_session_not_before(wall_pos);
                    let name = Path::new(&path)
                        .file_name()
                        .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                    // the file that goes on from where it stopped is the same text: no line says it starts
                    if resume.is_none() {
                        self.state.dividers.push(crate::state::Divider {
                            t_s: at,
                            text: fill(txt().file_divider, &[&name]),
                        });
                    }
                } else {
                    self.state = self.fresh_state();
                }
                self.wide_detach();
                self.configure_alerts();
                // the text of an earlier capture keeps its UTC times (the capture's clock goes on: a file plays in
                // real time); a file alone has no wall clock
                if !over_capture {
                    self.utc_anchor = None;
                }
                self.file_ctl = Some(control);
                self.file_resume = None;
                self.sent_freq_hz = self.freq_hz;
                self.iq_file = None;
                self.iq_offer = offer;
                self.worker = Some(worker);
                self.events = Some(events);
                self.capture = None;
                self.source_rate = Some(rate);
                self.ui_error = None;
            }
            Err(e) => {
                // the file did not start (the engine refused it): the offer of the file stays, as for a file that cannot be read
                self.ui_error = Some(e.to_string());
                self.iq_offer = kept;
                self.file_resume = resume;
            }
        }
    }

    pub(crate) fn stop(&mut self) {
        // a file that is stopped half way keeps its place: Start goes on from there; at its end the bar stays, Start is the capture (T62.2)
        if let Some(ctl) = self.file_ctl.take() {
            if self.worker.is_some() {
                self.file_resume = Some(FileResume {
                    path: PathBuf::from(self.wav_path.trim()),
                    frame: ctl.position_frames(),
                    total: ctl.total_frames(),
                    rate: self.source_rate.unwrap_or(0),
                    offer: self.iq_offer.is_some(),
                });
            }
        }
        if let Some(w) = self.worker.take() {
            w.stop();
        }
        // the worker flushes decoders and closes channels before it ends
        if let Some(rx) = self.events.take() {
            while let Ok(ev) = rx.try_recv() {
                self.apply_event(ev);
            }
        }
        // the end of a stream: the zone signs of its last seconds have no later status to release them (RU5-3)
        self.state
            .release_zone_signs(self.state.stream_time_s, true);
        // the learning view shows the tail it was still hiding (M49)
        self.state.learn.stop();
        // the stream time stops: an open question would never expire and its callsign would stay masked (T56.2, as on the page)
        self.state.quiz.dismiss();
        // no edge flash stays lit after the session or file (CR38-6)
        self.state.waterfall.clear_now();
        // the cards of the stations and the Radar are the live picture: after Stop they would still claim "now" and "0 s ago" (T56.6, T57.6)
        self.state.stations.clear();
        self.state.radar.reset();
        // a window of Ctrl+Shift+B left open to the end of the run is saved with what was typed, while the log is still open (T59.2)
        if let Some(w) = self.mark_window.take() {
            self.mark_bad_at(w.text.trim(), w.opened_at);
            // the focus goes back to the opener, as when the window is saved or closed by hand (T61.2)
            self.focus_restore = w.return_focus.map(|id| (id, 2));
        }
        self.session = None;
        // the session is over: nothing stays dimmed as "may still change" (T48.5)
        self.sync_rolling_state();
        let e = self.tnc.sync(None);
        self.tnc_report(e);
        self.capture = None;
        // the monitor and its buffer go: a selection has no sound to cut any more (T50.7)
        self.magnify_close();
        self.monitor = None;
        self.stop_sdr();
        self.stop_band();
        self.source_rate = None;
        self.flush_recording_log();
        // the thread ended without announcing the end of the recording (it died): drop the state
        if let Some(wav) = self.rec_path.take() {
            if wav.exists() {
                self.ui_error = Some(fill(txt().rec_interrupted, &[&wav.display().to_string()]));
            }
        }
    }
}

impl Default for CwApp {
    fn default() -> Self {
        Self::new()
    }
}

impl CwApp {
    /// The part of the frame that must go on while the window is minimized or fully occluded:
    /// receiving the engine's events. eframe then runs no `ui` (only [`eframe::App::logic`]), and
    /// the events channel of the engine thread is unbounded, so without this its queue would grow
    /// by about 70 KiB per second (spectrum rows) for as long as the window stays hidden (S8).
    /// A hidden window is repainted at most every 100 ms, which is plenty for draining.
    pub(crate) fn drain_while_hidden(&mut self, ctx: &egui::Context) {
        if self.worker.is_some() {
            self.drain_events();
            ctx.request_repaint_after(REPAINT);
        }
    }
}

/// An audio file that is not playing now but has a bar: it was stopped half way (Start goes on from `frame`) or it ended (`frame` is
/// its end: Start is the capture again, and a jump back in it makes it Start's file once more).
#[derive(Clone, Debug)]
pub(crate) struct FileResume {
    /// The file.
    pub path: PathBuf,
    /// Where it was, frames from the start.
    pub frame: u64,
    /// Its length, frames.
    pub total: u64,
    /// Its sample rate, Hz.
    pub rate: u32,
    /// The "Open as IQ" offer that came with it (a file with two channels).
    pub offer: bool,
}

impl FileResume {
    /// True when the file was played to its end.
    pub(crate) fn ended(&self) -> bool {
        self.frame >= self.total
    }
}

/// How the person asked for a file to be opened (T43.2b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileOpen {
    /// As the file's marks say (IQ recording, or audio).
    Auto,
    /// "Open as audio": the left channel plays as sound, whatever the marks.
    AsAudio,
    /// "Open as IQ": a two-channel file opens in the IQ panel, whatever the marks.
    AsIq,
    /// Start after a Stop half way: the file goes on from where it was (T62.2); the text stays and no line says it starts.
    Resume,
}

impl CwApp {
    /// The main window: the bar, the waterfall, the transcript with its buttons and the side cards.
    pub(crate) fn main_layout(&mut self, ui: &mut egui::Ui, eff_before: DecoderKind) {
        egui::Panel::top("top")
            .frame(crate::theme::bar_frame(ui.style()))
            .exact_size(crate::topbar::bar_height(ui.ctx()))
            .show(ui, |ui| self.top_bar(ui));
        self.alert_banner(ui);
        self.error_banner(ui);
        self.sdr_tick(ui.ctx());
        if self.sdr.is_some() {
            egui::Panel::top("sdr-strip").show(ui, |ui| self.sdr_strip(ui));
        }
        self.band_tick(ui.ctx());
        if self.band.is_some() {
            egui::Panel::top("band-strip").show(ui, |ui| self.band_strip(ui));
        }
        // the bar of the audio file: pause, jumps, the place in it (T55.6)
        if self.file_bar_shown() && self.iq_file.is_none() {
            egui::Panel::top("file-bar").show(ui, |ui| self.file_bar(ui));
        }
        let open_as_iq = egui::Panel::bottom("status")
            .frame(crate::theme::footer_frame(ui.style()))
            .show(ui, |ui| self.status_bar(ui))
            .inner;
        if open_as_iq {
            self.open_offered_as_iq();
        }
        let ctx = ui.ctx().clone();
        self.settings_window(&ctx);
        self.tutorial_window(&ctx);
        self.magnify_panel(&ctx);
        self.mark_window_ui(&ctx);
        self.sync_engine(eff_before);
        if self.band.is_some() {
            self.band_view(ui);
            return;
        }
        // the Learn area (M49): its controls are a copy of the settings, written back after the frame
        self.sync_learn();
        self.sync_learn_tone();
        self.sync_learn_farns();
        let mut learn_controls = self.learn_controls();
        let learn_channel = self.learn_channel();
        let mut learn_acts: Vec<crate::learn_ui::LearnAct> = Vec::new();
        // the "Stations" card of the Learn area (T49.8)
        let stations_rows = self.state.stations.stations();
        let stations_limits = self.state.stations.limits();
        let mut stations_out = crate::learn_ui::StationsOut::default();
        let in_learn = self.extra.workspace_kind() == crate::workspace::Workspace::Learn;
        let mon_view = self
            .monitor
            .as_ref()
            .filter(|_| in_learn)
            .map(crate::monitor::Monitor::view);
        // the moment of the sound while it is a replay or a pause (`None`: the live sound)
        let mon_heard = mon_view.as_ref().and_then(|v| v.heard_s);
        // the quiz after an exchange (T49.12): it waits for the live sound; a replay, a pause and a loop have `heard_s`
        self.learn_quiz_step(in_learn, mon_heard.is_none());
        self.learn_repeats_step(in_learn);
        self.learn_auto_step(in_learn);
        let mon_speed = mon_view.as_ref().map_or(1.0, |v| v.speed);
        let mon_head = mon_view.as_ref().map(|v| v.head_s);
        let mon_ui = crate::learn_ui::MonitorUi {
            available: self.monitor.is_some(),
            file_run: in_learn
                && self.worker.is_some()
                && !self.live_source()
                && self.iq_file.is_none(),
            text_time: mon_view
                .as_ref()
                .and_then(|v| v.heard_s)
                .filter(|_| self.learn_follow),
            hide_text: self.loop_hidden && mon_view.as_ref().is_some_and(|v| v.looping),
            view: mon_view.unwrap_or_default(),
            devices: if in_learn {
                self.output_devices.clone()
            } else {
                Vec::new()
            },
            device: self.extra.monitor_device.clone(),
            speed: if self.extra.learn_auto {
                mon_speed
            } else {
                self.extra.learn_speed
            },
            farns: self.extra.learn_farns,
            trace: if in_learn {
                self.learn_trace(learn_channel, mon_heard.filter(|_| self.learn_follow))
            } else {
                None
            },
            hand: if in_learn {
                self.learn_hand(learn_channel, mon_heard.filter(|_| self.learn_follow))
            } else {
                None
            },
            quiz: self.state.quiz.visible().cloned(),
            quiz_hold: self.state.quiz.hold_call().map(str::to_string),
            bar: if in_learn && self.extra.learn_keybar {
                // the sound that is heard (a replay or a pause), else the live stream a little behind (the key mask reports late)
                let heard = mon_heard;
                // the live edge moves with the sound of the monitor (its view is new every few milliseconds), not with the status of the
                // engine, which comes every 0.5 s and made the bar jump (T49.19); the same time axis
                let now = mon_head.map_or(self.state.stream_time_s, |h| {
                    h.max(self.state.stream_time_s)
                });
                match learn_channel {
                    Some(ch) => {
                        let kb = &self.state.keybar;
                        let right = kb.right_edge(ch, heard, now);
                        kb.window(ch, right, cw_lang::keybar::DEFAULT_WIDTH_S)
                    }
                    None => Vec::new(),
                }
            } else {
                Vec::new()
            },
        };
        let policy = Policy {
            uncertain_below: self.extra.uncertain_below,
            unreadable_below: self
                .extra
                .show_unreadable
                .then_some(self.extra.unreadable_below),
            alt: self.extra.alt_policy(),
        };
        // one panel per orientation (T39.40): its own size, and the default of the orientation applies when it changes
        // the default follows the height of the window in a short one (S-3); a height the user set is kept
        let default_h = self
            .extra
            .panel_px_for_window(ui.ctx().content_rect().height());
        // an open IQ recording (T43.2) has a panel of its own in this place: its own size (the rows of the table), and the
        // height of the waterfall that the user set is not touched by it
        self.wide_sync();
        let iq_open = self.iq_panel_shown();
        let wide_open = self.wide_view_shown();
        let panel_id = if wide_open {
            format!("iq-rf-{}-{}", self.extra.workspace, self.extra.wf_orient)
        } else if iq_open {
            "iq-file".to_string()
        } else {
            format!(
                "waterfall-{}-{}",
                self.extra.workspace, self.extra.wf_orient
            )
        };
        // the wide-band view of an IQ file needs more room than the audio waterfall (axes, map, bar): it starts taller
        // with no audio there is no transcript worth the room under it: the picture takes the larger part of the window
        let window_h = ui.ctx().content_rect().height();
        let default_h = if wide_open {
            (window_h * 0.58).max(220.0)
        } else {
            default_h
        };
        let max_h = if wide_open {
            (window_h * 0.8).max(400.0)
        } else {
            400.0
        };
        let default_h = match &self.iq_file {
            Some(open) if iq_open && !wide_open => crate::iq_file::panel_height(
                open,
                ui.ctx().content_rect().height(),
                self.visible_errors().len() as f32 * crate::alert_ui::BANNER_HEIGHT,
            ),
            _ => default_h,
        };
        let wf = egui::Panel::top(panel_id)
            .resizable(true)
            .default_size(default_h)
            .size_range(60.0..=max_h)
            .show(ui, |ui| {
                self.waterfall_panel(ui);
            });
        // the settings panel of the waterfall (T39.23): a window beside the picture, not modal
        self.wf_settings_window(&ctx);
        // the data of the open IQ file (T43.3c): a window over the view, shown with the file and put away by its cross
        self.wide_info_window(&ctx);
        let height = wf.response.rect.height();
        if !iq_open && (height - default_h).abs() > 0.5 {
            let h = height.clamp(60.0, 400.0);
            if self.extra.wf_orient == "horizontal" {
                self.extra.waterfall_px_h = Some(h);
            } else {
                self.extra.waterfall_px = h;
            }
            // saved when the drag ends, not on every frame of it
            self.settings_editing |= ui.input(|i| i.pointer.any_down());
        }
        let narrow_line = self.narrow_exchange_line(ui.ctx().content_rect().width());
        let narrow_warning = narrow_line
            .as_ref()
            .and_then(|_| crate::cards::bar_line_warning(&self.exchange_areas()));
        let narrow_dx = self.narrow_dx_line(ui.ctx().content_rect().width());
        let mut accept_dx: Option<String> = None;
        // what the receiver is now is noted by stream time: a paragraph is dimmed by the receiver it came from (B2)
        let dim_applicable = self.dim_applicable();
        self.state
            .dim_scope
            .note(self.state.stream_time_s, dim_applicable);
        let tcx = TranscriptCtx {
            policy: &policy,
            revised: self.extra.context,
            theme: &self.theme,
            size: self.extra.text_size_pt,
            anchor_unix_s: self.utc_anchor,
            now_s: self.state.stream_time_s,
            cty: self.cty.as_ref(),
            highlights: self.state.alert.highlights(),
            dividers: &self.state.dividers,
            show_time: self.extra.paragraph_timestamps,
            sender_labels: self.extra.side_card == "qso",
            my_call: &self.extra.my_call,
            tx: &self.state.tx,
            marks: &self.state.marks,
            hide_noise: self.extra.rtty_enabled,
            dim_low_confidence: crate::transcript::dim_active(
                self.extra.dim_low_confidence,
                dim_applicable,
            ),
            dim_scope: &self.state.dim_scope,
        };
        let mut clicked_call: Option<String> = None;
        let mut goto: Option<(u32, f64)> = self.alert_goto.take();
        let side_shown = crate::cards::side_card_shown(
            ui.ctx().content_rect().width(),
            &self.extra.side_card,
            self.extra.show_qso_notes,
        );
        let mut chip_copy: Option<String> = None;
        let mut per_channel_toggle: Option<bool> = None;
        let mut clear = false;
        let mut undo = false;
        let mut mark_now = false;
        let text_empty = self.state.text_is_empty();
        let receiving = self.receiving();
        let mut mark_window = false;
        // the central panel is drawn first and the side cards after it, so that Tab reaches the transcript and its
        // buttons before the cards, as on the page (L8b). The panel gets the rectangle left of the cards; a child ui
        // takes no space from this one, so the cards keep their place.
        let rest = ui.available_rect_before_wrap();
        let central_rect = if side_shown {
            egui::Rect::from_min_max(
                rest.min,
                egui::pos2(rest.right() - self.extra.side_px, rest.bottom()),
            )
        } else {
            rest
        };
        let mut central_ui = ui.new_child(egui::UiBuilder::new().max_rect(central_rect));
        // over an IQ file the table of the signals keeps its rows and marks the track that is listened to
        let iq_table = self
            .wide
            .as_ref()
            .filter(|_| self.wide_view_shown())
            .map(|w| crate::textpanel::IqTable {
                listened_rf_hz: w.listened_rf_hz(),
            });
        egui::CentralPanel::default()
            .frame(crate::theme::central_frame(central_ui.style()))
            .show(&mut central_ui, |ui| {
                ui.horizontal(|ui| {
                    crate::theme::Theme::quiet_actions(ui);
                    if ui.button(txt().clear).clicked() {
                        clear = true;
                    }
                    if let Some((_, at)) = &self.clear_undo {
                        // the notice of the Clear: "Cleared · Undo", for ten seconds
                        let left = CLEAR_UNDO_S - at.elapsed().as_secs_f32();
                        if left > 0.0 {
                            ui.label(txt().cleared);
                            ui.label("·");
                            if ui
                                .button(txt().undo)
                                .on_hover_text(txt().undo_tip)
                                .clicked()
                            {
                                undo = true;
                            }
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_secs_f32(left));
                        }
                    }
                    // no text, nothing to copy: the button is off and says why (T59.5)
                    if ui
                        .add_enabled(!text_empty, egui::Button::new(txt().copy_all))
                        .on_hover_text(txt().copy_all_tip)
                        .on_disabled_hover_text(txt().no_text_yet)
                        .clicked()
                    {
                        let text = copy_text(
                            &self.state.channels,
                            self.utc_anchor,
                            &policy,
                            self.extra.context,
                            &self.state.marks,
                        );
                        ui.ctx().copy_text(text);
                    }
                    // the mark for a hand without the keys (T59.4): a click is Ctrl+B, a long press or the right button is the window of
                    // Ctrl+Shift+B; it works while the decoder runs, as the keys do
                    let mark = ui
                        .add_enabled(receiving, egui::Button::new(txt().mark_btn))
                        .on_hover_text(txt().mark_btn_tip)
                        .on_disabled_hover_text(txt().mark_btn_tip);
                    if mark.secondary_clicked() || mark.long_touched() {
                        mark_window = true;
                    } else if mark.clicked() {
                        mark_now = true;
                    }
                    // the switch of the cards per channel stands with the controls of the many-signals mode (RU-17)
                    if self.mode == crate::settings::ModeChoice::Multi && !self.extra.rtty_enabled {
                        let mut per = self.extra.per_channel_cards;
                        if ui
                            .checkbox(&mut per, txt().per_channel_cards)
                            .on_hover_text(txt().per_channel_cards_tip)
                            .changed()
                        {
                            per_channel_toggle = Some(per);
                        }
                    }
                    // a window too narrow for the side panel: the exchange as one line
                    if let Some(line) = &narrow_line {
                        let job = crate::cards::line_job(
                            line,
                            egui::TextStyle::Monospace.resolve(ui.style()),
                            self.theme.text,
                            self.theme.zone_warn,
                        );
                        let r = ui.label(job);
                        if let Some(tip) = &narrow_warning {
                            r.on_hover_text(tip);
                        }
                    }
                    // the DX card of the same window as one line, with the offer of a DX callsign
                    if let Some(dx) = &narrow_dx {
                        ui.label(
                            egui::RichText::new(&dx.text)
                                .monospace()
                                .color(self.theme.text),
                        );
                        if let Some(c) = &dx.suggest {
                            ui.label(crate::strings::fill(txt().card_dx_suggest, &[c]));
                            if ui.button(txt().card_dx_suggest_btn).clicked() {
                                accept_dx = Some(c.clone());
                            }
                        }
                    }
                });
                // the Learn area shows no chips: a callsign on a chip is the answer before the mask lets the learner read it (M49)
                let learn = self.extra.workspace_kind() == crate::workspace::Workspace::Learn;
                if !learn {
                    let calls_cap = crate::callpanel::calls_cap(ui.available_height());
                    let builtin_fade = ui.spacing().scroll.fade.strength;
                    crate::theme::own_fade_only(ui);
                    let calls_out = egui::ScrollArea::vertical()
                        .id_salt("calls")
                        .max_height(calls_cap)
                        .show(ui, |ui| {
                            let pcx = PanelCtx {
                                theme: &self.theme,
                                cty: self.cty.as_ref(),
                                now_s: self.state.stream_time_s,
                                my_call: &self.extra.my_call,
                                anchor_unix_s: self.utc_anchor,
                                marks_note: None,
                                fade_end_s: self.extra.chip_fade_s,
                                chips_max: self.state.calls_limit,
                            };
                            chip_copy =
                                show_calls(ui, &mut self.call_panel, &self.state.calls, &pcx);
                            // with a side panel the history of the alarms is there; without one it stays here
                            if !side_shown {
                                goto = alert_history(ui, &self.state.alert, &self.theme, true);
                            }
                        });
                    // the foot of the list of callsigns fades while there is more below, so a cut chip reads as "continues" (U16)
                    ui.spacing_mut().scroll.fade.strength = builtin_fade;
                    crate::theme::paint_scroll_fade(ui, &calls_out, self.theme.bg_panel);
                    #[cfg(test)]
                    {
                        self.layout_probe = LayoutProbe {
                            calls_h: calls_out.inner_rect.height(),
                            text_h: ui.available_height(),
                        };
                    }
                    #[cfg(not(test))]
                    let _ = calls_out;
                }
                match self.mode {
                    // the Learn area draws its own text: one row per transmission with a mask (M49)
                    ModeChoice::Single if learn => {
                        stations_out = crate::learn_ui::stations_panel(
                            ui,
                            &stations_rows,
                            stations_limits,
                            learn_channel,
                            &self.theme,
                            self.extra.learn_stations_collapsed,
                        );
                        learn_acts = crate::learn_ui::show_learn(
                            ui,
                            &mut learn_controls,
                            &mut self.state.learn,
                            &self.theme,
                            learn_channel,
                            self.extra.text_size_pt,
                            &policy,
                            &mon_ui,
                            &crate::learn_ui::LearnExtra {
                                cty: self.cty.as_ref(),
                                repeats: self.extra.learn_repeats.then_some(&self.state.repeats),
                                marks: &self.state.marks,
                            },
                        );
                    }
                    ModeChoice::Single => {
                        clicked_call = show_transcript(
                            ui,
                            &mut self.transcript,
                            &self.state.channels,
                            None,
                            &tcx,
                        );
                    }
                    ModeChoice::Multi => {
                        // the Learn area shows the "Stations" card in place of the table: the table has the text of every channel (T49.8)
                        if learn {
                            stations_out = crate::learn_ui::stations_panel(
                                ui,
                                &stations_rows,
                                stations_limits,
                                learn_channel,
                                &self.theme,
                                self.extra.learn_stations_collapsed,
                            );
                        } else {
                            egui::Panel::top("table")
                                .resizable(true)
                                .default_size(180.0)
                                .show(ui, |ui| {
                                    if let Some(id) = show_table(
                                        ui,
                                        &self.state.channels,
                                        self.state.stream_time_s,
                                        &policy,
                                        self.extra.context,
                                        &self.theme,
                                        self.extra.text_size_pt,
                                        self.multi_selected,
                                        iq_table,
                                    ) {
                                        self.multi_selected = Some(id);
                                        self.transcript_multi = TranscriptView::default();
                                        // over an IQ file the same click picks the track to listen to (T43.8)
                                        let freq = self
                                            .state
                                            .channels
                                            .iter()
                                            .find(|c| c.id == id)
                                            .map(|c| c.freq_hz);
                                        if let (Some(f), Some(w)) = (freq, self.wide.as_mut()) {
                                            w.pick_listen_at_rf(f);
                                        }
                                    }
                                });
                        }
                        if learn {
                            learn_acts = crate::learn_ui::show_learn(
                                ui,
                                &mut learn_controls,
                                &mut self.state.learn,
                                &self.theme,
                                learn_channel,
                                self.extra.text_size_pt,
                                &policy,
                                &mon_ui,
                                &crate::learn_ui::LearnExtra {
                                    cty: self.cty.as_ref(),
                                    repeats: self
                                        .extra
                                        .learn_repeats
                                        .then_some(&self.state.repeats),
                                    marks: &self.state.marks,
                                },
                            );
                        } else if self.multi_selected.is_some() {
                            clicked_call = show_transcript(
                                ui,
                                &mut self.transcript_multi,
                                &self.state.channels,
                                self.multi_selected,
                                &tcx,
                            );
                        }
                    }
                }
            });
        self.side_panel(ui);
        if learn_controls != self.learn_controls() {
            self.set_learn_controls(learn_controls);
        }
        for a in learn_acts {
            self.learn_act(a);
        }
        self.learn_stations_apply(stations_out);
        if let Some(per) = per_channel_toggle {
            self.change(crate::settings_ui::Setting::PerChannelCards(per));
        }
        if mark_window {
            let ctx = ui.ctx().clone();
            self.open_mark_window(&ctx);
        } else if mark_now {
            self.mark_bad("");
        }
        if clear {
            self.clear_text();
        }
        if undo {
            self.undo_clear_text();
        }
        if let Some(c) = accept_dx {
            self.extra.dx_call = c;
            self.sync_context();
        }
        if goto.is_some() {
            self.transcript.goto = goto;
            self.transcript_multi.goto = goto;
        }
        let clicked_call = clicked_call.or(chip_copy);
        if let Some(call) = clicked_call {
            ui.ctx().copy_text(call.clone());
            self.copied = Some((call, Instant::now()));
        }
        if self
            .copied
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > COPIED_SHOWN)
        {
            self.copied = None;
        }
        self.save_if_changed();
        if self.worker.is_some() {
            ui.ctx().request_repaint_after(REPAINT);
        }
    }
}

impl eframe::App for CwApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_while_hidden(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // the file dialog is owned by the window: modal to it, and it cannot open behind it
        if !self.wav_picker.is_open() && !self.path_picker.is_open() {
            self.dialog_parent = Some(rfd::FileDialog::new().set_parent(frame));
        }
        self.look_tick(ui.ctx());
        self.sync_watch();
        self.sync_rig(ui.ctx());
        self.sync_spots(ui.ctx());
        self.ensure_profile_note();
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        let dropped_paths = dropped.clone();
        let dropped = match crate::iq_file::pick_dropped(&dropped) {
            crate::iq_file::Dropped::Open(p) => Some(p),
            crate::iq_file::Dropped::OnlyDump(name) => {
                self.ui_error = Some(fill(txt().iq_only_dump, &[&name]));
                None
            }
            crate::iq_file::Dropped::Nothing => None,
        };
        let skipped = crate::iq_file::skipped_count(&dropped_paths);
        self.play_chosen_file(dropped);
        // one file plays at a time: the others that were dropped with it are said, not dropped in silence (T55.5)
        if skipped > 0 && self.ui_error.is_none() {
            self.ui_error = Some(fill(txt().files_extra, &[&skipped.to_string()]));
        }
        self.apply_chosen_path();
        // a file that played to its end stops the engine thread by itself
        if self.worker.as_ref().is_some_and(Worker::is_finished) {
            self.sdr_end_note();
            self.stop();
        }
        self.drain_events();
        self.alert_attention(ui.ctx());
        self.demo_tick(ui.ctx());
        self.settings_editing = false;
        let eff_before = self.effective_decoder();
        self.handle_shortcuts(ui.ctx());
        if self.window_mode == crate::compact::WindowMode::Compact {
            self.compact_ui(ui);
            self.sync_engine(eff_before);
            self.save_if_changed();
            if self.worker.is_some() {
                ui.ctx().request_repaint_after(REPAINT);
            }
            return;
        }
        self.main_layout(ui, eff_before);
    }

    fn on_exit(&mut self) {
        // joins the engine thread, so a running recording is finalised and its transcript written
        self.stop();
        if let Some(w) = self.window_now {
            match self.window_mode {
                crate::compact::WindowMode::Full if crate::settings::window_usable(w, None) => {
                    self.extra.window = Some(w)
                }
                crate::compact::WindowMode::Compact
                    if crate::settings::rect_usable(w, crate::compact::MIN_COMPACT, None) =>
                {
                    self.extra.compact_window = Some(w)
                }
                _ => {}
            }
        }
        // closed before the first step was finished: no file, so the tutorial comes back
        if self
            .tutorial
            .as_ref()
            .is_some_and(|t| t.first_run && t.finished_steps == 0)
        {
            return;
        }
        self.save_now();
    }
}

/// The name of a file without its folder (for the messages: the person knows which file it was, and the path is long).
pub(crate) fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// A note about the RTTY tuning for the status bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RttyNote {
    /// A change was rejected: a tone would leave 100-3900 Hz.
    OutOfBand,
    /// A shift preset moved the mark tone to this frequency to make both tones fit.
    Moved(f64),
    /// A CW tone typed in the field (or clicked in the waterfall) was outside 200-3500 Hz and was not taken; this tuning
    /// stays (T39.61).
    CwOutOfRange(f64),
}

/// The shortcut keys pressed in this frame with the modifiers each had when it was pressed (L8-b1): a quick Ctrl+M that ends,
/// key and Ctrl, within one frame has no modifiers left at the end of it, so the modifiers of the event are the ones to ask.
pub(crate) fn pressed_keys(ctx: &egui::Context) -> Vec<(egui::Key, egui::Modifiers)> {
    ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if crate::shortcuts::KEYS.contains(key) => Some((*key, *modifiers)),
                _ => None,
            })
            .collect()
    })
}

#[cfg(test)]
mod tests;
