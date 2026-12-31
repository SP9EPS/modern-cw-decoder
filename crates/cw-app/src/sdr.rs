//! The live SDR source of the program (T44.10, M44, mode "Receiver"): the settings, the opening of the source, and the rules that
//! keep the picture honest. An SDR plays the part of the radio with the sound card: [`cw_sdr::rx::SdrAudioSource`] turns a slice
//! of the band above the dial frequency into 8 kHz audio for the engine, which works exactly as it does with a sound card. A signal
//! at RF `dial + f` is heard at `f` Hz; the waterfall keeps the audio axis in Hz, and the RF of a tone is dial plus tone.
//!
//! Nothing here starts a process or a thread until the person starts an SDR source (threshold U1c).

use cw_engine::AudioSource;
use cw_iq::info::{parse_center_input, CenterInput};
use cw_sdr::proto::WireError;
use cw_sdr::rx::{ClockPoint, SdrAudioSource, SdrHandle, SdrStatus};
use cw_sdr::spec::{
    demo_receiver, find_own_helper, open_source, spawn_hidden, SpecError, DEMO_BAND,
};
use cw_sdr::{wait_for_ended_helpers, Receiver, ReceiverConfig};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

// How many times the program has looked for the helper (the test of threshold U1c: with another source it stays 0);
// per thread, since the window works on one thread and the tests run on many
thread_local! {
    pub static HELPER_TOUCHES: Cell<usize> = const { Cell::new(0) };
}

/// The device spec of the built-in simulated receiver ("Demo").
pub const DEMO: &str = "sim";
/// The device spec of the SoapySDR helper.
pub const HELPER: &str = "helper";
/// The mode "Receiver": a slice of the band above the dial goes to the engine as audio (T44.10).
pub const MODE_RECEIVER: &str = "receiver";
/// The mode "Band": the whole stream is scanned for signals and each is decoded (T44.11).
pub const MODE_BAND: &str = "band";
/// The working sample rates the person can choose (frames per second).
pub const RATES: [u32; 3] = [96_000, 192_000, 384_000];
/// The dial frequency a new installation starts with, Hz (the CW segment of 40 m).
pub const DEFAULT_DIAL_HZ: f64 = 7_030_000.0;
pub use cw_sdr::rx::center_for;
/// The centre of the stream in the band mode is this far above the dial of a CW segment: the segment is in the lower half of the
/// picture and the digital segment and the beacons above it are in view too.
pub const BAND_CENTRE_ABOVE_DIAL_HZ: f64 = 20_000.0;
/// The CW segments the band buttons tune to: `(name, dial Hz)`.
pub const BANDS: [(&str, f64); 9] = [
    ("160", 1_830_000.0),
    ("80", 3_530_000.0),
    ("40", 7_030_000.0),
    ("30", 10_120_000.0),
    ("20", 14_030_000.0),
    ("17", 18_080_000.0),
    ("15", 21_030_000.0),
    ("12", 24_900_000.0),
    ("10", 28_030_000.0),
];

/// Centre chosen by a Band preset, using the RTTY Roundup capture centres where available.
pub(crate) fn band_centre(band: &str, cw_dial: f64, rtty: bool) -> f64 {
    match (rtty, band) {
        (true, "80") => 3_586_000.0,
        (true, "40") => 7_067_000.0,
        (true, "20") => 14_106_000.0,
        (true, "15") => 21_108_000.0,
        (true, "10") => 28_107_000.0,
        _ => cw_dial + BAND_CENTRE_ABOVE_DIAL_HZ,
    }
}

