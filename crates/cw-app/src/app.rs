//! The application window: device selection, start/stop, panels.

use crate::alert::{Sounder, SounderFactory};
use crate::alert_ui::alert_history;
use crate::callpanel::{show_calls, CallPanel, PanelCtx};
use crate::cards::{copied_note, Origin};
use crate::demo;
use crate::settings::{
    exe_dir, find_file, find_model, load_catalogue, settings_path, DecoderChoice, ModeChoice,
    ProfileChoice, ProfileKey, Settings,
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
use cw_engine::utc::StreamClock;
use cw_engine::wav::read_wav;
use cw_engine::{Command, ContextProfile, DecoderKind, EngineEvent, Mode, Worker};
use cw_lang::calls::CallBook;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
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
    /// The worker of a test stands for a sound card, not for a file (tests only).
    #[cfg(test)]
    pub(crate) test_live: bool,
    /// What Start hears in place of the sound card (tests only).
    #[cfg(test)]
    pub(crate) test_sound: Option<random_tests::Sound>,
    /// Every event of the engine but the status, while a test writes them down (tests only).
    #[cfg(test)]
    pub(crate) test_tape: Option<Vec<String>>,
    pub(crate) state: AppState,
    pub(crate) worker: Option<Worker>,
    pub(crate) events: Option<Receiver<EngineEvent>>,
    pub(crate) capture: Option<Capture>,
    /// The SDR that is the source of the signal now (M44).
    pub(crate) sdr: Option<crate::sdr::SdrRun>,
    /// The start of a receiver that is under way (T44.38): Stop stands in the place of Start, and nothing of it runs in the window yet.
    pub(crate) opening: Option<crate::opening::Opening>,
    /// The engine for the sound card that is being made (T44.42).
    pub(crate) making: Option<crate::making::LiveStart>,
    /// The file that is being read for the engine, with the engine that is made for it (T44.42); what runs goes on until it is there.
    pub(crate) reading: Option<crate::making::FileStart>,
    /// What the window keeps for the SDR besides the settings.
    pub(crate) sdr_ui: crate::sdr_ui::SdrUi,
    /// The band mode of the SDR (T44.11): the thread that scans the whole stream and decodes the signals.
    pub(crate) band: Option<crate::band::BandRun>,
    /// What the window keeps for the band mode.
    pub(crate) band_ui: crate::band_ui::BandUi,
    /// The SDR that listens to the whole band behind the audio of the radio (FUNC2.12).
    pub(crate) ears: crate::ears::Ears,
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
    /// The file at `settings_path` could not be read and could not be set aside: nothing is written over it until it can be.
    pub(crate) settings_held: bool,
    /// What was wrong with the settings file at the start (its path and the error), until the next Start or, while it is held, until
    /// the settings can be saved.
    pub(crate) settings_note: Option<String>,
    pub(crate) last_saved: Settings,
    /// Cached lookup of the model directory (refreshed with the device list).
    pub(crate) model: Option<PathBuf>,
    /// Whether the language model file exists (refreshed with the models).
    pub(crate) lm_available: bool,
    /// The profile settings last applied to the engine (what a change is compared with).
    pub(crate) profile_applied: ProfileKey,
    /// The profile and its warning for the current settings; read from disk (an exchange list)
    /// only when the settings change, not on every frame.
    pub(crate) profile_note: Option<(ContextProfile, Option<String>)>,
    /// Frequency last sent to a running engine.
    pub(crate) sent_freq_hz: f64,
    /// Whether the mode last sent to it has one signal (not many).
    pub(crate) sent_one_signal: bool,
    /// How far the steps of the arrow keys and of the wheel moved the tuning since then, Hz: fine tuning, not the choice of another signal.
    pub(crate) stepped_hz: f64,
    /// The recording in progress (the WAV file; the transcript goes next to it).
    pub(crate) rec_path: Option<PathBuf>,
    /// Path of the WAV file chosen in the dialog (or dropped on the window) last.
    pub(crate) wav_path: String,
    /// The path of the file that plays: `wav_path` is that of a file chosen since as well.
    pub(crate) played_path: String,
    /// The control of the file that plays: pause, jumps and the place in it (T55.6); `None` for a capture.
    pub(crate) file_ctl: Option<cw_engine::FileControl>,
    /// The file that was played last, for its bar and for Start to go on from where it stopped (T55.6, T62.2).
    pub(crate) file_resume: Option<FileResume>,
    /// Where the slider of the file bar is dragged to, seconds, until it is let go.
    pub(crate) file_scrub: Option<f64>,
    /// The room for the waterfall while it is less than the height of the setting (T67.51).
    wf_low_room: Option<f32>,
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
    /// "Replay of the DX" (FUNC5.5): the films of the contacts and their window.
    pub(crate) replay: crate::replay_ui::Replay,
    /// The panel "A place for CQ" (FUNC4.3).
    pub(crate) cq: crate::cqplace_ui::CqUi,
    /// Whether the running engine was told to read the callers (`Command::SetPileup`, FUNC3.3); false after a new worker starts.
    pub(crate) pileup_sent: bool,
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
    /// The listener for the UDP packets of N1MM (FUNC2.3); `None` while "Data from N1MM" is off or its port cannot be opened.
    pub(crate) n1mm: Option<crate::n1mm::N1mmLink>,
    /// The port the listener was started for.
    pub(crate) n1mm_for: Option<u16>,
    /// Why it could not start, and when that was.
    pub(crate) n1mm_error: Option<(crate::n1mm::StartError, Instant)>,
    /// The port as typed (copied to the settings when the editing ends).
    pub(crate) n1mm_port_edit: String,
    /// What is kept of the log of N1MM (FUNC2.4).
    pub(crate) n1mm_log: crate::n1mm::N1mmLog,
    /// The address the thread was started for (a changed address starts a new one).
    pub(crate) rig_for: Option<String>,
    /// The fields of the tab "Radio" as typed (copied to the settings when the editing ends).
    pub(crate) rig_addr_edit: String,
    /// The same for the address of `flrig`.
    pub(crate) rig_flrig_edit: String,
    /// A tuning of the radio asked for and not yet confirmed (T40.6).
    pub(crate) rig_pending: Option<crate::rig::PendingTune>,
    /// A tuning that was not confirmed: where the radio was before it, Hz, and when it was given up.
    pub(crate) rig_doubt: Option<(f64, std::time::Instant)>,
    /// The tuning of `rig_doubt` was one to a station of the queue.
    pub(crate) doubt_jump: bool,
    /// Where the dial of the radio was, the reading it last said so in, and from when the times of the readings count (T39.36, [`CwApp::dial_step`]).
    pub(crate) dial: cw_rig::DialWatch,
    pub(crate) dial_read: Option<std::time::Instant>,
    pub(crate) dial_clock: std::time::Instant,
    /// The place to call CQ the tuning of `rig_doubt` was for, Hz.
    pub(crate) doubt_place: Option<f64>,
    /// Where the radio stood before the operator sent it to a station of the queue (FUNC2.13).
    pub(crate) home: Option<crate::home::Home>,
    /// The button of the way back was clicked: the frequency it named, Hz, and when. The next frame does what the key does.
    pub(crate) home_clicked: Option<(f64, std::time::Instant)>,
    /// The radio is back and the dial of the SDR follows: then the window listens at the listening tone.
    pub(crate) relisten: bool,
    /// The last frame drew the place to come back to.
    pub(crate) home_shown: bool,
    /// The station the key `Ctrl+Enter` last went to (FUNC2.7), for the note.
    pub(crate) rig_station: Option<crate::rig::TunedStation>,
    /// What the check of that tuning said, whether it is a warning, and when (FUNC2.8).
    pub(crate) check_note: Option<(String, crate::rig::NoteTone, std::time::Instant)>,
    /// The last result of the check that was told and logged.
    pub(crate) check_told: Option<cw_lang::tunecheck::Verdict>,
    /// The next station as last drawn (epoch, channel, callsign) and since when it is that one; no time when the operator chose it.
    pub(crate) next_drawn: Option<(crate::rig::NextKey, Option<std::time::Instant>)>,
    /// A station has stood in the card of the next stations in this session: the card stays open ([`crate::next_ui::has_stations`], T67.33a).
    pub(crate) next_open: bool,
    /// The operator acted on the queue: the next change of the next station is theirs.
    pub(crate) next_by_hand: bool,
    /// The radio frequency each station of the Radar was first read on, by the epoch and the channel (FUNC2.7).
    pub(crate) rig_heard: std::collections::BTreeMap<(u32, u32), f64>,
    /// The last frame drew the queue of the Contest area: its panel or the line of the bar (FUNC2.7: the key goes only where the operator sees).
    pub(crate) queue_shown: bool,
    /// The line of the next station for this frame of the bar.
    pub(crate) bar_next: Vec<String>,
    /// The next station can be called now: the line is green.
    pub(crate) bar_next_free: bool,
    /// The station the radio is on after a tuning from the queue (FUNC2.9).
    pub(crate) on_radio: Option<crate::rig::OnRadio>,
    /// The button of the card that tunes the radio was clicked: the epoch and the channel of the station it named, and when. The next frame does what
    /// the key does.
    pub(crate) tune_clicked: Option<(u32, u32, std::time::Instant)>,
    /// The check and the station from before a tuning that waits for the radio: a failure gives them back.
    pub(crate) tune_before: (
        Option<(cw_lang::tunecheck::TuneCheck, f64)>,
        Option<crate::rig::TunedStation>,
    ),
    /// When the last tuning was asked for (FUNC2.7: not two in a second).
    pub(crate) rig_asked: Option<std::time::Instant>,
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
    pub(crate) spots_anchor: Option<StreamClock>,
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
    /// The table of the stopped band mode when it is what the last Clear took away: "Undo" gives it back, and not a text.
    pub(crate) band_cleared: Option<crate::band_ui::BandUi>,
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
    /// The decoder channel whose text the bar shows, for the exchange line beside it; written at the start of each frame of the bar.
    pub(crate) bar_channel: Option<u32>,
    /// The speed of the waterfall written on the picture for a moment after a key (T38.16): the text and the time it ends.
    pub(crate) wf_note: Option<(String, f64)>,
    /// The zoomed view of the waterfall and the gesture that changes it (FUNC8); never saved.
    pub(crate) wf_view: crate::wf_zoom::ViewState,
    /// The version of the live picture whose arrival was timed (the smooth scrolling); the texture may show a stopped one.
    pub(crate) wf_row_seen: u64,
    /// The stations of the Radar for the labels of the waterfall (M66, T66.4), from the last frame of the Radar.
    pub(crate) wf_stations: Vec<crate::waterfall_ui::WfStation>,
    /// Where the labels of the vertical view were drawn in the last frame: a click on one chooses its station.
    pub(crate) wf_label_hits: Vec<(egui::Rect, u32)>,
    /// The labels of the waterfall of the last frame for the screen reader (T66.11): pitch, full text, channel.
    pub(crate) wf_reader_labels: Vec<(f64, String, Option<u32>)>,
    /// The bottom edge of the banner that lies over the top of the picture in this frame (an alarm, an error): the vertical view begins under it
    /// (FUNC6.4).
    pub(crate) banner_bottom: Option<f32>,
    /// How tall the error banner was when it was drawn last (a long text takes two rows).
    pub(crate) error_banner_h: f32,
    /// The decoded letters of the horizontal picture as they were last worked out (FUNC6.3).
    pub(crate) letter_words: crate::wf_letters_ui::LetterWords,
    /// The lines of words of the vertical picture as they were last worked out (FUNC6.4).
    pub(crate) letter_lines: crate::wf_letters_ui::LetterLines,
    /// The steps and the previous exchanges of the exchange card are open while the Radar has stations (review T66.12; folded by default).
    pub(crate) exchange_more_open: bool,
    /// An action of the queue has just chosen a station: the next frame brings its line into view in the list of the Radar.
    pub(crate) radar_reveal: bool,
    /// The station outside the queue the Radar card shows, with the choice of the queue it was clicked under (`RadarOut::focus`).
    pub(crate) radar_focus: (Option<u32>, Option<u32>),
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
    /// The output of the beep worked and was lost: every alarm tries to open it again.
    pub(crate) sound_lost: bool,
    /// Names of the output devices for the beep.
    pub(crate) output_devices: Vec<String>,
    /// The callsign book of the alarm and the context (read with the models): that of the file, or the one joined with the callsigns of
    /// ordinary traffic where the work area uses them ([`CwApp::sync_book`]).
    pub(crate) scp_book: Option<Arc<CallBook>>,
    /// The two of them, `None` without a list.
    books: Option<[Arc<CallBook>; 2]>,
    /// What was found when the callsigns of ordinary traffic were looked for (T67.68).
    pub(crate) active_report: crate::bookinfo::ActiveReport,
    /// What was found when the callsign book was looked for (T24.6).
    pub(crate) book_report: crate::bookinfo::BookReport,
    /// UI clock, seconds (egui time), set every frame.
    pub(crate) ui_time_s: f64,
    /// When the last frame was drawn, and its `ui_time_s`: the time goes on from there while the window is hidden.
    pub(crate) ui_clock: (Instant, f64),
    /// The country file for callsign tooltips (loaded with the models).
    pub(crate) cty: Option<std::sync::Arc<cw_lang::cty::CtyTable>>,
    /// The session log of the running engine (T15.20).
    pub(crate) session: Option<crate::session::SessionLog>,
    /// "Marked" in the status bar until this instant.
    pub(crate) mark_notice: Option<(bool, Instant)>,
    /// The window for the real text of a bad place, with the text typed so far.
    pub(crate) mark_window: Option<crate::session_ui::MarkWindow>,
    /// The control that gets the keyboard focus back after a modal window closed, and the frames to wait (T61.2).
    pub(crate) focus_restore: Option<(egui::Id, u8)>,
    /// The callsign copied by a click and when (status bar, 1.5 s); an empty text says that there was none to copy.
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
    pub(crate) utc_anchor: Option<StreamClock>,
    /// Whether the receiver of the running capture is away, and since when.
    pub(crate) outage: cw_engine::utc::Outage,
    /// The steady clock of `outage`.
    pub(crate) outage_t0: Instant,
    /// How long it has been away, seconds, while the clock above does not know it yet ([`CwApp::ages`]).
    pub(crate) away_s: f64,
    /// Tab shown in the settings window.
    pub(crate) settings_tab: crate::settings_ui::SettingsTab,
    /// A change needs `SetMode` sent to the running engine.
    pub(crate) pending_mode_send: bool,
    /// True while a numeric field of the settings is dragged (nothing is saved meanwhile).
    pub(crate) settings_editing: bool,
    /// Name of the running input for the status bar.
    pub(crate) input_name: String, // (empty for the Demo of the SDR: `sdr_ui::shown_name`)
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
    /// `--film`: the window of the films opens two seconds of stream before the shot (FUNC5.5); false when done.
    film: bool,
    /// `--magnify`: "Magic selection" opens and confirms three seconds of stream before the shot (T50.7); false when done.
    magnify: bool,
}