/// The SDR settings stored with the others. Nothing here switches a bias tee or any other output of the receiver: that is never
/// stored (decision D11).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SdrSettings {
    /// The source is the SDR (Start opens it) instead of the sound card.
    pub use_sdr: bool,
    /// `"sim"` (the Demo) or `"helper"` (the SoapySDR helper).
    pub device: String,
    /// Path of the helper; empty = the one of the program (`sdr/`, else next to it).
    pub helper_path: String,
    /// The label of the helper's device (empty = the first it lists).
    pub label: String,
    /// The name the helper gave that device, to name the receiver before the helper is asked again.
    pub name: String,
    /// The dial frequency, Hz.
    pub dial_hz: f64,
    /// Frames per second of the stream; one of [`RATES`].
    pub rate: u32,
    /// Gain in dB; `None` leaves the gain as the device has it.
    pub gain_db: Option<f32>,
    /// The automatic gain of the device (when its driver has one).
    pub device_agc: bool,
    /// The slow automatic gain on the audio (keeps the level in the range the decoders were trained on).
    pub audio_agc: bool,
    /// The antenna of the device (empty = as it is).
    pub antenna: String,
    /// [`MODE_RECEIVER`] or [`MODE_BAND`]. In the band mode `dial_hz` is the centre of the stream.
    pub mode: String,
    /// Most signals decoded at once by the background receiver (formerly shared with band mode).
    pub max_tracks: usize,
    /// Manual band limit; zero selects the machine default, absent reads the legacy setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band_max_tracks: Option<usize>,
    /// The dial follows the frequency of the linked radio (the SDR as a panadapter of the radio, receiver mode only).
    #[serde(default)]
    pub follow_rig: bool,
    /// Selects RTTY instead of CW in the band mode. A new key: the `rtty` of v0.0.7 and before meant CW **and** RTTY, so it does not choose
    /// the emission (whoever had it on would find no CW).
    #[serde(default)]
    pub band_rtty: bool,
    /// The `rtty` of v0.0.7 and before, "Also decode RTTY". It asks only for the note that this is gone (`band_no_both`): `true` is written
    /// back until the note has done its work, `false` is not written.
    #[serde(default, rename = "rtty", skip_serializing_if = "std::ops::Not::not")]
    pub had_both: bool,
    /// The SDR listens to the whole band in the background while the audio of the radio is decoded (FUNC2.12).
    #[serde(default)]
    pub ears: bool,
    /// The correction of the clock of the SDR, ppm, learnt from the stations the radio hears too; `None` before the first one.
    #[serde(default)]
    pub ears_ppm: Option<f64>,
}

impl Default for SdrSettings {
    fn default() -> Self {
        SdrSettings {
            use_sdr: false,
            device: DEMO.into(),
            helper_path: String::new(),
            label: String::new(),
            name: String::new(),
            dial_hz: DEFAULT_DIAL_HZ,
            rate: 96_000,
            gain_db: None,
            device_agc: false,
            audio_agc: true,
            antenna: String::new(),
            mode: MODE_RECEIVER.into(),
            max_tracks: 32,
            band_max_tracks: None,
            follow_rig: false,
            band_rtty: false,
            had_both: false,
            ears: false,
            ears_ppm: None,
        }
    }
}

impl SdrSettings {
    /// The chosen receiver as the person knows it: its name, else its label (empty when none was chosen).
    pub fn receiver(&self) -> &str {
        match (self.label.as_str(), self.name.as_str()) {
            ("", _) => "",
            (label, "") => label,
            (_, name) => name,
        }
    }

    /// The preferred band limit, or zero when it is automatic.
    pub(crate) fn band_preference(&self) -> usize {
        let legacy = if self.max_tracks < 32 {
            self.max_tracks
        } else {
            0
        };
        self.band_max_tracks.unwrap_or(legacy)
    }

    /// The effective decoder count for band mode on this machine.
    pub(crate) fn band_limit(&self) -> usize {
        let budget = cw_iq::capacity::Budget::band(cw_iq::capacity::local_cores());
        match self.band_preference() {
            0 => budget.default,
            n => n.min(budget.max),
        }
    }

    /// Limits values that would make no sense (a hand-edited file).
    pub fn sanitized(mut self) -> SdrSettings {
        if self.device != DEMO && self.device != HELPER {
            self.device = DEMO.into();
        }
        if !RATES.contains(&self.rate) {
            self.rate = 96_000;
        }
        if !self.dial_hz.is_finite() || !(100_000.0..=6.0e9).contains(&self.dial_hz) {
            self.dial_hz = DEFAULT_DIAL_HZ;
        }
        self.gain_db = self
            .gain_db
            .filter(|g| g.is_finite())
            .map(|g| g.clamp(0.0, 100.0));
        if self.mode != MODE_RECEIVER && self.mode != MODE_BAND {
            self.mode = MODE_RECEIVER.into();
        }
        self.max_tracks = self.max_tracks.clamp(1, 32);
        self.ears_ppm = self
            .ears_ppm
            .filter(|p| p.is_finite() && p.abs() <= crate::ears::PPM_MAX);
        self.helper_path = if cfg!(debug_assertions) {
            self.helper_path.trim().to_string()
        } else {
            String::new() // release builds run only the helper of the program (docs/security.md)
        };
        self.label = self.label.trim().to_string();
        self.name = self.name.trim().to_string();
        self.antenna = self.antenna.trim().to_string();
        self
    }
}

/// Why a typed dial frequency was not taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DialError {
    /// Nothing typed.
    Empty,
    /// Not a number.
    NotNumber,
    /// Outside what a receiver can tune (1 kHz to 6 GHz here, and at least 100 kHz for the dial).
    OutOfRange,
    /// A big whole number without a unit: Hz may have been meant (the number read as Hz is given).
    NeedsUnit(f64),
}

/// Reads the dial frequency typed by the person: kHz without a unit, or with `Hz`, `kHz` or `MHz`.
pub fn parse_dial(text: &str) -> Result<f64, DialError> {
    match parse_center_input(text) {
        CenterInput::Empty => Err(DialError::Empty),
        CenterInput::NotNumber => Err(DialError::NotNumber),
        CenterInput::OutOfRange => Err(DialError::OutOfRange),
        CenterInput::NeedsUnit { hz } => Err(DialError::NeedsUnit(hz)),
        // `7.030` is what an operator writes for 7030 kHz: a decimal number below 1 MHz-in-kHz is megahertz
        CenterInput::Valid {
            hz,
            hint: Some(cw_iq::info::CenterHint::MaybeMhz),
        } if (hz * 1000.0) >= 100_000.0 => Ok(hz * 1000.0),
        CenterInput::Valid { hz, .. } if hz >= 100_000.0 => Ok(hz),
        CenterInput::Valid { .. } => Err(DialError::OutOfRange),
    }
}

/// The dial frequency as text in kHz with the decimal mark of the language (`7030.000`), the form the field shows.
pub fn dial_text(dial_hz: f64, comma: bool) -> String {
    let t = format!("{:.3}", dial_hz / 1000.0);
    if comma {
        t.replace('.', ",")
    } else {
        t
    }
}

/// The radio frequency of a tone of the audio.
pub fn rf_of_tone(dial_hz: f64, tone_hz: f64) -> f64 {
    dial_hz + tone_hz
}

/// The helper to start: the path of the settings, or the one of the program (`sdr/`, else next to it); `None` when there is none.
pub fn find_helper(s: &SdrSettings, exe_dir: Option<&Path>) -> Option<PathBuf> {
    HELPER_TOUCHES.with(|c| c.set(c.get() + 1));
    if cfg!(debug_assertions) && !s.helper_path.is_empty() {
        let p = PathBuf::from(&s.helper_path);
        return p.is_file().then_some(p);
    }
    find_own_helper(exe_dir?)
}

/// One device a helper offers.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceLine {
    /// The label to open it by.
    pub label: String,
    /// The name to show.
    pub name: String,
}

/// Held while a helper starts and lists its devices, so that two never load the drivers at once: the search, a Start and the SDR in the
/// background work on threads of their own. It is not held while a receiver is open.
static HELPER_ASKS: Mutex<()> = Mutex::new(());

/// How long a helper that was told to end is waited for before the next one starts: one that opens a lost receiver again may answer that
/// first, and it is killed `cw_sdr::CHILD_GRACE` after that.
const ENDED_WAIT: Duration = cw_sdr::REPLY_WAIT
    .saturating_add(cw_sdr::CHILD_GRACE)
    .saturating_add(Duration::from_secs(1));

/// The right to start a helper. A start keeps it until its receiver is taken or closed again.
pub struct HelperTurn {
    _turn: Option<MutexGuard<'static, ()>>,
}

impl HelperTurn {
    /// Waits for the turn and until the helpers before are gone. The Demo needs no helper, so it waits for nothing.
    pub fn of(s: &SdrSettings) -> HelperTurn {
        let _turn = (s.device == HELPER).then(|| {
            let turn = HELPER_ASKS.lock().unwrap_or_else(PoisonError::into_inner);
            wait_for_ended_helpers(ENDED_WAIT);
            turn
        });
        HelperTurn { _turn }
    }
}

/// What the opening of a receiver needs besides its settings. Whoever opens one holds a [`HelperTurn`] meanwhile.
pub struct From<'a> {
    /// Where the program is (the helper is beside it).
    pub exe_dir: Option<&'a Path>,
    /// How long the helper may take to greet.
    pub hello_wait: Duration,
    /// Whether nobody wants the receiver any more: it is not opened then ([`Fault::GivenUp`]).
    pub over: &'a dyn Fn() -> bool,
}