/// The key that tunes the radio to the next station.
const TUNE_NEXT_KEY: (egui::Key, egui::Modifiers) = (egui::Key::Enter, egui::Modifiers::COMMAND);
/// The key that takes the radio back.
const TUNE_BACK_KEY: (egui::Key, egui::Modifiers) = (egui::Key::R, egui::Modifiers::COMMAND);

impl CwApp {
    /// Creates the app with the stored settings and reads the device list.
    pub fn new() -> Self {
        Self::open(settings_path())
    }

    /// [`CwApp::new`] with the settings file at `path`.
    pub(crate) fn open(path: PathBuf) -> Self {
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
            let kept = crate::settings::set_aside(&path);
            app.settings_held = !kept;
            app.settings_note = Some(format!("{}: {e}", path.display()));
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
            opening: None,
            making: None,
            reading: None,
            sdr_ui: crate::sdr_ui::SdrUi::default(),
            band: None,
            band_ui: crate::band_ui::BandUi::default(),
            ears: crate::ears::Ears::default(),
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
            n1mm: None,
            n1mm_for: None,
            n1mm_error: None,
            n1mm_port_edit: settings.n1mm_port.to_string(),
            n1mm_log: crate::n1mm::N1mmLog::default(),
            rig_for: None,
            rig_addr_edit: settings.rig_addr.clone(),
            rig_flrig_edit: settings.rig_flrig_addr.clone(),
            rig_pending: None,
            rig_doubt: None,
            doubt_jump: false,
            dial: cw_rig::DialWatch::default(),
            dial_read: None,
            dial_clock: Instant::now(),
            doubt_place: None,
            home: None,
            home_clicked: None,
            home_shown: false,
            cq: crate::cqplace_ui::CqUi::default(),
            relisten: false,
            rig_asked: None,
            rig_station: None,
            check_note: None,
            check_told: None,
            next_drawn: None,
            next_open: false,
            next_by_hand: false,
            rig_heard: std::collections::BTreeMap::new(),
            queue_shown: false,
            bar_next: Vec::new(),
            bar_next_free: false,
            on_radio: None,
            tune_clicked: None,
            tune_before: (None, None),
            #[cfg(test)]
            test_live: false,
            #[cfg(test)]
            test_sound: None,
            #[cfg(test)]
            test_tape: None,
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
            band_cleared: None,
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
            settings_held: false,
            settings_note: None,
            last_saved: settings,
            model: None,
            lm_available: false,
            profile_applied: profile_key,
            profile_note: None,
            sent_freq_hz: 600.0,
            sent_one_signal: true,
            stepped_hz: 0.0,
            rec_path: None,
            wav_path: String::new(),
            played_path: String::new(),
            file_ctl: None,
            file_resume: None,
            file_scrub: None,
            wf_low_room: None,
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
            pileup_sent: false,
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
            bar_channel: None,
            wf_note: None,
            wf_view: Default::default(),
            wf_row_seen: 0,
            wf_stations: Vec::new(),
            wf_label_hits: Vec::new(),
            wf_reader_labels: Vec::new(),
            banner_bottom: None,
            error_banner_h: 0.0,
            letter_words: crate::wf_letters_ui::LetterWords::default(),
            letter_lines: crate::wf_letters_ui::LetterLines::default(),
            exchange_more_open: false,
            radar_reveal: false,
            radar_focus: (None, None),
            advanced_open: false,
            call_panel: CallPanel::default(),
            window_mode: crate::compact::WindowMode::Full,
            menu_freq: None,
            sounder: None,
            sound_factory: crate::alert::open_beeper,
            sound_error: None,
            sound_lost: false,
            output_devices: Vec::new(),
            scp_book: None,
            books: None,
            active_report: crate::bookinfo::ActiveReport::Missing,
            book_report: crate::bookinfo::BookReport::Unknown,
            ui_time_s: 0.0,
            ui_clock: (Instant::now(), 0.0),
            cty: None,
            session: None,
            mark_notice: None,
            mark_window: None,
            replay: crate::replay_ui::Replay::default(),
            focus_restore: None,
            copied: None,
            rtty_note: None,
            transcript: TranscriptView::default(),
            transcript_multi: TranscriptView::default(),
            #[cfg(test)]
            layout_probe: LayoutProbe::default(),
            multi_selected: None,
            utc_anchor: None,
            outage: cw_engine::utc::Outage::default(),
            outage_t0: Instant::now(),
            away_s: 0.0,
            settings_tab: crate::settings_ui::SettingsTab::Audio,
            pending_mode_send: false,
            settings_editing: false,
            input_name: String::new(),
        };
        app.note_sent_mode();
        app.refresh_models();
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
        // fields given on the command line (for the screenshots); the scene's own choices below come after them
        if let Some(json) = &args.settings_json {
            let mut value = serde_json::to_value(&settings).map_err(|e| e.to_string())?;
            let given: serde_json::Value =
                serde_json::from_str(json).map_err(|e| format!("--settings-json: {e}"))?;
            if let (Some(all), Some(some)) = (value.as_object_mut(), given.as_object()) {
                all.extend(some.clone());
            }
            settings = serde_json::from_value::<Settings>(value)
                .map_err(|e| format!("--settings-json: {e}"))?
                .sanitized();
        }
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
        settings.dx_listen = args.dx_listen;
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
        if let Some(addr) = &args.rig {
            // `n1mm:PORT` listens to the packets of N1MM instead
            if let Some(port) = addr.strip_prefix("n1mm:").and_then(|p| p.parse().ok()) {
                app.extra.rig_source = "n1mm".into();
                app.extra.n1mm_enabled = true;
                app.extra.n1mm_port = port;
                app.n1mm_port_edit = port.to_string();
            } else {
                app.extra.rig_source = "rigctld".into();
                app.extra.rig_addr = addr.clone();
            }
            app.extra.rig_tune = true;
        }
        app.wf_view.zoom = args
            .wf_view
            .map(|(lo, hi)| cw_engine::zoom::View::new(lo, hi));
        app.wf_view.followed_hz = app.freq_hz; // (the tone at the start is no tuning)
        if let Some(file) = &args.ears {
            app.extra.sdr.ears = true;
            app.ears.file = Some(file.clone());
        }
        let speed = if args.shot.is_some() && args.ears.is_none() {
            demo::SHOT_SPEED
        } else {
            1.0
        };
        if let (Some(secs), Some(shot)) = (args.demo_seconds, &args.shot) {
            // a scene in real time must not end before the shot: the SDR behind it ends with it
            if args.ears.is_none() {
                samples.truncate((secs * f64::from(rate)) as usize);
            }
            app.demo = Some(DemoRun {
                seconds: secs,
                shot: shot.clone(),
                started: Instant::now(),
                captured: Default::default(),
                requested: false,
                try_tone: args.try_tone,
                learn_acts,
                magnify: args.magnify,
                film: args.film,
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
        app.cq.open = args.cq_place;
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
            app.wait_for_start();
            // a zoomed view of the band is given in the radio's Hz
            let dial = app.extra.sdr.dial_hz;
            app.band_ui.wf.zoom = args.wf_view.map(|(lo, hi)| cw_engine::zoom::View {
                lo: lo - dial,
                hi: hi - dial,
            });
            app.band_ui.view_center = Some(dial);
            return match app.ui_error.take() {
                Some(e) => Err(e),
                None => Ok(app),
            };
        }
        if args.sdr {
            app.extra.sdr.use_sdr = true;
            app.start_sdr();
            app.wait_for_start();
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
        app.pileup_sent = false;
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
        let film = |r: &&mut DemoRun| r.film && stream_s >= r.seconds - 2.0;
        if let Some(r) = self.demo.as_mut().filter(film) {
            r.film = false;
            self.open_replay(ctx, None);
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
        let mut wall = run.started.elapsed().as_secs_f64();
        if self.ears.file.is_some() {
            // the scene runs in real time beside the recording of the band
            wall /= demo::SHOT_SPEED;
        }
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

    /// Whether the RTTY receiver is what decodes: the band mode of the SDR has its own decoders, whatever is chosen for one signal (T67.19).
    pub(crate) fn rtty_receives(&self) -> bool {
        self.extra.rtty_enabled && self.band.is_none()
    }

    /// Emission of the receiver that runs or that Start will open, for selecting contests and their rules.
    pub(crate) fn contest_uses_rtty(&self) -> bool {
        if self.band.is_some() {
            self.band_ui.rtty
        } else if self.band_is_meant() {
            self.extra.sdr.band_rtty
        } else {
            self.rtty_receives()
        }
    }

    /// Whether every signal is decoded: the mode "All" of the window, or the band mode of the SDR (T67.19).
    pub(crate) fn every_signal(&self) -> bool {
        self.band.is_some() || (self.mode == ModeChoice::Multi && !self.extra.rtty_enabled)
    }

    /// The warning of the status bar about the many-signals mode, if one applies.
    pub(crate) fn rule_warning(&self) -> Option<&'static str> {
        if self.extra.profile != ProfileChoice::Contest || self.contest_uses_rtty() {
            return None;
        }
        let e = self.contest_entry()?;
        crate::rules::multi_mode_warning(e.decoder_rule, self.every_signal())
    }

    /// Whether the chosen contest forbids decoders (Contest profile, CW receiver): the status bar says it whatever the mode.
    pub(crate) fn decoder_forbidden(&self) -> bool {
        self.extra.profile == ProfileChoice::Contest
            && !self.contest_uses_rtty()
            && self
                .contest_entry()
                .is_some_and(|e| e.decoder_rule == cw_lang::contest::DecoderRule::Forbidden)
    }

    /// Tells a running engine about a changed profile: only when the profile settings really
    /// differ from what it has (every send rebuilds its scorers).
    pub(crate) fn sync_context(&mut self) {
        self.sync_book();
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
        // what the engine runs now decides: the RTTY receiver has a context of its own (T52.4, T69.2)
        let cfg = self.current_settings().receiver_context(
            self.rtty_sent.is_some(),
            self.exe_dir.as_deref(),
            &self.cwd,
        );
        self.send(Command::SetContext(cfg));
        self.sync_rolling_state();
    }

    /// The reason "revise as it goes" is not in force, or `None` when it is (T48.5). The reasons, in the order they are told: an IQ
    /// file is being decoded (the file has no revising on the way), the receiver is RTTY or the band mode runs (T67.19: no other area and no
    /// switch would help; the band corrects a transmission after its end), the area is a contest or DX one, the person switched the context
    /// off, the context is on but cannot work (not the neural decoder, no language model file). The switch of the Context tab is greyed out
    /// with the text of the reason under it; the page says the same.
    pub(crate) fn rolling_off_reason(&self) -> Option<&'static str> {
        let neural = self.neural_shown();
        if self.wide_view_shown() {
            Some(txt().context_rolling_iq)
        } else if self.rtty_receives() {
            Some(txt().second_opinion_cw)
        } else if self.band.is_some() {
            Some(txt().context_rolling_band)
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

    /// The reason the second opinion is not in force, or `None` when it can work (T67.7). It works in every area, with and without
    /// "revise as it goes", and for an IQ file too. The reasons, in the order they are told: the receiver is RTTY or the classic decoder (switching
    /// the context on would not help), the person switched the context off, the context is on but has no language model file. The band mode
    /// has its own decoder, the neural one, whatever is chosen for the single signal.
    pub(crate) fn second_off_reason(&self) -> Option<&'static str> {
        if self.rtty_receives() || !self.neural_shown() {
            Some(txt().second_opinion_cw)
        } else if !self.extra.context {
            Some(txt().context_rolling_needs_context)
        } else if !self.lm_available {
            Some(txt().context_rolling_inactive)
        } else {
            None
        }
    }

    /// The reason "wait longer, correct better" (T74.1b) is not in force, or `None` when it can work: that of "revise as it goes", every signal is
    /// decoded, or one of the two switches that it needs is off. The Learn area is not the Ragchew area here. The page says the same.
    pub(crate) fn later_sound_off_reason(&self) -> Option<&'static str> {
        self.rolling_off_reason().or_else(|| {
            if self.extra.workspace_kind() != crate::workspace::Workspace::Ragchew {
                // (the Learn area has the same profile)
                Some(txt().context_rolling_general_only)
            } else if self.every_signal() {
                Some(txt().later_sound_single)
            } else if !(self.extra.context_rolling && self.extra.second_opinion) {
                Some(txt().later_sound_needs)
            } else {
                None
            }
        })
    }

    /// Whether the band mode runs, or is what Start would run: the Context tab then speaks of it (T67.33b).
    pub(crate) fn band_is_meant(&self) -> bool {
        let nothing = self.worker.is_none() && self.sdr.is_none() && !self.wide_view_shown();
        self.band.is_some()
            || self.band_opens()
            || (nothing && crate::sdr_ui::band_wanted(&self.extra.sdr))
    }

    /// Whether the band mode runs without the second opinion that the settings now ask for, or with one they no longer do: its decoders
    /// keep what they were started with (T67.7).
    pub(crate) fn band_second_is_old(&self) -> bool {
        let now = || {
            let c = self
                .extra
                .context_config_band(self.exe_dir.as_deref(), &self.cwd);
            c.is_some()
        };
        self.band.is_some() && !self.band_ui.rtty && self.band_ui.second != now()
    }

    /// Whether the switch is on and in force now, with or without a running engine: the weight of the language model is then fixed
    /// (T48.10) and the Context tab says which files of the configuration are missing.
    pub(crate) fn rolling_wanted_now(&self) -> bool {
        self.extra.context_rolling && self.rolling_off_reason().is_none()
    }

    /// The language model weight and the bonus for a known callsign that are in force, and whether they are fixed: with "revise as
    /// it goes" in force and its language model there they are the ones of `cw_engine::rolling_context`, not of the settings. The
    /// Context tab shows them and greys both fields out.
    pub(crate) fn context_weights(&self) -> (f32, f32, bool) {
        let setup = || self.extra.rolling_setup(self.exe_dir.as_deref(), &self.cwd);
        if self.rolling_wanted_now() && setup() != crate::settings::RollingSetup::NoModel {
            let (weight, bonus) = (cw_engine::ROLLING_LM_WEIGHT, cw_engine::ROLLING_CALL_BONUS);
            (weight, bonus, true)
        } else {
            (self.extra.lm_weight, self.extra.call_bonus, false)
        }
    }

    /// Whether the running engine session revises as it goes: the switch is on and in force, and an engine is running (the
    /// context of RTTY only corrects after a transmission). What the engine was given is the same condition, so the screen dims exactly the text it will settle.
    pub(crate) fn rolling_in_force(&self) -> bool {
        self.worker.is_some() && self.rolling_wanted_now()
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
        let same = |s: &Settings| (s.profile, s.waits_for_later_sound());
        let (profile, waits) = same(&self.extra);
        self.extra.switch_workspace(to);
        self.sync_context();
        // (a changed profile was sent just now; between Ragchew and Learn it is the same one)
        let other_wait = same(&self.extra) == (profile, !waits);
        if (self.extra.context != context_before || other_wait) && self.worker.is_some() {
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
            .configure(&call, near, partial, self.scp_book.as_deref());
        self.alert_builds += 1;
        self.watch_applied = self.extra.watch_effective();
        self.quiet_applied = self.extra.watch_quiet();
        self.state.alert.set_quiet(&self.quiet_applied);
        self.watch_invalid = self
            .state
            .alert
            .configure_watch(&self.watch_applied, self.scp_book.as_deref());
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

    /// What was cleared or picked in the session before is not of the one that starts: its channels have the same numbers.
    pub(crate) fn forget_session_before(&mut self) {
        self.clear_undo = None;
        self.multi_selected = None;
    }

    /// Whether the signal picked in the multi-signal table still has its row and its text.
    pub(crate) fn picked_signal_is_there(&self) -> bool {
        let picked = self.multi_selected;
        self.state.channels.iter().any(|c| Some(c.id) == picked)
    }

    /// Clears the text, the chips and the cards; "Undo" takes it back for [`CLEAR_UNDO_S`] seconds.
    pub(crate) fn clear_text(&mut self) {
        // the table of a stopped band mode is the text on the screen (T67.50a)
        if self.band_shown() && self.band_ui.stopped {
            let next = self.band_ui.next();
            self.band_cleared = Some(std::mem::replace(&mut self.band_ui, next));
            self.clear_undo = Some((self.state.snapshot_text(), Instant::now()));
            return;
        }
        // a clear of an empty text must not replace the snapshot of the clear before it (T51.1), nor move its ten seconds
        if self.state.text_is_empty()
            && self
                .clear_undo
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed().as_secs_f32() <= CLEAR_UNDO_S)
        {
            return;
        }
        self.band_cleared = None;
        let snap = self.state.snapshot_text();
        self.state.clear_text();
        // the zone check of the running engine forgets its CQ station too (L8-a15)
        self.send(Command::ForgetZoneStations);
        self.clear_undo = Some((snap, Instant::now()));
    }

    /// Another mode was chosen: the last table of the band mode makes room for its view, as after a Clear.
    pub(crate) fn leave_stopped_band(&mut self) {
        if self.band_shown() && self.band_ui.stopped {
            self.clear_text();
        }
    }

    /// Forgets a Clear that cannot be taken back any more: the playback began anew since, or the time of the picture of the band is over, which is large.
    pub(crate) fn drop_old_undo(&mut self) {
        let over = |c: &(_, Instant)| c.1.elapsed().as_secs_f32() > CLEAR_UNDO_S;
        if self.clear_undo.as_ref().is_none_or(over) {
            self.band_cleared = None;
        }
        let state = &self.state;
        self.clear_undo
            .take_if(|(snap, _)| !state.can_restore(snap));
    }

    /// Takes back the last [`CwApp::clear_text`] when its time has not run out.
    pub(crate) fn undo_clear_text(&mut self) {
        self.drop_old_undo();
        if let Some((snap, at)) = self.clear_undo.take() {
            let table = self.band_cleared.take();
            if at.elapsed().as_secs_f32() > CLEAR_UNDO_S {
                return;
            }
            if let Some(table) = table {
                self.band_ui = table;
            } else {
                self.state.restore_text(snap);
            }
        }
    }

    /// Per-frame look: palette, text-size shortcuts and the window rectangle.
    pub(crate) fn look_tick(&mut self, ctx: &egui::Context) {
        self.drop_old_undo();
        crate::shortcuts::no_key_quits(ctx);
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
        self.ui_clock = (Instant::now(), self.ui_time_s);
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
        self.settings_open
            || self.tutorial.is_some()
            || self.mark_window.is_some()
            || self.replay.is_open()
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
            && !self.replay.is_open()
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
        self.back_follows();
        // a text field being edited keeps the keys; a button or a group of buttons that has the focus does not (L8-e1)
        let editing = ctx.text_edit_focused();
        // a button of a group of buttons has the focus: the arrows choose inside the group, they do not tune
        let drawn = crate::group::Groups::begin_frame(ctx);
        let in_group = crate::group::Groups::arrow_has_focus(ctx, &drawn);
        // Esc on a group button gives the focus back, so that the arrows tune again (no window open)
        if in_group
            && !self.settings_open
            && self.mark_window.is_none()
            && !self.replay.is_open()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            if let Some(f) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(f));
            }
        }
        // one Esc does one thing (T49.19, as on the page): the banner that is seen first (an alarm stands before the errors), then the question of the quiz,
        // then the loop
        let modal = self.modal_open();
        let mut esc = !editing && !modal && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        // Esc puts the error banner away when no other window is open and no text field is edited (T39.44)
        let alarm = self.state.alert.banner_at(self.ui_time_s).is_some();
        if esc && (alarm || !self.visible_errors().is_empty()) {
            if alarm {
                self.state.alert.dismiss_banner();
            } else {
                self.close_error_banner();
            }
            let is_esc = |e: &egui::Event| matches!(e, egui::Event::Key { key, .. } if *key == egui::Key::Escape);
            ctx.input_mut(|i| i.events.retain(|e| !is_esc(e)));
            esc = false;
        }
        let learn_esc = esc && self.extra.workspace_kind() == crate::workspace::Workspace::Learn;
        // what else this Esc is for: a stopped waterfall goes live with the last of its uses (FUNC8.5)
        let esc_taken = self.settings_open
            || self.magnify.open
            || self.wf_panel_focus_in
            || in_group
            || egui::Popup::is_any_open(ctx)
            || (learn_esc
                && (self.state.quiz.visible().is_some()
                    || self.monitor.as_ref().is_some_and(|m| m.view().looping)));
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
        // what the last frame drew (the frame that follows says it anew)
        let queue_shown = std::mem::take(&mut self.queue_shown)
            && crate::run::radar_area(self.extra.workspace_kind());
        // (the band mode and an open IQ file have a picture of their own: the keys must not change a view that nobody sees)
        let wf_drawn = std::mem::take(&mut self.wf_view.on_screen) && self.wf_speed_key_applies();
        let band_drawn =
            std::mem::take(&mut self.band_ui.wf.on_screen) && self.wf_speed_key_applies();
        for (drawn, wf) in [
            (wf_drawn, &mut self.wf_view),
            (band_drawn, &mut self.band_ui.wf),
        ] {
            if !drawn {
                wf.follower.let_go();
            }
        }
        // the button of the card is the key, not a second way to the radio (FUNC2.9)
        let tune_due = self.take_tune_click();
        if tune_due && !pressed.contains(&TUNE_NEXT_KEY) {
            // before the keys of this frame: `N` would choose another station than the button named
            pressed.insert(0, TUNE_NEXT_KEY);
        }
        let home_shown = std::mem::take(&mut self.home_shown)
            && crate::run::radar_area(self.extra.workspace_kind());
        // the panel of the places to call CQ shows the way back in every area
        let cq_drawn = std::mem::take(&mut self.cq.drawn);
        // that panel stands over the card of the next stations: no key of a card that is not seen moves the radio or puts a station away; a
        // button of the card that could be clicked was seen
        let home_due = self.take_home_click();
        let queue_shown = queue_shown && (!cq_drawn || tune_due);
        let home_shown =
            std::mem::take(&mut self.cq.back_shown) || (home_shown && (!cq_drawn || home_due));
        if home_due && !pressed.contains(&TUNE_BACK_KEY) {
            pressed.insert(0, TUNE_BACK_KEY);
        }
        // a button that has the focus takes Enter whatever the modifiers, a held key too: Ctrl+Enter does one thing
        if !modal && !editing {
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers: m, .. }
                        if m.command && !m.shift && !m.alt)
                });
            });
        }
        // the keys of that panel (FUNC4.3); "Magic selection" has the same ones and goes first
        let mut place = self.cq_click_due();
        if cq_drawn && !modal && !editing && !self.magnify.open {
            place |= self.cq_keys(ctx, esc);
        }
        if place && !modal {
            self.rig_tune_place(cq_drawn);
        }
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
        // (the panel of the places to call CQ takes its Esc out of the input)
        if esc && !esc_taken && wf_drawn && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.back_live();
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
            // (a group takes the arrows alone: with Ctrl they are the keys of the waterfall)
            let action = action_for(key, mods, editing || (in_group && arrow && !mods.command));
            // T61.1: under a modal window the keys of the page do nothing (the arrows only move the focus inside the window)
            if modal && !action.as_ref().is_some_and(|a| self.modal_allows(a)) {
                continue;
            }
            match action {
                Some(Action::WfPause) if wf_drawn => self.back_toggle(),
                Some(Action::WfStep(by)) if wf_drawn => self.back_key(ctx, i64::from(by)),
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
                // an IQ file works in the "All" mode only (T43.3c), and the band mode of the SDR decodes every signal (T67.19)
                Some(Action::ToggleMode) if !self.mode_is_fixed() => self.toggle_one_many(),
                Some(Action::ToggleRtty) if !self.mode_is_fixed() => self.toggle_rtty(),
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
                Some(Action::CqPlace)
                    if self.window_mode != crate::compact::WindowMode::Compact =>
                {
                    self.cq_toggle();
                }
                Some(Action::Replay) => self.open_replay(ctx, None),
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
                // the queue "Next Best Station" of the Contest area only (T50.4; the DX area has no Radar card since 2026-12-21); elsewhere the
                // keys do nothing
                Some(Action::Sap(kind))
                    if crate::run::radar_area(self.extra.workspace_kind())
                        && self.state.radar_on
                        && !cq_drawn
                        // no panel of the cards (a narrow window), no queue on the screen: the keys do nothing (T57.4)
                        && ctx.content_rect().width() >= crate::cards::SIDE_MIN_WINDOW =>
                {
                    let epoch = self.state.sap.queue().view().epoch;
                    self.sap_act(kind, None, epoch);
                }
                // the radio goes to the station the queue names as the next one (FUNC2.7), where the last frame showed it
                Some(Action::TuneNext) => self.rig_tune_next(queue_shown),
                // and back to where it stood before (FUNC2.13)
                Some(Action::TuneBack) => self.rig_tune_back(home_shown, queue_shown),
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
                // the zoomed view of the waterfall (FUNC8)
                Some(Action::WfZoom(d)) if band_drawn => self.band_ui.band_zoom_step(d),
                Some(Action::WfMove(d)) if band_drawn => self.band_ui.band_move_step(d),
                Some(Action::WfBack) if band_drawn => self.band_ui.wf.zoom = None,
                Some(Action::WfZoom(d)) if wf_drawn => self.zoom_step(d),
                Some(Action::WfMove(d)) if wf_drawn => self.move_step(d),
                Some(Action::WfBack) if wf_drawn => self.wf_view.zoom = None,
                // PgUp/PgDn move the dial of a received SDR (not the tone): the keys of the wide-band view keep them there
                Some(Action::SdrDial(k)) if self.sdr.is_some() && !self.wide_view_shown() => {
                    self.sdr_set_dial(self.extra.sdr.dial_hz + k * 1000.0);
                }
                Some(Action::FreqSteps(n))
                    if self.mode == ModeChoice::Single && self.band.is_none() =>
                {
                    let d = n * self.extra.tune_step_hz;
                    if self.extra.rtty_enabled {
                        self.set_rtty_center(self.extra.rtty.center_hz + d);
                    } else {
                        self.step_freq_to(freq_after(self.freq_hz, d));
                    }
                }
                _ => {}
            }
        }
    }

    /// Ctrl+Shift+C (T39.45): the newest callsign goes to the clipboard and the status bar says so, as a click on a chip does. In a
    /// contest the station of the exchange card counts first.
    pub(crate) fn copy_newest_call(&mut self, ctx: &egui::Context) {
        let (contest_call, origin) = match self.extra.workspace_kind() {
            // the band mode has no card
            crate::workspace::Workspace::Contest if !self.band_shown() => self.caller_on_card(),
            _ => (None, Origin::Read),
        };
        let call = match self.band_shown() {
            true => self.band_newest_call(),
            false => crate::callpanel::newest_callable(
                &self.state.calls,
                contest_call.as_deref(),
                &self.extra.my_call,
            ),
        };
        // an idle window draws nothing by itself: the words go away on time all the same
        ctx.request_repaint_after(COPIED_SHOWN + Duration::from_millis(50));
        if call.is_none() {
            self.copied = Some((String::new(), Instant::now()));
        }
        if let Some(call) = call {
            ctx.copy_text(call.clone());
            // the list has only what the second opinion has judged (T67.16)
            let origin = match contest_call.as_ref() == Some(&call) {
                true => origin,
                false => Origin::Read,
            };
            self.copied = Some((copied_note(&call, &origin), Instant::now()));
        }
    }

    /// Takes the words about the copied callsign off the status bar when their time is over.
    pub(crate) fn end_copied_note(&mut self) {
        let old = |(_, t): &(String, Instant)| t.elapsed() > COPIED_SHOWN;
        if self.copied.as_ref().is_some_and(old) {
            self.copied = None;
        }
    }

    /// Switches between one signal and every signal: the one function behind the top bar, the
    /// shortcut and the settings window (T24.3). The engine is told in the same frame
    /// (`pending_mode_send`) and the mode is saved with the other settings.
    pub(crate) fn set_mode(&mut self, mode: ModeChoice) {
        // a note about the tuning of the receiver that was left does not belong to the new one
        self.rtty_note = None;
        self.leave_stopped_band();
        self.extra.rtty_enabled = false;
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.leave_the_text();
        self.pending_mode_send = true;
    }

    /// The text of earlier signals does not belong to the other view, and the text of the other view begins at its newest row, wherever it was read last.
    pub(crate) fn leave_the_text(&mut self) {
        self.state.channels.retain(|c| !c.closed);
        self.transcript.jump = true;
    }

    /// Whether the mode is "All" whatever is chosen: an open IQ file and the band mode of the SDR. The buttons One and RTTY and their keys
    /// wait until it is over.
    pub(crate) fn mode_is_fixed(&self) -> bool {
        self.wide_view_shown() || self.band.is_some() || self.band_opens()
    }

    /// Whether the last table of the stopped band mode is shown and Start would open the band again: the buttons All and RTTY of the bar,
    /// and Ctrl+Y, then choose what that Start reads; the table stays (T44.36).
    pub(crate) fn band_is_next(&self) -> bool {
        self.band_shown() && !self.mode_is_fixed() && self.band_is_meant()
    }

    /// One signal or every signal (Ctrl+M and the bar): the Assisted mode of the contest is not
    /// passed on the way to RTTY. From RTTY it goes back to one signal. Nothing over the last table of a band that Start would open again.
    pub(crate) fn toggle_one_many(&mut self) {
        if self.band_is_next() {
            return;
        }
        // (over the last table of the band mode the bar says "All", whatever was chosen for one signal)
        if self.band_shown() || self.extra.rtty_enabled || self.mode != ModeChoice::Single {
            self.set_mode(ModeChoice::Single);
        } else {
            self.set_mode(ModeChoice::Multi);
        }
    }

    /// The operator says what "Band" is to read, CW or RTTY, also when that is what it reads already: the note that "Also decode RTTY" is gone
    /// has then done its work.
    pub(crate) fn choose_band_emission(&mut self, rtty: bool) {
        self.extra.sdr.band_rtty = rtty;
        self.extra.sdr.had_both = false;
    }

    /// CW or RTTY (Ctrl+Y): RTTY off goes back to one signal. Over the last table of a band that Start would open again it turns round
    /// what that Start reads.
    pub(crate) fn toggle_rtty(&mut self) {
        if self.band_is_next() {
            self.choose_band_emission(!self.extra.sdr.band_rtty);
            return;
        }
        if self.extra.rtty_enabled && !self.band_shown() {
            self.set_mode(ModeChoice::Single);
        } else {
            self.leave_stopped_band();
            self.set_rtty(true);
        }
    }

    /// Switches the fixed RTTY receiver on or off (T36.12). RTTY is a one-signal view; the engine
    /// is rebuilt by `sync_engine` because the effective decoder changes.
    pub(crate) fn set_rtty(&mut self, on: bool) {
        if self.extra.rtty_enabled == on {
            return;
        }
        self.leave_stopped_band();
        self.rtty_note = None;
        if on {
            // the engine is told as well: without RTTY it goes on with the mode it had last
            self.pending_mode_send |= self.mode == ModeChoice::Multi;
            self.mode = ModeChoice::Single;
        }
        self.extra.rtty_enabled = on;
        self.leave_the_text();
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

    /// Remembers the mode and the tuning of the window as the ones the engine has.
    pub(crate) fn note_sent_mode(&mut self) {
        self.sent_freq_hz = self.freq_hz;
        self.stepped_hz = 0.0;
        let one = self.mode != ModeChoice::Multi;
        if one && !self.sent_one_signal {
            self.state.exch.pick_signal();
        }
        self.sent_one_signal = one;
    }

    /// Tunes the one signal to `hz` by a step of the arrow keys or of the wheel.
    pub(crate) fn step_freq_to(&mut self, hz: f64) {
        self.stepped_hz += hz - self.freq_hz;
        self.freq_hz = hz;
        self.clear_cw_note();
        self.pending_mode_send = true;
    }

    /// The whole spectrum moved by `delta_hz` (the radio or the dial of the receiver was tuned): the engine, the cards of the channels that closed
    /// and the tuning of the window move with it (`Command::ShiftTracks`), nothing is closed.
    pub(crate) fn shift_spectrum(&mut self, delta_hz: f64) {
        if self.worker.is_some() {
            self.send(Command::ShiftTracks(delta_hz));
        }
        self.state.shift_freqs(delta_hz);
        // the engine moves the frequency of its mode as well: the window follows without sending the mode again
        self.freq_hz += delta_hz;
        self.sent_freq_hz += delta_hz;
    }

    /// Tells the cards that the window was tuned to `hz` by `moved_hz`, `stepped_hz` of it with steps of the keys or of the wheel.
    pub(crate) fn tune_cards(&mut self, hz: f64, moved_hz: f64, stepped_hz: f64) {
        // the receive frequency moved: the automaton's cards are empty (CRB2-1, as the page's retune on a new frequency)
        if moved_hz.abs() > f64::EPSILON {
            self.state.retune();
            // the callsign at the tone of the one signal goes, unless the operator only fine-tuned it (T39.36), and so does the exchange card of a station that
            // is out of reach now (T67.33c)
            if self.sent_one_signal {
                // the capture range is one of the CW receiver
                let cw = self.effective_rtty().is_none();
                let follows_hz = if cw { self.extra.capture_hz } else { 0.0 };
                self.state.exch.tune_to(hz, follows_hz);
                self.state.exch.tune_signal(moved_hz, stepped_hz);
            }
        }
    }

    /// Tells a running engine what the bars changed: the mode or tuning, and the decoder.
    pub(crate) fn sync_engine(&mut self, eff_before: DecoderKind) {
        if !self.freq_editing && !self.settings_editing {
            self.rtty_applied = self.extra.rtty.clone();
        }
        if self.worker.is_none() {
            self.pending_mode_send = false;
            self.stepped_hz = 0.0;
            return;
        }
        if self.pending_mode_send {
            self.pending_mode_send = false;
            self.tune_cards(
                self.freq_hz,
                self.freq_hz - self.sent_freq_hz,
                self.stepped_hz,
            );
            self.note_sent_mode();
            self.send(Command::SetMode(self.engine_mode()));
        }
        // the engine is rebuilt only when the effective decoder really changes
        let eff_after = self.effective_decoder();
        if eff_after != eff_before {
            self.state.last_error = None;
            self.state.decoder_failed = None;
            self.send(Command::SetDecoder(eff_after));
        }
        // the key-down stretches for the bar of the Learn area (T49.6), only while that bar is in view, and for the DX card, which tells by them whether the
        // station is through with sending (T67.46d)
        let key_runs = match self.extra.workspace_kind() {
            crate::workspace::Workspace::Dx => true,
            crate::workspace::Workspace::Learn => {
                self.extra.learn_keybar
                    || self.extra.learn_auto
                    || self.extra.learn_hand
                    || self.extra.learn_farns > 1.001
            }
            _ => false,
        };
        // (only Learn draws the bar)
        self.state.keybar_on = self.extra.workspace_kind() == crate::workspace::Workspace::Learn;
        if key_runs != self.keyruns_sent {
            self.keyruns_sent = key_runs;
            self.send(Command::SetKeyRuns(key_runs));
        }
        // the callers of the DX station (FUNC3.3); the worker itself reads them only next to one CW station with the neural decoder
        let pileup = self.pileup_wanted();
        if pileup != self.pileup_sent {
            self.pileup_sent = pileup;
            self.send(Command::SetPileup(pileup));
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
                // what the one receiver heard is not a station of the other, at whatever tone (the page starts a new session with empty cards)
                self.state.exch.leave_card();
            }
            // the pair of RTTY was tuned
            if let (Some(before), Some(now)) = (&self.rtty_sent, &rtty) {
                self.tune_cards(now.center_hz, now.center_hz - before.center_hz, 0.0);
            }
            self.state.last_error = None;
            self.state.decoder_failed = None;
            self.rtty_sent = rtty.clone();
            // the context goes with the receiver in one rebuild: for RTTY the book of the marks (T52.4) and the corrections (T69.2)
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
        let clock = crate::cards::clock_for(self.utc_anchor.as_ref(), self.state.stream_time_s);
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
        if self.settings_held {
            self.settings_held = !crate::settings::set_aside(&self.settings_path);
        }
        // while the file is held the banner of `settings_note` says that nothing is saved
        if !self.settings_held {
            if let Err(e) = now.save(&self.settings_path) {
                self.ui_error = Some(fill(txt().settings_save_error, &[&e.to_string()]));
            }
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

    /// Whether the transcript shows the corrections of the context in place of the live text: when the context is on for CW or
    /// for RTTY (T69.2). A receiver whose own switch is off makes no new ones; the older ones go only when both are off.
    pub(crate) fn revised_shown(&self) -> bool {
        self.extra.context || self.extra.rtty_context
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
            .and_then(|p| cw_lang::cty::CtyTable::load(&p).ok())
            .map(Arc::new);
        let (report, book) =
            crate::bookinfo::probe(&self.extra.scp_path, self.exe_dir.as_deref(), &self.cwd);
        let (list, joined) =
            crate::bookinfo::probe_active(book.as_ref(), self.exe_dir.as_deref(), &self.cwd);
        (self.book_report, self.active_report) = (report, list);
        self.scp_book = book.map(Arc::new);
        self.books = (self.scp_book.clone().zip(joined)).map(|(b, j)| [b, Arc::new(j)]);
        self.model = DecoderChoice::NeuralSmall.model_name().and_then(|n| {
            find_model(
                &self.extra.models_dir,
                n,
                self.exe_dir.as_deref(),
                &self.cwd,
            )
        });
        self.take_book();
        self.state.exch.set_book(self.scp_book.clone());
    }

    /// Puts the book of the work area in place; true when it is another one than before.
    fn take_book(&mut self) -> bool {
        let Some(books) = &self.books else {
            return false;
        };
        // the classic decoder has no context, and RTTY keeps the book alone: the list was made of CW spots
        let with_list = !self.extra.rtty_enabled
            && self.extra.context
            && matches!(self.effective_decoder(), DecoderKind::Neural { .. })
            && (self.extra).wants_active_calls(self.mode == ModeChoice::Multi);
        let book = &books[usize::from(with_list)];
        if self.scp_book.as_ref().is_some_and(|b| Arc::ptr_eq(b, book)) {
            return false;
        }
        self.scp_book = Some(book.clone());
        true
    }

    /// After a change of the work area, the mode, the decoder or the receiver: the cards and the alarms get the book that the decoder has.
    /// Cheap enough to call every frame.
    pub(crate) fn sync_book(&mut self) {
        if self.take_book() {
            self.state.exch.set_book(self.scp_book.clone());
            self.configure_alerts();
        }
    }

    pub(crate) fn model_path(&self, choice: DecoderChoice) -> Option<PathBuf> {
        match choice {
            DecoderChoice::Classic => None,
            DecoderChoice::NeuralSmall => self.model.clone(),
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
        let neural = self.neural_shown();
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
    /// book alone (T52.4: the marks need no context and no model there, so only a book that is missing or unreadable keeps the marks away).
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
        let neural = self.neural_shown();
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
        let neural = self.neural_shown();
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
    /// `AppState::default()` alone would fall back to the old speed of one column per decoder row. The cards keep the known callsigns (T67.20).
    pub(crate) fn fresh_state(&self) -> AppState {
        let mut state = AppState::default();
        state.waterfall.set_rows_per_s(self.extra.wf_speed_now());
        state.exch.set_book(self.scp_book.clone());
        state
    }

    pub(crate) fn start(&mut self) {
        // a new attempt shows its error again, even when it is the one the banner was closed for (T39.57)
        self.error_closed = None;
        // the bar of an ended file goes with the first start of a capture
        self.file_resume = None;
        // a capture is not the file: a failed start leaves no offer of "Open as IQ" either (the page does the same)
        self.iq_offer = None;
        self.give_up_starts();
        if crate::sdr_ui::band_wanted(&self.extra.sdr) {
            self.start_band();
            return;
        }
        if crate::sdr_ui::sdr_wanted(&self.extra.sdr) {
            self.start_sdr();
            return;
        }
        #[cfg(test)]
        if self.start_test_sound() {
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
        let name = self
            .device
            .clone()
            .unwrap_or_else(|| txt().device_default.into());
        let rate = capture.sample_rate();
        self.make_engine(Some(capture), Box::new(RingSource(consumer)), rate, name);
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
        self.wrap_live(source, producer, rate)
    }

    /// The wrappers that the sound of a live input goes through on its way to the engine: the copy to the monitor (`tap`) and the sound of the films. Apart from
    /// [`CwApp::tap_source`] so that the tests read through the same wrappers as the program, without its monitor thread.
    pub(crate) fn wrap_live(
        &mut self,
        source: Box<dyn cw_engine::AudioSource>,
        tap: rtrb::Producer<f32>,
        rate: u32,
    ) -> Box<dyn cw_engine::AudioSource> {
        let source = Box::new(crate::monitor::TapSource::new(source, tap));
        self.film_source(source, rate, false)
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
            self.state.decoder_failed = None;
            self.start_file();
        }
    }

    /// Plays a WAV file at real-time speed through the decoder (no sound is played), or opens it as an IQ recording when it is one.
    pub(crate) fn start_file(&mut self) {
        self.start_file_as(FileOpen::Auto);
    }

    /// "Open as IQ" for the file that plays as audio and offers it (the status bar).
    pub(crate) fn open_offered_as_iq(&mut self) {
        if let Some(path) = self.iq_offer.clone() {
            self.wav_path = path.display().to_string();
            self.start_file_as(FileOpen::AsIq);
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
    }

    /// [`CwApp::start_file`] with the way the person asked for ([`FileOpen`]). The file is read and its engine is made on a thread of its own;
    /// [`CwApp::file_ready`] goes on with them. What runs goes on until then: a file that cannot be read must not stop it.
    pub(crate) fn start_file_as(&mut self, how: FileOpen) {
        // a new attempt shows its error again, even when it is the one the banner was closed for (T39.57)
        self.error_closed = None;
        self.ui_error = None;
        // a file that goes on from where it stopped (T62.2): its path, its place and the offer it came with
        let resume = (how == FileOpen::Resume)
            .then(|| self.file_resume.clone())
            .flatten();
        if let Some(r) = &resume {
            self.wav_path = r.path.display().to_string();
        }
        // a file chosen before this one is given up
        self.reading = None;
        self.reading = Some(crate::making::FileStart::new(
            how,
            self.wav_path.trim().to_string(),
            resume,
            cw_engine::wav::WavChannel::parse(&self.extra.input_channel),
            self.engine_config(cw_core::limits::AUDIO_SAMPLE_RATES[0]),
        ));
    }

    /// Stops what runs and gives up a start that is under way.
    pub(crate) fn stop(&mut self) {
        self.give_up_starts();
        self.end_source();
    }

    /// Ends what runs; a file that is being read goes on (what ran before it can come to its end meanwhile).
    pub(crate) fn end_source(&mut self) {
        self.wf_view.run_over = true;
        // what is played or received next is not the station the radio was sent to
        self.state.tune_check = None;
        self.cq.tuned_hz = None;
        // a file that is stopped half way keeps its place: Start goes on from there; at its end the bar stays, Start is the capture (T62.2)
        if let Some(ctl) = self.file_ctl.take() {
            if self.worker.is_some() {
                self.file_resume = Some(FileResume {
                    path: PathBuf::from(self.played_path.trim()),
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
        // the contact that was going on has its film too, while the radio and the clock of the session are still known (FUNC5.5)
        self.film_finish();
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
        self.ears.stop();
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
    /// receiving the engine's events, the alarm, the SDR and the spots of the band mode. eframe runs it before every `ui` too. eframe then runs no `ui` (only [`eframe::App::logic`]), and
    /// the events channel of the engine thread is unbounded, so without this its queue would grow
    /// by about 70 KiB per second (spectrum rows) for as long as the window stays hidden (S8).
    /// What the radio does goes with them ([`CwApp::follow_radio`]): behind the window of a logger the dial is turned as ever.
    /// A hidden window is repainted at most every 100 ms, which is plenty for draining.
    pub(crate) fn drain_while_hidden(&mut self, ctx: &egui::Context) {
        // the frame of the window, which tells what the radio does, does not run now
        self.link_radio();
        self.follow_radio();
        self.cq_listen_step();
        // no pass of egui runs while the window is hidden, so its time stands still: the clock of the banner goes on by itself
        let (at, time_s) = self.ui_clock;
        self.ui_time_s = time_s + at.elapsed().as_secs_f64();
        // the SDR and the band mode in every state of the window: hidden, the small bar and the full one (FUNC7.6)
        self.sdr_tick(ctx);
        self.band_tick(ctx);
        self.end_stopped_band();
        if self.worker.is_some() {
            self.drain_events();
            self.follow_n1mm();
            ctx.request_repaint_after(REPAINT);
        }
        self.check_sounder();
        // the beep and the blinking taskbar are for a person who looks at another window
        self.alert_attention(ctx);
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
        if self.sdr.is_some() {
            egui::Panel::top("sdr-strip").show(ui, |ui| self.sdr_strip(ui));
        }
        if self.band.is_some() {
            egui::Panel::top("band-strip").show(ui, |ui| self.band_strip(ui));
        } else if self.band_shown() {
            egui::Panel::top("band-strip").show(ui, |ui| self.band_stopped_strip(ui));
        }
        // the bar of the audio file: pause, jumps, the place in it (T55.6)
        if self.file_bar_shown() && self.iq_file.is_none() {
            egui::Panel::top("file-bar").show(ui, |ui| self.file_bar(ui));
        }
        let status = egui::Panel::bottom("status")
            .frame(crate::theme::footer_frame(ui.style()))
            .show(ui, |ui| self.status_bar(ui));
        self.cq.bottom = status.response.rect.top();
        let repo = status.inner.repo;
        if status.inner.open_as_iq {
            self.open_offered_as_iq();
        }
        let ctx = ui.ctx().clone();
        self.settings_window(&ctx);
        self.tutorial_window(&ctx);
        self.magnify_panel(&ctx);
        self.mark_window_ui(&ctx);
        self.replay_window(&ctx);
        self.cq_step();
        self.cq_panel(&ctx);
        self.sync_engine(eff_before);
        if self.band_shown() {
            self.band_view(ui);
            self.repo_link(ui, repo);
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
        // under it stay a few lines of the table also in a window of a laptop, so that the decoded text is seen at once (B2)
        let window_h = ui.ctx().content_rect().height();
        let default_h = if wide_open {
            // (a window of 700 points keeps three rows too: they, the callsigns and the bars take 370 points)
            (window_h * 0.52).min(window_h - 370.0).max(220.0)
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
                self.error_banner_height(),
            ),
            _ => default_h,
        };
        // a window too low for the height of the setting shows less of it, and the setting stays for the next larger window (T67.51)
        let room = ui.available_height();
        let shown_h = default_h.min(room);
        // (`egui` keeps the height it has drawn: with other room the panel takes its height anew)
        let anew = (self.wf_low_room).is_some_and(|before| (before - room).abs() > 0.5);
        self.wf_low_room = (default_h > room).then_some(room);
        let heights = if anew {
            shown_h..=shown_h
        } else {
            60.0..=max_h
        };
        let wf = egui::Panel::top(panel_id)
            .resizable(true)
            .default_size(default_h)
            .size_range(heights)
            .show(ui, |ui| {
                self.waterfall_panel(ui);
            });
        self.cq.top = wf.response.rect.bottom();
        // the settings panel of the waterfall (T39.23): a window beside the picture, not modal
        self.wf_settings_window(&ctx);
        // the data of the open IQ file (T43.3c): a window over the view, shown with the file and put away by its cross
        self.wide_info_window(&ctx);
        let height = wf.response.rect.height();
        if !iq_open && (height - shown_h).abs() > 0.5 {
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
        let narrow_once = narrow_line.as_ref().and_then(|_| self.once_of(None));
        let narrow_listed = match narrow_line {
            Some(_) => self.listed_of(None),
            None => Default::default(),
        };
        let narrow_dx = self.narrow_dx_line(ui.ctx().content_rect().width());
        let mut accept_dx: Option<String> = None;
        // what the receiver is now is noted by stream time: a paragraph is dimmed by the receiver it came from (B2)
        let dim_applicable = self.dim_applicable();
        self.state
            .dim_scope
            .note(self.state.stream_time_s, dim_applicable);
        let kind = self.mode_kind();
        let worked: std::collections::BTreeMap<String, i64> = self
            .state
            .calls
            .iter()
            .filter_map(|c| Some((c.text.clone(), self.worked_at(&c.text, kind)?)))
            .collect();
        let revised = self.revised_shown();
        let empty_line = self.empty_text_line();
        let empty_warns = self.empty_text_warns();
        let ages = self.ages();
        let tcx = TranscriptCtx {
            policy: &policy,
            revised,
            theme: &self.theme,
            size: self.extra.text_size_pt,
            clock: self.utc_anchor.as_ref(),
            now_s: self.state.stream_time_s,
            cty: self.cty.as_deref(),
            highlights: self.state.alert.highlights(),
            turns: &self.state.turns,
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
            lines: self.extra.side_card == "exchange" && !self.extra.rtty_enabled,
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
        let copy_empty = self.state.copy_is_empty(revised);
        let calls_wait = self.state.calls_wait();
        let receiving = self.receiving();
        let mut films = self.replay.link();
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
        let picked_is_there = self.picked_signal_is_there();
        egui::CentralPanel::default()
            .frame(crate::theme::central_frame(central_ui.style()))
            .show(&mut central_ui, |ui| {
                // where the row is short (a narrow window, a wide side panel) what does not fit goes to a second one, not under the panel or out
                // of the window (T67.51)
                let narrow = ui.available_width() < crate::cards::SIDE_MIN_WINDOW;
                let row = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(narrow);
                let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(size, row, |ui| {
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
                        .add_enabled(!copy_empty, egui::Button::new(txt().copy_all))
                        .on_hover_text(txt().copy_all_tip)
                        .on_disabled_hover_text(txt().no_text_yet)
                        .clicked()
                    {
                        let text = copy_text(
                            &self.state.channels,
                            self.utc_anchor.as_ref(),
                            &policy,
                            revised,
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
                        let job =
                            crate::cards::with_once(job, narrow_once.as_ref(), self.theme.by_ear());
                        let by_ear = narrow_once.as_ref().map(|_| txt().card_by_ear);
                        let warning = narrow_warning.as_deref().or(by_ear);
                        crate::listed::line_label(ui, job, &narrow_listed, warning, &self.theme);
                    }
                    // the DX card of the same window as one line, with the offer of a DX callsign
                    if let Some(dx) = &narrow_dx {
                        ui.label(
                            egui::RichText::new(&dx.text)
                                .monospace()
                                .color(self.theme.text),
                        );
                        if dx.has_words() {
                            crate::cards::show_call_now(ui, dx.free, dx.no_call, &self.theme);
                        }
                        if let Some(c) = &dx.suggest {
                            if crate::cards::suggest_button(ui, c, &self.theme) {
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
                                worked: &worked,
                                theme: &self.theme,
                                cty: self.cty.as_deref(),
                                now_s: self.state.stream_time_s,
                                ages: &ages,
                                my_call: &self.extra.my_call,
                                clock: self.utc_anchor.as_ref(),
                                marks_note: None,
                                fade_end_s: self.extra.chip_fade_s,
                                chips_max: self.state.calls_limit,
                                waits: calls_wait,
                            };
                            chip_copy =
                                show_calls(ui, &mut self.call_panel, &self.state.calls, &pcx);
                            // with a side panel the history of the alarms is there; without one it stays here
                            if !side_shown {
                                goto = alert_history(
                                    ui,
                                    &self.state.alert,
                                    &self.theme,
                                    true,
                                    &mut films,
                                );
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
                // M66: a wide window puts the controls of the Learn area and its stations in a column of cards on the right
                let learn_side = learn
                    && ui.ctx().content_rect().width() >= crate::learn_ui::SIDE_MIN_W
                    && ui.ctx().content_rect().height() >= crate::learn_ui::SIDE_MIN_H;
                if learn_side {
                    egui::Panel::right("learn-side")
                        .resizable(false)
                        .exact_size(crate::learn_ui::SIDE_W)
                        .show_separator_line(false)
                        .frame(egui::Frame::new().inner_margin(egui::Margin {
                            left: 10,
                            right: 4,
                            top: 6,
                            bottom: 6,
                        }))
                        .show(ui, |ui| {
                            let o = crate::learn_ui::learn_side(
                                ui,
                                &mut learn_controls,
                                &mon_ui,
                                &self.theme,
                                &stations_rows,
                                stations_limits,
                                learn_channel,
                                self.extra.learn_stations_collapsed,
                            );
                            learn_acts.extend(o.acts);
                            stations_out = o.stations;
                        });
                }
                match self.mode {
                    // the Learn area draws its own text: one row per transmission with a mask (M49)
                    ModeChoice::Single if learn => {
                        if !learn_side {
                            stations_out = crate::learn_ui::stations_panel(
                                ui,
                                &stations_rows,
                                stations_limits,
                                learn_channel,
                                &self.theme,
                                self.extra.learn_stations_collapsed,
                            );
                        }
                        learn_acts.extend(crate::learn_ui::show_learn(
                            ui,
                            &mut learn_controls,
                            &mut self.state.learn,
                            &self.theme,
                            learn_channel,
                            self.extra.text_size_pt,
                            &policy,
                            &mon_ui,
                            &crate::learn_ui::LearnExtra {
                                cty: self.cty.as_deref(),
                                repeats: self.extra.learn_repeats.then_some(&self.state.repeats),
                                marks: &self.state.marks,
                                side: learn_side,
                            },
                        ));
                    }
                    ModeChoice::Single => {
                        if let Some(line) = &empty_line {
                            ui.add_space(4.0);
                            let color = match empty_warns {
                                true => self.theme.warn,
                                false => self.theme.text,
                            };
                            ui.label(egui::RichText::new(line).color(color));
                            ui.add_space(4.0);
                        }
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
                        if learn_side {
                            // the stations are in the side column
                        } else if learn {
                            stations_out = crate::learn_ui::stations_panel(
                                ui,
                                &stations_rows,
                                stations_limits,
                                learn_channel,
                                &self.theme,
                                self.extra.learn_stations_collapsed,
                            );
                        } else {
                            if let Some(line) = &empty_line {
                                ui.label(line);
                            }
                            // with no signal picked, or one that a Clear or a new start took away, there is no text below, and the table has the whole place
                            let alone = !picked_is_there;
                            crate::textpanel::table_place(ui, alone, |ui| {
                                if let Some(id) = show_table(
                                    ui,
                                    &self.state.channels,
                                    &|t| ages.of(t, self.state.stream_time_s),
                                    &policy,
                                    revised,
                                    &self.theme,
                                    self.extra.text_size_pt,
                                    self.multi_selected,
                                    iq_table,
                                    &self.extra.my_call,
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
                            learn_acts.extend(crate::learn_ui::show_learn(
                                ui,
                                &mut learn_controls,
                                &mut self.state.learn,
                                &self.theme,
                                learn_channel,
                                self.extra.text_size_pt,
                                &policy,
                                &mon_ui,
                                &crate::learn_ui::LearnExtra {
                                    cty: self.cty.as_deref(),
                                    repeats: self
                                        .extra
                                        .learn_repeats
                                        .then_some(&self.state.repeats),
                                    marks: &self.state.marks,
                                    side: learn_side,
                                },
                            ));
                        } else if picked_is_there {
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
        self.repo_link(ui, repo);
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
        if films.clicked {
            let ctx = ui.ctx().clone();
            self.open_replay(&ctx, None);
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
            ui.ctx()
                .request_repaint_after(COPIED_SHOWN + Duration::from_millis(50));
        }
        self.end_copied_note();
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
        self.sync_book();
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
            self.end_source();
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
                    repeat,
                    ..
                } if crate::shortcuts::KEYS.contains(key)
                    // a held Enter starts, stops or tunes the radio once; a held T stops the waterfall once
                    && !(*repeat
                        && (*key == egui::Key::Enter
                            || *key == egui::Key::R && modifiers.command
                            || *key == egui::Key::T && modifiers.is_none())) =>
                {
                    Some((*key, *modifiers))
                }
                _ => None,
            })
            .collect()
    })
}

#[cfg(test)]
mod cut_start_tests;
#[cfg(test)]
mod random_tests;
#[cfg(test)]
mod soak_tests;
#[cfg(test)]
mod start_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod outage_tests;