/// Why there is no receiver, or no list of them.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// There is no helper to start.
    NoHelper,
    /// The helper did not start, did not answer or has ended: the technical words.
    Helper(String),
    /// The helper sees no receiver and none was chosen.
    NoDevice,
    /// The helper does not see the chosen receiver: its name.
    NotSeen(String),
    /// The receiver is there and its first opening failed.
    NotOpened {
        /// Its name.
        name: String,
        /// The words of the driver.
        why: String,
    },
    /// Nobody wanted the receiver any more; never shown.
    GivenUp,
    /// What the helper, the driver or the system said.
    Said(String),
    /// Something else that the start needs, such as the model: not a fault of the receiver.
    Other(String),
}

/// What the error of a helper that does not start, does not answer or has ended begins with (`cw_sdr::spec` writes it).
const HELPER_FAULT: &str = "helper: ";

impl std::convert::From<String> for Fault {
    fn from(said: String) -> Fault {
        match said.strip_prefix(HELPER_FAULT) {
            Some(why) => Fault::Helper(why.to_string()),
            None => Fault::Said(said),
        }
    }
}

/// The fault of the list: the helper's own answer as it is, or what went wrong with the helper.
fn list_error(e: WireError) -> Fault {
    match e {
        WireError::Invalid(said) => Fault::Said(said),
        e => Fault::Helper(e.to_string()),
    }
}

/// Asks the helper which devices it sees (it starts for the question and ends with it).
fn list_devices(s: &SdrSettings, exe_dir: Option<&Path>, hello_wait: Duration) -> DeviceList {
    let helper = find_helper(s, exe_dir).ok_or(Fault::NoHelper)?;
    // the device of the settings can be the Demo: the question goes to the helper all the same
    let _turn = HelperTurn::of(&SdrSettings {
        device: HELPER.into(),
        ..SdrSettings::default()
    });
    let mut remote = spawn_hidden(&helper, &[], hello_wait).map_err(|e| Fault::from(e.0))?;
    let list = remote.list().map_err(list_error);
    remote.close();
    Ok(list?
        .into_iter()
        .map(|d| DeviceLine {
            label: d.label,
            name: d.name,
        })
        .collect())
}

/// What a search for receivers answers: [`list_devices`].
pub type DeviceList = Result<Vec<DeviceLine>, Fault>;

/// Asks the helper which devices it sees, on a thread of its own (the drivers can take seconds), and returns where the answer will come.
/// `hello_wait` is how long the helper may take to greet.
pub fn start_search(
    s: &SdrSettings,
    exe_dir: Option<&Path>,
    hello_wait: Duration,
) -> mpsc::Receiver<DeviceList> {
    // the thread counts its look for the helper for itself, so it is counted for the window here
    HELPER_TOUCHES.with(|c| c.set(c.get() + 1));
    let (tx, rx) = mpsc::channel();
    let (s, exe_dir, answer) = (s.clone(), exe_dir.map(Path::to_path_buf), tx.clone());
    let started = std::thread::Builder::new()
        .name("sdr-search".to_string())
        .spawn(move || {
            // nobody listens when the program has ended meanwhile
            let _ = answer.send(list_devices(&s, exe_dir.as_deref(), hello_wait));
        });
    if let Err(e) = started {
        let _ = tx.send(Err(Fault::Said(e.to_string())));
    }
    rx
}

/// The result of asking about a row of the engine's spectrum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row {
    /// The row is on the axis of this dial frequency; `fresh` when the picture was on another axis (it starts over).
    Accept {
        /// The dial of the axis of the row, Hz.
        dial_hz: f64,
        /// The picture has to be cleared before this row.
        fresh: bool,
    },
    /// The audio of the row is not entirely on one axis (the dial or the centre moved in it): it is not drawn.
    Drop,
}

/// A running SDR source, as the window sees it.
pub struct SdrRun {
    /// The controls and the state of the source (which has moved into the engine).
    pub handle: SdrHandle,
    /// The state read last (about four times a second).
    pub status: SdrStatus,
    /// What the source is, for the status bar.
    pub name: String,
    /// The working sample rate, frames per second.
    pub rate: u32,
    /// The program holds the level of the sound itself ([`SdrSettings::audio_agc`] when the source was opened).
    pub agc: bool,
    /// The dial frequency the picture is on.
    picture_dial: Option<f64>,
    /// When the state was read last.
    polled: Option<Instant>,
    /// The raw IQ recording in progress.
    pub rec: Option<cw_sdr::record::RecorderView>,
    /// Rows left out of the picture because a change of the axis fell in them.
    pub rows_dropped: u64,
    /// The number of the last answer taken from the receiver.
    answered: u64,
    /// The sample of the sound at which the receiver came back last, as far as the window took it.
    back_seen: u64,
    /// The retune the receiver has not answered yet.
    retune: Option<u64>,
    /// The last moves of the dial: where to, and by how much the tones of the decoder were moved with it (0 for a typed dial).
    moves: Vec<(f64, f64)>,
}

/// How often the state is read (seconds): the overload light is meant to show within a second.
pub const POLL_S: f64 = 0.25;

impl SdrRun {
    /// A run around the handle of an open source; `agc` = the program holds the level of its sound.
    pub fn new(handle: SdrHandle, name: String, rate: u32, dial_hz: f64, agc: bool) -> SdrRun {
        let status = handle.status(Instant::now());
        SdrRun {
            handle,
            status,
            name,
            rate,
            agc,
            picture_dial: Some(dial_hz),
            polled: None,
            rec: None,
            rows_dropped: 0,
            answered: 0,
            back_seen: 0,
            retune: None,
            moves: Vec::new(),
        }
    }

    /// Reads the state again when [`POLL_S`] has passed (or `force`); returns whether it was read.
    pub fn poll(&mut self, now: Instant, force: bool) -> bool {
        let due = force
            || self
                .polled
                .is_none_or(|t| now.duration_since(t).as_secs_f64() >= POLL_S);
        if due {
            self.status = self.handle.status(now);
            self.polled = Some(now);
        }
        due
    }

    /// Whether a row of the engine's spectrum at stream time `time_s` (the centre of its 128 ms window) may go to the picture.
    pub fn row(&mut self, time_s: f64) -> Row {
        let rate = f64::from(cw_sdr::rx::AUDIO_RATE);
        let half = 0.064;
        let (start, end) = (
            ((time_s - half) * rate).max(0.0) as u64,
            ((time_s + half) * rate).max(0.0) as u64,
        );
        let Some(axis) = self.handle.axis_for(start, end) else {
            self.rows_dropped += 1;
            return Row::Drop;
        };
        let fresh = self
            .picture_dial
            .is_none_or(|d| (d - axis.dial_hz).abs() > 0.5);
        self.picture_dial = Some(axis.dial_hz);
        Row::Accept {
            dial_hz: axis.dial_hz,
            fresh,
        }
    }

    /// The dial frequency the picture is on now.
    #[cfg(test)]
    pub fn picture_dial_hz(&self) -> Option<f64> {
        self.picture_dial
    }

    /// Moves the dial; retunes the SDR first when the window would leave the band the stream covers. `shift` is
    /// how far the caller moves the tones of the decoder down with it.
    pub fn set_dial(&mut self, dial_hz: f64, shift: f64) {
        if self.retune.is_none() {
            // nothing on its way: no refusal can go back further than the last move
            let old = self.moves.len().saturating_sub(1);
            self.moves.drain(..old);
        }
        self.moves.push((dial_hz, shift));
        if let Some(id) = self.handle.move_dial(dial_hz, self.rate) {
            self.retune = Some(id);
        }
    }

    /// The times the receiver came back after an outage since the last call (T44.41).
    pub fn take_back(&mut self) -> Vec<ClockPoint> {
        let new = self.handle.clock_after(self.back_seen);
        if let Some(last) = new.last() {
            self.back_seen = last.audio_index;
        }
        new
    }

    /// The answers of the receiver that have come since the last call.
    pub fn take_answers(&mut self) -> Vec<cw_sdr::CommandAnswer> {
        let new = self.handle.answers_after(self.answered);
        if let Some(last) = new.last() {
            self.answered = last.id;
        }
        if new.iter().any(|a| Some(a.id) == self.retune) {
            self.retune = None;
        }
        new
    }

    /// Whether a retune has not been answered yet.
    pub fn retunes(&self) -> bool {
        self.retune.is_some()
    }

    /// After a refused retune: how far the tones of the decoder have to go up again, because the dial went back to the one received.
    pub fn undo_moves(&mut self) -> f64 {
        let dial = self.handle.dial_hz();
        let mut up = 0.0;
        while let Some((_, shift)) = self.moves.pop_if(|(to, _)| (*to - dial).abs() > 0.5) {
            up += shift;
        }
        up
    }
}

/// A receiver of the settings with the centre `center` and what is known of it: the name of the device (empty for the Demo) and the
/// rate. In the band mode the Demo has stations all over the band (`band_demo`), in the receiver mode three above the dial.
fn make_receiver(
    s: &SdrSettings,
    from: &From,
    realtime: bool,
    center: f64,
    band_demo: bool,
) -> Result<(Receiver, String, u32), Fault> {
    let (name, lossless, source) = match s.device.as_str() {
        HELPER => {
            let helper = find_helper(s, from.exe_dir).ok_or(Fault::NoHelper)?;
            let hello_wait = from.hello_wait;
            let mut remote =
                spawn_hidden(&helper, &[], hello_wait).map_err(|e| Fault::from(e.0))?;
            let list = remote.list().map_err(list_error)?;
            if (from.over)() {
                return Err(Fault::GivenUp);
            }
            let dev = if s.label.is_empty() {
                list.first()
            } else {
                list.iter().find(|d| d.label == s.label)
            }
            .ok_or_else(|| match s.receiver() {
                "" => Fault::NoDevice,
                name => Fault::NotSeen(name.to_string()),
            })?;
            let name = dev.name.clone();
            let label = dev.label.clone();
            // the first opening uses the helper that has just answered; after a loss of the device the helper is started again
            let mut first = Some(remote);
            let factory: cw_sdr::DeviceFactory = Box::new(move || {
                let remote = match first.take() {
                    Some(r) => r,
                    None => spawn_hidden(&helper, &[], hello_wait)
                        .map_err(|e| cw_sdr::DeviceError::Other(e.0))?,
                };
                Ok(
                    Box::new(remote.into_device(&label, cw_sdr::proto::SampleFormat::Cs16))
                        as Box<dyn cw_sdr::IqDevice>,
                )
            });
            (name, false, Ok((factory, s.rate, center)))
        }
        _ => {
            let spec = if band_demo {
                DEMO_BAND.to_string()
            } else {
                demo_receiver()
            };
            let src = open_source(&spec, center, s.rate, s.gain_db, realtime, None)
                .map(|o| (o.factory, o.settings.sample_rate, o.settings.center_hz));
            (String::new(), !realtime, src)
        }
    };
    let (factory, rate, center_hz) = source.map_err(|e: SpecError| Fault::from(e.0))?;
    let settings = cw_sdr::Settings {
        center_hz,
        sample_rate: rate,
        gain_db: s.gain_db,
        agc: s.device_agc,
        antenna: (!s.antenna.is_empty()).then(|| s.antenna.clone()),
    };
    let cfg = ReceiverConfig {
        ring_frames: if band_demo {
            (4 * rate as usize).next_power_of_two().max(1 << 19)
        } else {
            1 << 19
        },
        lossless,
        ..ReceiverConfig::default()
    };
    let rx = Receiver::spawn(factory, settings, cfg).map_err(|e| Fault::Said(e.to_string()))?;
    Ok((rx, name, rate))
}

/// Opens the source of the settings: what the engine reads and the run the window keeps. An error is why there is none.
pub fn open(
    s: &SdrSettings,
    from: &From,
    realtime: bool,
) -> Result<(Box<dyn AudioSource>, SdrRun), Fault> {
    let (rx, name, rate) = make_receiver(s, from, realtime, center_for(s.dial_hz), false)?;
    let src =
        SdrAudioSource::new(rx, s.dial_hz, s.audio_agc).map_err(|e| Fault::Said(e.to_string()))?;
    let handle = src.handle();
    let run = SdrRun::new(handle, name, rate, s.dial_hz, s.audio_agc);
    Ok((Box::new(src), run))
}

/// Opens the receiver of the settings for the band mode, centred on `dial_hz`: the receiver, the name of the device (empty for the
/// Demo) and the rate.
pub fn open_band(
    s: &SdrSettings,
    from: &From,
    realtime: bool,
) -> Result<(Receiver, String, u32), Fault> {
    make_receiver(s, from, realtime, s.dial_hz, true)
}

/// Opens an IQ recording as the receiver of the band, in real time (`--ears`, for the screenshots, and the tests).
pub fn open_file(path: &Path) -> Result<Receiver, Fault> {
    let spec = format!("file:{}", path.display());
    let o = open_source(&spec, DEFAULT_DIAL_HZ, RATES[0], None, true, None)
        .map_err(|e| Fault::from(e.0))?;
    let cfg = ReceiverConfig {
        ring_frames: 1 << 19,
        ..ReceiverConfig::default()
    };
    Receiver::spawn(o.factory, o.settings, cfg).map_err(|e| Fault::Said(e.to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use cw_sdr::rx::needs_retune;

    fn from(exe_dir: Option<&Path>) -> From<'_> {
        From {
            exe_dir,
            hello_wait: cw_sdr::REPLY_WAIT,
            over: &|| false,
        }
    }

    #[test]
    fn band_settings_keep_manual_limits_and_emission() {
        // a settings file of v0.0.7: its `rtty` meant CW and RTTY, so the band starts with CW, and the old key stays until the note that the
        // option is gone has done its work
        let old: SdrSettings = serde_json::from_str(r#"{"max_tracks":12,"rtty":true}"#).unwrap();
        assert_eq!(old.band_limit(), 12);
        assert!(!old.band_rtty && old.had_both);
        let written = serde_json::to_string(&old).unwrap();
        assert!(written.contains(r#""rtty":true"#), "{written}");
        // the choice of the new program is kept
        let mut chosen = old;
        chosen.band_rtty = true;
        chosen.band_max_tracks = Some(0);
        let saved = serde_json::to_string(&chosen).unwrap();
        let restored: SdrSettings = serde_json::from_str(&saved).unwrap();
        let budget = cw_iq::capacity::Budget::band(cw_iq::capacity::local_cores());
        assert_eq!(restored.band_limit(), budget.default);
        assert_eq!(restored.max_tracks, 12);
        assert!(restored.band_rtty && restored.had_both);
        let mut done = restored;
        done.had_both = false;
        let written = serde_json::to_string(&done).unwrap();
        assert!(!written.contains(r#""rtty""#), "{written}");
        assert!(!SdrSettings::default().had_both);
        assert!((band_centre("20", 14_030_000.0, true) - 14_106_000.0).abs() < 0.1);
        assert!((band_centre("20", 14_030_000.0, false) - 14_050_000.0).abs() < 0.1);
    }

    #[test]
    fn a_typed_dial_is_khz_unless_it_says_otherwise() {
        assert_eq!(parse_dial("7030"), Ok(7_030_000.0));
        assert_eq!(parse_dial("7030,5"), Ok(7_030_500.0));
        assert_eq!(parse_dial("7.03 MHz"), Ok(7_030_000.0));
        // the way an operator writes megahertz without a unit
        assert_eq!(parse_dial("7.030"), Ok(7_030_000.0));
        assert_eq!(parse_dial("14,025"), Ok(14_025_000.0));
        assert_eq!(parse_dial("7030000 Hz"), Ok(7_030_000.0));
        assert_eq!(parse_dial(""), Err(DialError::Empty));
        assert_eq!(parse_dial("abc"), Err(DialError::NotNumber));
        // 7030000 without a unit is Hz, not 7 GHz: the person is asked
        assert!(matches!(
            parse_dial("7030000"),
            Err(DialError::NeedsUnit(_))
        ));
        // below 100 kHz is no CW band for this receiver
        assert_eq!(parse_dial("50"), Err(DialError::OutOfRange));
    }

    #[test]
    fn the_dial_text_has_the_decimal_mark_asked_for() {
        assert_eq!(dial_text(7_030_500.0, false), "7030.500");
        assert_eq!(dial_text(7_030_500.0, true), "7030,500");
    }

    #[test]
    fn the_sdr_is_retuned_only_when_the_window_would_leave_the_band_or_touch_the_centre() {
        let rate = 96_000;
        let dial = 7_030_000.0;
        let center = center_for(dial);
        assert!(!needs_retune(dial, center, rate));
        // 10 kHz up still sits 27 kHz from the centre, inside 0.35 * 96 kHz
        assert!(!needs_retune(dial + 10_000.0, center, rate));
        // 25 kHz up is 40 kHz away: past the limit
        assert!(needs_retune(dial + 25_000.0, center, rate));
        // the window right on the centre (the DC spike of the receiver)
        assert!(needs_retune(center - 2_000.0, center, rate));
        // below the centre is as good as above
        assert!(!needs_retune(center - 2_000.0 - 20_000.0, center, rate));
        // a freshly retuned window sits 17 kHz from the centre: no rate on offer may need another retune at once
        for r in RATES {
            assert!(!needs_retune(dial, center_for(dial), r), "{r}");
        }
    }

    #[test]
    fn the_stored_settings_are_repaired_not_trusted() {
        let s = SdrSettings {
            device: "rm -rf".into(),
            rate: 12_345,
            dial_hz: f64::NAN,
            gain_db: Some(f32::INFINITY),
            helper_path: "  /x/y  ".into(),
            ..SdrSettings::default()
        }
        .sanitized();
        assert_eq!(s.device, DEMO);
        assert_eq!(s.rate, 96_000);
        assert_eq!(s.dial_hz, DEFAULT_DIAL_HZ);
        assert_eq!(s.gain_db, None);
        // a path of the helper is kept (trimmed) in a debug build only; a release drops it (T44.14, bezp. A1)
        assert_eq!(
            s.helper_path,
            if cfg!(debug_assertions) { "/x/y" } else { "" }
        );
        // a settings file from before the SDR has none of the fields and gets the defaults
        let old: SdrSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, SdrSettings::default());
        assert!(!old.use_sdr);
    }

    #[test]
    fn nothing_that_switches_an_output_of_the_receiver_is_stored() {
        // D11: the settings have no field for a bias tee or a driver setting, so none can come back switched on
        let json = serde_json::to_string(&SdrSettings::default())
            .unwrap()
            .to_lowercase();
        assert!(!json.contains("bias") && !json.contains("driver"), "{json}");
    }

    #[test]
    fn a_missing_helper_is_said_not_started() {
        let s = SdrSettings {
            device: HELPER.into(),
            ..SdrSettings::default()
        };
        assert!(find_helper(&s, Some(Path::new("/nonexistent-dir"))).is_none());
        let e = open(&s, &from(Some(Path::new("/nonexistent-dir"))), false)
            .err()
            .unwrap();
        assert_eq!(e, Fault::NoHelper);
    }

    #[test]
    fn the_helper_of_the_program_is_in_the_folder_sdr_and_a_path_of_the_settings_comes_first() {
        use cw_sdr::spec::{HELPER_DIR, HELPER_FILE};
        let dir = cw_testkit::temp_dir().join(format!("app-helper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (new, old) = (
            dir.join(HELPER_DIR).join(HELPER_FILE),
            dir.join(HELPER_FILE),
        );
        std::fs::create_dir_all(dir.join(HELPER_DIR)).unwrap();
        std::fs::write(&old, "").unwrap();
        let mut s = SdrSettings::default();
        assert_eq!(find_helper(&s, Some(&dir)), Some(old));
        std::fs::write(&new, "").unwrap();
        assert_eq!(find_helper(&s, Some(&dir)), Some(new.clone()));
        assert_eq!(find_helper(&s, None), None);
        // the path of the settings is for debug builds only
        let own = dir.join("own");
        std::fs::write(&own, "").unwrap();
        s.helper_path = own.to_string_lossy().into_owned();
        let want = if cfg!(debug_assertions) { own } else { new };
        assert_eq!(find_helper(&s, Some(&dir)), Some(want));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_demo_opens_and_its_rows_are_judged_by_the_axis() {
        let s = SdrSettings::default();
        let (mut src, mut run) = open(&s, &from(None), false).unwrap();
        let mut buf = vec![0.0f32; 4096];
        let t0 = Instant::now();
        let mut got = 0;
        while got < 20_000 && t0.elapsed().as_secs() < 10 {
            got += src.read(&mut buf);
        }
        assert!(got >= 20_000);
        // a row in the middle of a quiet stretch is on the first axis; the picture does not start over for it
        assert_eq!(
            run.row(1.0),
            Row::Accept {
                dial_hz: DEFAULT_DIAL_HZ,
                fresh: false
            }
        );
        run.set_dial(7_031_000.0, 0.0);
        let moved = |r: &SdrRun| {
            r.handle
                .axis_log()
                .iter()
                .find(|c| c.dial_hz == 7_031_000.0)
                .copied()
        };
        while moved(&run).is_none() && t0.elapsed().as_secs() < 10 {
            src.read(&mut buf);
        }
        let at = moved(&run).unwrap().audio_index as f64 / 8000.0;
        // a row that has the change in its window is dropped; one clear of it starts the picture over, once
        assert_eq!(run.row(at), Row::Drop);
        let later = at + 0.3;
        assert_eq!(
            run.row(later),
            Row::Accept {
                dial_hz: 7_031_000.0,
                fresh: true
            }
        );
        assert_eq!(
            run.row(later + 0.1),
            Row::Accept {
                dial_hz: 7_031_000.0,
                fresh: false
            }
        );
        assert_eq!(run.picture_dial_hz(), Some(7_031_000.0));
        assert_eq!(run.rows_dropped, 1);
    }
}
