//! The link to the radio (T40.5, M40): a helper thread reads the frequency, mode and PTT of the radio through Hamlib `rigctld` and the
//! window takes the last reading from a shared place (so the GUI thread never waits for the radio, and nothing here runs in the audio callback).
//! The thread is started only when the source "rigctld" or "flrig" is chosen in the settings; with the source off no socket is opened.
//! The source "n1mm" (FUNC2.3) is read the same way from the listener of `n1mm.rs`, and N1MM is asked to tune (`n1mm_tune.rs`).

use cw_rig::{FlrigClient, RigClient, RigError, RigState, RigctldClient, DIAL_FAR_HZ};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The time between two readings of the radio.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// The pause after a failed reading, before the next try (no loop without a pause).
pub const RETRY_PAUSE: Duration = Duration::from_secs(2);
/// A reading older than this many seconds is stale: the shown frequency is kept, but nothing may be tuned from it (T40.6).
pub const STALE_AFTER_S: f64 = 2.0;
/// The most the read-back after a tuning waits for the radio to report the new frequency.
pub const TUNE_READ_BACK: Duration = Duration::from_millis(1000);
/// The time after which a tuning without an outcome is given up (the window's side).
pub const TUNE_GIVE_UP: Duration = Duration::from_secs(3);
/// A request the radio did not take within this time is dropped: the radio never moves after the window has given up.
pub const TUNE_SEND_BY: Duration = Duration::from_millis(1500);
/// The least time between two tunings asked for with the key.
pub const TUNE_SPACING: Duration = Duration::from_secs(1);
/// The key sets the radio to a multiple of this, Hz (a radio that rounds to its step then still reads back what it was told).
pub const TUNE_STEP_HZ: f64 = 10.0;
/// A station whose radio frequency differs by more than this from the one it was first read on is not where the window thinks: the dial
/// has moved and the row of the station has not followed, Hz.
pub const STATION_DRIFT_HZ: f64 = 50.0;
/// The frequency of a station is remembered from a character not older than this, seconds.
const STATION_FRESH_S: f64 = 2.0;
/// The tolerance of the read-back, Hz (the radio may round to its step).
pub const TUNE_TOLERANCE_HZ: f64 = 1.0;
/// The same for a radio behind N1MM, whose packets have steps of 10 Hz.
pub const N1MM_TOLERANCE_HZ: f64 = 10.0;
/// The most the read-back waits for a packet of N1MM with the new frequency (less than [`TUNE_GIVE_UP`]).
pub const N1MM_READ_BACK: Duration = Duration::from_millis(2400);
/// The most a sleep of the thread lasts, so that it sees the end of the link soon.
const SLICE: Duration = Duration::from_millis(50);

/// How a way to the radio is read, and how a tuning through it is confirmed.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The pause after a failed reading.
    pub retry: Duration,
    /// The most the read-back after a tuning waits.
    pub read_back: Duration,
    /// How far from the target the frequency read back may be, Hz.
    pub tolerance_hz: f64,
}

impl Pace {
    /// A server that is asked (`rigctld`, `flrig`).
    pub(crate) const SERVER: Self = Self {
        retry: RETRY_PAUSE,
        read_back: TUNE_READ_BACK,
        tolerance_hz: TUNE_TOLERANCE_HZ,
    };
    /// The packets of N1MM: a reading is a look at memory, so a missing one needs no pause to spare a connection.
    const N1MM: Self = Self {
        retry: POLL_INTERVAL,
        read_back: N1MM_READ_BACK,
        tolerance_hz: N1MM_TOLERANCE_HZ,
    };
}

/// What the thread knows of the radio.
#[derive(Clone, Debug, Default)]
pub struct RigStatus {
    /// The last good reading.
    pub state: Option<RigState>,
    /// When it was read.
    pub read_at: Option<Instant>,
    /// Readings that failed since the link started.
    pub errors: u64,
    /// The last failure while there is no good reading after it (text).
    pub error: Option<String>,
    /// The outcome of the last tuning the operator asked for.
    pub tune: Option<TuneOutcome>,
}

/// What came of one request to tune the radio.
#[derive(Clone, Debug, PartialEq)]
pub struct TuneOutcome {
    /// The number [`RigLink::request_tune`] gave the request.
    pub id: u64,
    /// The frequency the radio reported after the setting (Hz), or why it did not tune.
    pub result: Result<f64, TuneFail>,
}

/// Why a tuning was not confirmed.
#[derive(Clone, Debug, PartialEq)]
pub enum TuneFail {
    /// The radio had begun to transmit: nothing was sent.
    Transmits,
    /// Nothing was sent, for this reason.
    NotSent(RigError),
    /// The command went out; the radio may have moved (text).
    Unconfirmed(String),
}

/// A tuning the operator asked for: its number, the frequency and when.
type Request = (u64, f64, Instant);

/// The helper thread that polls a `rigctld`. Dropping the link ends the thread (within a moment, without waiting for it).
pub struct RigLink {
    shared: Arc<Mutex<RigStatus>>,
    quit: Arc<AtomicBool>,
    requests: Sender<Request>,
    next_id: AtomicU64,
}

/// The one place that sets the frequency of the radio: only an explicit request of the operator gets here ([`RigLink::request_tune`]).
/// The transmit state is read again just before, and the frequency read back after (within the tolerance of `pace`).
fn do_tune(
    client: &mut dyn RigClient,
    target_hz: f64,
    asked: Instant,
    pace: Pace,
) -> Result<f64, TuneFail> {
    let before = client.poll().map_err(TuneFail::NotSent)?;
    match before.ptt {
        Some(false) => {}
        Some(true) => return Err(TuneFail::Transmits),
        None => {
            let why = RigError::Protocol("transmit state unknown".into());
            return Err(TuneFail::NotSent(why));
        }
    }
    // a slow or lost radio: the operator has been told, or is about to be, that nothing came of it
    if asked.elapsed() > TUNE_SEND_BY {
        return Err(TuneFail::NotSent(RigError::Timeout));
    }
    let lost = |e: RigError| TuneFail::Unconfirmed(e.to_string());
    client.set_freq(target_hz).map_err(lost)?;
    let end = Instant::now() + pace.read_back;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let st = client.poll().map_err(lost)?;
        if (st.freq_hz - target_hz).abs() <= pace.tolerance_hz {
            return Ok(st.freq_hz);
        }
        if Instant::now() >= end {
            let why = format!("read back {:.0} Hz", st.freq_hz);
            return Err(TuneFail::Unconfirmed(why));
        }
    }
}

/// A tuning asked for and waiting for the radio to confirm it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PendingTune {
    /// The number of the request ([`RigLink::request_tune`]).
    pub id: u64,
    /// What the tuning will do when the radio has confirmed it.
    pub plan: TunePlan,
    /// When it was asked for.
    pub since: Instant,
    /// Where the radio was, Hz.
    pub from_hz: f64,
    /// What the operator asked for.
    pub kind: TuneKind,
}

/// What a tuning is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TuneKind {
    /// A point of the waterfall, or a station of the queue.
    Here,
    /// The way back to where it stood before a jump (FUNC2.13).
    Back,
    /// A quiet place to call CQ (FUNC4.3).
    Place,
}

/// How a note of the radio is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteTone {
    /// It went as asked.
    Good,
    /// Something to act on.
    Warn,
    /// Neither.
    Plain,
}

impl NoteTone {
    /// The colour of the note.
    pub(crate) fn colour(self, theme: &crate::theme::Theme) -> egui::Color32 {
        match self {
            NoteTone::Good => theme.ok,
            NoteTone::Warn => theme.warn,
            NoteTone::Plain => theme.text,
        }
    }
}

/// The station the radio is on after a tuning from the queue, until the radio leaves it (FUNC2.9).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OnRadio {
    /// The station.
    pub station: TunedStation,
    /// When the radio got there.
    pub since: Instant,
    /// The newest result of the check, `None` before the first.
    pub verdict: Option<cw_lang::tunecheck::Verdict>,
    /// How many other stations it has answered since.
    pub others: usize,
}

/// The next station as it is told apart from another: the epoch and the channel of the Radar, and the callsign.
pub(crate) type NextKey = (u32, u32, String);

/// A next station that has just changed is no target for this long: the key was meant for the one before it (FUNC2.8).
pub const TARGET_SHOWN: Duration = Duration::from_millis(500);

/// The station the key last went to, for the note of the window and the check after the tuning.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TunedStation {
    /// Its place in the Radar: the epoch and the channel.
    pub key: (u32, u32),
    /// Its radio frequency, Hz.
    pub rf_hz: f64,
    /// The tone it is on after the tuning, Hz.
    pub tone_hz: f64,
    /// The group of the proposal (`window`, `prepare`, `watch`).
    pub reason: &'static str,
    /// Its callsign, empty when it has none.
    pub name: String,
    /// The frequency the radio was set to, Hz.
    pub target_hz: f64,
    /// When the key was pressed.
    pub at: Instant,
}

/// The change of the frequency that is written to the session log as a new record, Hz.
pub const RIG_LOG_STEP_HZ: f64 = 100.0;
/// How long a note of the radio stays in the status bar.
pub const RIG_NOTE_SHOWN: Duration = Duration::from_secs(6);

/// Why the window does not tune the radio (the operator is told, nothing is sent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneRefusal {
    /// The setting "a click may tune the radio" is off.
    Off,
    /// No radio is connected (the source is off or typed in).
    NoRadio,
    /// There is no reading, or it is stale.
    Stale,
    /// The radio is transmitting.
    Transmitting,
    /// The radio does not say whether it transmits.
    PttUnknown,
    /// The target is not a frequency the radio may be set to, or the mode has no rule.
    OutOfRange,
    /// The next station has just changed ([`TARGET_SHOWN`]).
    JustChanged,
    /// The place to call CQ has just changed (FUNC4.3).
    PlaceChanged,
    /// The place to call CQ is not in a CW segment (FUNC4.3).
    PlaceSegment,
    /// The place to call CQ is on another band than the radio (FUNC4.3).
    PlaceBand,
    /// The queue names no station.
    NoTarget,
    /// The station is not heard now: not read for a while, its channel closed, or the dial moved away from it.
    NotHeard,
    /// The queue is not on the screen, so the operator does not see where the radio would go.
    Hidden,
    /// A file is played: its stations are not on the air.
    Playing,
    /// The station is outside the amateur bands.
    OutsideBands,
    /// The station is on another band than the radio.
    OtherBand,
    /// The last tuning was asked for less than [`TUNE_SPACING`] ago.
    TooSoon,
    /// The radio has not gone to a station of the queue, so there is no place to come back to (FUNC2.13).
    NoHome,
    /// That place is on another band than the radio.
    HomeBand,
    /// That place is not on the screen.
    HomeHidden,
    /// The radio is behind N1MM, and N1MM has no link to it.
    N1mmNoRadio,
}

impl TuneRefusal {
    /// The note of the status bar.
    pub(crate) fn text(self) -> &'static str {
        use crate::strings::s as txt;
        match self {
            TuneRefusal::Off => txt().rig_refuse_off,
            TuneRefusal::NoRadio => txt().rig_refuse_source,
            TuneRefusal::Stale => txt().rig_refuse_stale,
            TuneRefusal::Transmitting => txt().rig_refuse_tx,
            TuneRefusal::PttUnknown => txt().rig_refuse_ptt,
            TuneRefusal::OutOfRange => txt().rig_refuse_range,
            TuneRefusal::NoTarget => txt().rig_refuse_target,
            TuneRefusal::JustChanged => txt().rig_refuse_changed,
            TuneRefusal::PlaceChanged => txt().cq_changed,
            TuneRefusal::PlaceSegment => txt().cq_refuse_segment,
            TuneRefusal::PlaceBand => txt().cq_refuse_band,
            TuneRefusal::NotHeard => txt().rig_refuse_heard,
            TuneRefusal::Hidden => txt().rig_refuse_hidden,
            TuneRefusal::Playing => txt().rig_refuse_file,
            TuneRefusal::OutsideBands => txt().rig_refuse_band,
            TuneRefusal::OtherBand => txt().rig_refuse_other_band,
            TuneRefusal::TooSoon => txt().rig_refuse_soon,
            TuneRefusal::NoHome => txt().rig_refuse_home,
            TuneRefusal::HomeBand => txt().rig_refuse_home_band,
            TuneRefusal::HomeHidden => txt().rig_refuse_home_hidden,
            TuneRefusal::N1mmNoRadio => txt().rig_refuse_n1mm_radio,
        }
    }
}

/// What a tuning will do: the frequency to set and the shift of every tone it causes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TunePlan {
    /// The frequency the radio is set to, Hz.
    pub target_hz: f64,
    /// By how much every audio tone moves when the radio is there, Hz (the station clicked goes to the pitch).
    pub shift_audio_hz: f64,
}

/// The part of the rules that asks only about the radio: the fresh reading of one that is known not to transmit.
pub(crate) fn ready(
    enabled: bool,
    connected: bool,
    reading: Option<RigReading>,
) -> Result<RigReading, TuneRefusal> {
    if !enabled {
        return Err(TuneRefusal::Off);
    }
    if !connected {
        return Err(TuneRefusal::NoRadio);
    }
    let r = reading.filter(|r| !r.stale()).ok_or(TuneRefusal::Stale)?;
    match r.state.ptt {
        Some(true) => Err(TuneRefusal::Transmitting),
        None => Err(TuneRefusal::PttUnknown),
        Some(false) => Ok(r),
    }
}

/// What setting the radio in `state` to `target_hz` does to the tones.
pub(crate) fn plan_to(state: &RigState, target_hz: f64) -> TunePlan {
    let s = match state.mode {
        cw_rig::RigMode::CwR | cw_rig::RigMode::Lsb => -1.0,
        _ => 1.0,
    };
    TunePlan {
        target_hz,
        shift_audio_hz: -s * (target_hz - state.freq_hz),
    }
}

/// The rules for a station at the radio frequency `rf_hz` (FUNC2.7), after those of the radio itself: in an amateur band, and in the one
/// the radio listens to unless `other_bands`. The station lands at the pitch.
pub fn plan_station(
    state: &RigState,
    rf_hz: f64,
    conv: &cw_rig::Convention,
    other_bands: bool,
) -> Result<TunePlan, TuneRefusal> {
    let band = cw_iq::info::band_name(rf_hz).ok_or(TuneRefusal::OutsideBands)?;
    let here = cw_rig::audio_to_rf(state, conv.pitch_hz, conv)
        .map_err(|_| TuneRefusal::OutOfRange)
        .map(cw_iq::info::band_name)?;
    if !other_bands && here != Some(band) {
        return Err(TuneRefusal::OtherBand);
    }
    let tone = radio_tone_of_rf(state, conv, rf_hz).ok_or(TuneRefusal::OutOfRange)?;
    let target = cw_rig::tune_target(state, tone, conv).map_err(|_| TuneRefusal::OutOfRange)?;
    Ok(plan_to(
        state,
        (target / TUNE_STEP_HZ).round() * TUNE_STEP_HZ,
    ))
}

/// The rules of "Tune the radio here" (T40.6, `docs/tasks/M40-radio.md`, security): a pure function of what the window knows.
/// `enabled` is the setting, `connected` says a radio (not a typed frequency) is the source.
pub fn plan_tune(
    enabled: bool,
    connected: bool,
    reading: Option<RigReading>,
    audio_hz: f64,
    conv: &cw_rig::Convention,
) -> Result<TunePlan, TuneRefusal> {
    let r = ready(enabled, connected, reading)?;
    let target_hz =
        cw_rig::tune_target(&r.state, audio_hz, conv).map_err(|_| TuneRefusal::OutOfRange)?;
    Ok(plan_to(&r.state, target_hz))
}

impl RigStatus {
    /// The frequency that a tuning read back is where the radio is, also when the next poll fails. The time of the reading stays: the rest of the
    /// state is as old as before.
    fn note_read_back(&mut self, result: &Result<f64, TuneFail>) {
        if let (Ok(f), Some(state)) = (result, &mut self.state) {
            state.freq_hz = *f;
        }
    }
}

impl RigLink {
    /// Starts reading the radio at `addr` (`host:port` of a `rigctld`, or of an `flrig` when `flrig` is set).
    pub fn start(addr: &str, flrig: bool) -> Self {
        if flrig {
            Self::with_client(Box::new(FlrigClient::new(addr)), Pace::SERVER)
        } else {
            Self::with_client(Box::new(RigctldClient::new(addr)), Pace::SERVER)
        }
    }

    /// Starts reading the radio through `client` at its `pace`.
    pub fn with_client(mut client: Box<dyn RigClient + Send>, pace: Pace) -> Self {
        let shared = Arc::new(Mutex::new(RigStatus::default()));
        let quit = Arc::new(AtomicBool::new(false));
        let (s2, q2) = (shared.clone(), quit.clone());
        let (requests, rx) = channel::<Request>();
        std::thread::spawn(move || {
            while !q2.load(Ordering::Relaxed) {
                // a request of the operator goes first; nothing else in this thread sets the frequency
                while let Ok((id, target, asked)) = rx.try_recv() {
                    let result = do_tune(client.as_mut(), target, asked, pace);
                    if let Ok(mut s) = s2.lock() {
                        s.note_read_back(&result);
                        s.tune = Some(TuneOutcome { id, result });
                    }
                }
                let wait = match client.poll() {
                    Ok(state) => {
                        if let Ok(mut s) = s2.lock() {
                            s.state = Some(state);
                            s.read_at = Some(Instant::now());
                            s.error = None;
                        }
                        POLL_INTERVAL
                    }
                    Err(e) => {
                        if let Ok(mut s) = s2.lock() {
                            s.errors += 1;
                            s.error = Some(e.to_string());
                        }
                        pace.retry
                    }
                };
                let end = Instant::now() + wait;
                while Instant::now() < end && !q2.load(Ordering::Relaxed) {
                    // wait for the next reading, or for a request that must not wait for it
                    if let Ok((id, target, asked)) = rx.recv_timeout(SLICE) {
                        let result = do_tune(client.as_mut(), target, asked, pace);
                        if let Ok(mut s) = s2.lock() {
                            s.note_read_back(&result);
                            s.tune = Some(TuneOutcome { id, result });
                        }
                        break;
                    }
                }
            }
        });
        RigLink {
            shared,
            quit,
            requests,
            next_id: AtomicU64::new(1),
        }
    }

    /// Asks the thread to set the radio to `target_hz`; the outcome comes in [`RigStatus::tune`] with the number returned here. Only the
    /// operator's action calls this (the caller has applied [`plan_tune`] first).
    pub fn request_tune(&self, target_hz: f64) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let _ = self.requests.send((id, target_hz, Instant::now()));
        id
    }

    /// The state the thread has now.
    pub fn status(&self) -> RigStatus {
        self.shared.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for RigLink {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
    }
}

/// A frequency of the radio as the window uses it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigReading {
    /// The radio's state (a typed frequency has the CW mode and no PTT).
    pub state: RigState,
    /// How old the reading is, seconds (0 for a typed frequency).
    pub age_s: f64,
    /// The frequency was typed by the operator, not read from a radio.
    pub typed: bool,
}

impl RigReading {
    /// The reading is too old for anything to be tuned from it.
    pub fn stale(&self) -> bool {
        self.age_s > STALE_AFTER_S
    }
}

/// Whether the radio says the operator transmits, for the gate of T40.9: a live sound-card capture, a fresh reading of a real radio (not a typed
/// frequency) and its PTT on. Anything else, a stale reading or an unknown PTT included, is "not transmitting".
pub(crate) fn operator_transmits(live: bool, reading: Option<RigReading>) -> bool {
    live && reading.is_some_and(|r| !r.typed && !r.stale() && r.state.ptt == Some(true))
}

impl crate::app::CwApp {
    /// Keeps the link to the radio as the settings say: a thread for the source `rigctld` (a new one when the address changes), none
    /// otherwise (so no socket is opened with the source off). Once per frame.
    pub(crate) fn sync_rig(&mut self, ctx: &egui::Context) {
        self.sync_n1mm();
        self.follow_n1mm();
        self.link_radio();
        self.follow_radio();
        self.check_step();
        self.here_step();
        self.home_step();
        self.sdr_follow_step();
        self.log_rig();
        self.ears_step(ctx);
        self.cq_listen_step();
        if self.rig_pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.rig.is_some() || self.extra.n1mm_enabled {
            // the bar shows the frequency of the radio (and the settings the packets of N1MM): look again at the pace of the readings
            ctx.request_repaint_after(POLL_INTERVAL);
        }
    }

    /// The link to the radio the settings name, a new one when that is another radio. Also while the window is hidden: the transmit gate needs it.
    pub(crate) fn link_radio(&mut self) {
        // the key holds the kind and the address: a change of either starts a new thread
        let want = match self.extra.rig_source.as_str() {
            "rigctld" => Some(format!("rigctld {}", self.extra.rig_addr)),
            "flrig" => Some(format!("flrig {}", self.extra.rig_flrig_addr)),
            // no listener, no thread; the other radio of N1MM is another radio
            "n1mm" if self.n1mm.is_some() => Some(self.n1mm_radio_key()),
            _ => None,
        };
        if want != self.rig_for {
            self.rig = want.as_deref().and_then(|k| match k.split_once(' ') {
                Some(("n1mm", a)) => {
                    let n1mm = self.n1mm.as_ref()?;
                    let nr = a.rsplit(' ').next().and_then(|n| n.parse().ok());
                    let client = n1mm.client(nr.unwrap_or_default());
                    Some(RigLink::with_client(Box::new(client), Pace::N1MM))
                }
                Some(("flrig", a)) => Some(RigLink::start(a, true)),
                Some((_, a)) => Some(RigLink::start(a, false)),
                None => None,
            });
            if self.rig_pending.is_some() && self.extra.rig_source == "n1mm" {
                let t = crate::strings::s();
                self.rig_note = Some((t.rig_n1mm_changed.to_string(), Instant::now()));
            }
            self.rig_for = want;
            self.forget_radio();
            // nothing of the radio before is true for this one
            (self.rig_pending, self.rig_doubt, self.home) = (None, None, None);
            (self.rig_station, self.tune_before) = (None, (None, None));
            self.doubt_jump = false;
            self.dial.forget();
            (self.doubt_place, self.cq.tuned_hz) = (None, None);
        }
        if self.rig.is_none() {
            self.rig_pending = None;
        }
    }

    /// The tone that is decoded, Hz: that of the CW signal, or the mark in RTTY. With several signals there is no such tone (the field of the
    /// tone is off and keeps an old value): the listening tone.
    pub(crate) fn decoded_tone_hz(&self) -> f64 {
        if self.extra.rtty_enabled {
            self.extra.rtty.mark_hz()
        } else if self.mode == crate::settings::ModeChoice::Multi {
            crate::sdr_ui::SDR_LISTEN_TONE_HZ
        } else {
            self.freq_hz
        }
    }

    /// Whether an SDR receives in the receiver mode: its dial is then the frequency source of the window (the source "SDR", T44.13).
    pub(crate) fn sdr_receiving(&self) -> bool {
        self.sdr.is_some() && self.extra.sdr.mode == crate::sdr::MODE_RECEIVER
    }

    /// Whether the SDR dial follows the radio (the SDR as a panadapter of the radio, T44.13): the setting is on, an SDR receives and a link to a
    /// radio is configured.
    pub(crate) fn sdr_follows(&self) -> bool {
        self.extra.sdr.follow_rig && self.sdr_receiving() && self.rig.is_some()
    }

    /// The frequency the window works with: the SDR's own (the dial plus the listening tone, as a radio shows the signal it plays at the
    /// pitch; the PTT from a radio read live, if one is linked) while an SDR receives, else the radio's.
    pub(crate) fn rig_reading(&self) -> Option<RigReading> {
        if !self.sdr_receiving() {
            return self.radio_reading();
        }
        let run = self.sdr.as_ref()?;
        let radio = self.radio_reading().filter(|r| !r.typed && !r.stale());
        Some(RigReading {
            state: RigState {
                freq_hz: run.handle.dial_hz() + crate::sdr_ui::SDR_LISTEN_TONE_HZ,
                mode: cw_rig::RigMode::Cw,
                ptt: radio.and_then(|r| r.state.ptt),
            },
            age_s: 0.0,
            typed: radio.is_none(),
        })
    }

    /// The frequency of the radio now: the typed one, the last reading of `rigctld`, or none (an SDR is not asked).
    pub(crate) fn radio_reading(&self) -> Option<RigReading> {
        match self.extra.rig_source.as_str() {
            "manual" if self.extra.rig_manual_hz > 0.0 => Some(RigReading {
                state: RigState {
                    freq_hz: self.extra.rig_manual_hz,
                    mode: cw_rig::RigMode::Cw,
                    ptt: None,
                },
                age_s: 0.0,
                typed: true,
            }),
            "rigctld" | "flrig" | "n1mm" => {
                let st = self.rig.as_ref()?.status();
                Some(RigReading {
                    state: st.state?,
                    age_s: st.read_at?.elapsed().as_secs_f64(),
                    typed: false,
                })
            }
            _ => None,
        }
    }

    /// The note of the check while it is shown and nothing newer stands before it. It comes by itself, not as the answer to a key: an
    /// alarm goes before it where there is room for one of them only.
    pub(crate) fn check_note_now(&self) -> Option<(String, NoteTone)> {
        let refused = self
            .rig_note
            .as_ref()
            .is_some_and(|n| n.1.elapsed() < RIG_NOTE_SHOWN);
        self.check_note
            .as_ref()
            .filter(|n| n.2.elapsed() < RIG_NOTE_SHOWN && !refused && self.rig_pending.is_none())
            .map(|n| (n.0.clone(), n.1))
    }

    /// What the last action on the radio came to, for as long as it is shown, and whether it is a warning: the tuning that waits for the
    /// radio, a refusal or failure, or the station the key went to.
    pub(crate) fn rig_note_text(&self) -> Option<(String, NoteTone)> {
        use crate::strings::{fill, s as txt};
        let station = self
            .rig_station
            .as_ref()
            .filter(|s| s.at.elapsed() < RIG_NOTE_SHOWN);
        if let Some(p) = self.rig_pending.filter(|p| p.kind == TuneKind::Back) {
            let to = crate::home::home_text(Some(&khz_text(p.plan.target_hz)));
            return Some((format!("{} {to}", txt().rig_tuning), NoteTone::Good));
        }
        if let Some(p) = self.rig_pending {
            let name = station.map_or(format!(" {}", khz_text(p.plan.target_hz)), |s| {
                format!(" {} {}", s.name, khz_text(s.target_hz))
            });
            return Some((format!("{}{name}", txt().rig_tuning), NoteTone::Good));
        }
        if let Some((note, _)) = self
            .rig_note
            .as_ref()
            .filter(|(_, at)| at.elapsed() < RIG_NOTE_SHOWN)
        {
            return Some((note.clone(), NoteTone::Warn));
        }
        if let Some((note, tone)) = self.check_note_now() {
            return Some((note, tone));
        }
        station.map(|s| {
            let qrg = fill(txt().rig_status_qrg, &[&khz_text(s.target_hz), ""]);
            // the bar has no room for both, and with split on the station is called somewhere else
            let split = match self.extra.rig_source.as_str() {
                "n1mm" => self.n1mm_radio_words().1,
                _ => None,
            };
            let split = split.map_or(String::new(), |f| format!(" · split {}", khz_text(f)));
            let note = format!("{} · {}{split}", s.name, qrg.trim_end());
            (note, NoteTone::Good)
        })
    }

    /// What the radio says now, as one text (the tab "Radio" and the bar): the frequency and mode, "TX" while it transmits, or why there is none.
    pub(crate) fn rig_status_text(&self) -> String {
        use crate::strings::{fill, s as txt};
        if let Some((note, _)) = self.rig_note_text() {
            return note;
        }
        match self.rig_reading() {
            Some(r) => {
                let mode = match r.state.mode {
                    cw_rig::RigMode::Cw => "CW",
                    cw_rig::RigMode::CwR => "CW-R",
                    cw_rig::RigMode::Usb => "USB",
                    cw_rig::RigMode::Lsb => "LSB",
                    cw_rig::RigMode::Other => "",
                };
                let (name, split) = match self.extra.rig_source.as_str() {
                    "n1mm" if !self.sdr_receiving() => self.n1mm_radio_words(),
                    _ => (None, None),
                };
                let mode = if self.sdr_receiving() {
                    "SDR"
                } else if let Some(n) = name.as_deref().filter(|_| mode.is_empty()) {
                    n
                } else {
                    mode
                };
                // of an SDR it is the signal that is decoded (T67.33b), as in its strip; the reading keeps the dial and the tone of 600 Hz
                let hz = match self.sdr.as_ref().filter(|_| self.sdr_receiving()) {
                    Some(run) => {
                        crate::sdr::rf_of_tone(run.handle.dial_hz(), self.decoded_tone_hz())
                    }
                    None => r.state.freq_hz,
                };
                let mut t = fill(txt().rig_status_qrg, &[&khz_text(hz), mode]);
                if r.stale() {
                    t = fill(txt().rig_status_stale, &[&t]);
                    // why: N1MM is silent, or sends something else
                    let why = self.n1mm_status_text().filter(|w| w.1);
                    if let Some((why, _)) = why.filter(|_| self.extra.rig_source == "n1mm") {
                        t = format!("{t} · {why}");
                    }
                } else if r.state.ptt == Some(true) {
                    t = format!("{t} · {}", txt().rig_status_tx);
                }
                match split.filter(|_| !r.stale()) {
                    Some(tx) => format!("{t} · split {}", khz_text(tx)),
                    None => t,
                }
            }
            None => match self.extra.rig_source.as_str() {
                "rigctld" | "flrig" => txt().rig_status_error.to_string(),
                "n1mm" => self.n1mm_status_text().map_or(String::new(), |t| t.0),
                _ => String::new(),
            },
        }
    }

    /// The radio's frequency at a tick of the axis, when the setting asks for it and the QRG is fresh; else the axis has its audio labels.
    pub(crate) fn rig_axis_hz(&self, audio_hz: f64) -> Option<f64> {
        if !self.extra.rig_axis_rf {
            return None;
        }
        // a stopped picture has the frequencies of its own time (FUNC8.5), whatever the radio does now
        if self.state.past.is_some() {
            return self.axis_then()?.rf(audio_hz);
        }
        // while a tuning waits for the radio the axis stays in audio: never an old RF axis with the new frequency
        if self.rig_pending.is_some() {
            return None;
        }
        let r = self.rig_reading().filter(|r| !r.stale())?;
        cw_rig::audio_to_rf(&r.state, audio_hz, &self.rig_convention()).ok()
    }

    /// "Tune radio here" (T40.6): only the operator's action gets here (the menu of the waterfall). The rules of [`plan_tune`] decide; a
    /// refusal is a note in the status bar and nothing is sent. The radio is set by the link's thread; the confirmation is taken in
    /// [`CwApp::sync_rig`].
    /// Whether the radio was asked.
    pub(crate) fn rig_tune_here(&mut self, audio_hz: f64) -> bool {
        if self.rig_pending.is_some() {
            return false;
        }
        let connected = self.rig_connected();
        let reading = self.radio_reading();
        let conv = self.radio_convention();
        // with an SDR in front of the radio the click is on the SDR's axis: the tone of the radio's axis that has the same signal
        let audio_hz = match (self.sdr_follows(), self.sdr.as_ref(), reading) {
            (true, Some(run), Some(r)) => {
                let rf = run.handle.dial_hz() + audio_hz;
                radio_tone_of_rf(&r.state, &conv, rf).unwrap_or(audio_hz)
            }
            _ => audio_hz,
        };
        let plan = plan_tune(self.extra.rig_tune, connected, reading, audio_hz, &conv);
        self.start_tune(plan, TuneKind::Here);
        self.rig_pending.is_some()
    }

    /// Whether a radio (not a typed frequency) is the source.
    pub(crate) fn rig_connected(&self) -> bool {
        self.rig.is_some() && matches!(self.extra.rig_source.as_str(), "rigctld" | "flrig" | "n1mm")
    }

    /// Asks the link for a tuning that the rules allow, or says why not. Reached from the operator's four actions only: the menu of the
    /// waterfall ([`CwApp::rig_tune_here`]), the key of the next station ([`CwApp::rig_tune_next`]), the key of the way back
    /// ([`CwApp::rig_tune_back`]) and that of the place to call CQ ([`CwApp::rig_tune_place`]).
    pub(crate) fn start_tune(&mut self, plan: Result<TunePlan, TuneRefusal>, kind: TuneKind) {
        // the tones of a file have nothing to do with the dial of the radio
        let plan = match plan {
            Ok(_) if self.rx_inputs().file => Err(TuneRefusal::Playing),
            Ok(_) if self.n1mm_without_radio() => Err(TuneRefusal::N1mmNoRadio),
            // N1MM has not said yet where the tuning before this one left the radio
            Ok(_) if self.rig_doubt.is_some() && self.extra.rig_source == "n1mm" => {
                Err(TuneRefusal::Stale)
            }
            p => p,
        };
        let from_hz = self.radio_reading().map(|r| r.state.freq_hz);
        match plan {
            Err(why) => {
                self.rig_note = Some((why.text().to_string(), Instant::now()));
            }
            Ok(plan) => {
                if let Some(link) = &self.rig {
                    let id = link.request_tune(plan.target_hz);
                    let since = Instant::now();
                    let from_hz = from_hz.unwrap_or(plan.target_hz);
                    self.rig_asked = Some(since);
                    // a tuning that fails gives them back
                    self.tune_before = (self.state.tune_check.take(), self.rig_station.take());
                    self.check_note = None;
                    self.rig_note = None;
                    self.rig_pending = Some(PendingTune {
                        id,
                        plan,
                        since,
                        from_hz,
                        kind,
                    });
                    self.rig_doubt = None;
                }
            }
        }
    }

    /// `Ctrl+Enter` (FUNC2.7): the radio goes to the station the queue of the Contest area names as the next one. Only the key gets here;
    /// one press is at most one command to the radio. The button of the card of the next stations is the same action. `shown` says whether the last frame drew the queue.
    pub(crate) fn rig_tune_next(&mut self, shown: bool) {
        if self.rig_pending.is_some() {
            return;
        }
        // where there is no queue, somebody who does not tune from here at all is not told anything
        if !shown && !self.extra.rig_tune {
            return;
        }
        let plan = self.plan_next(shown);
        self.start_tune(
            plan.as_ref().map(|(p, _)| *p).map_err(|e| *e),
            TuneKind::Here,
        );
        if let (Ok((_, station)), true) = (plan, self.rig_pending.is_some()) {
            self.rig_station = Some(station);
        }
    }

    /// Whether the button of the card was clicked, for the station that is still the next one and only just now: a click is never kept for later or
    /// for another station.
    pub(crate) fn take_tune_click(&mut self) -> bool {
        let Some((epoch, channel, at)) = self.tune_clicked.take() else {
            return false;
        };
        let queue = self.state.sap.queue().view();
        if at.elapsed() < TARGET_SHOWN
            && (queue.epoch, queue.next_station()) == (epoch, Some(channel))
        {
            return true;
        }
        self.rig_note = Some((TuneRefusal::JustChanged.text().into(), Instant::now()));
        false
    }

    fn plan_next(&self, shown: bool) -> Result<(TunePlan, TunedStation), TuneRefusal> {
        let r = ready(
            self.extra.rig_tune,
            self.rig_connected(),
            self.radio_reading(),
        )?;
        if self.rig_asked.is_some_and(|t| t.elapsed() < TUNE_SPACING) {
            return Err(TuneRefusal::TooSoon);
        }
        if !shown {
            return Err(TuneRefusal::Hidden);
        }
        // the queue moved on under the finger of the operator
        if self
            .next_drawn
            .as_ref()
            .is_some_and(|n| n.1.is_some_and(|t| t.elapsed() < TARGET_SHOWN))
        {
            return Err(TuneRefusal::JustChanged);
        }
        let row = self.next_station()?;
        let far = crate::ears::is_far(row.channel);
        let rf = if far {
            // the SDR in the background has the frequency itself, wherever the radio is (FUNC2.12)
            self.ears_rf(row.channel).ok_or(TuneRefusal::NotHeard)?
        } else {
            // the axis of the window can be the one of an SDR: through the radio frequency to the radio's own axis
            let shown = self.rig_reading().ok_or(TuneRefusal::Stale)?;
            let rf = cw_rig::audio_to_rf(&shown.state, row.freq_hz, &self.rig_convention())
                .map_err(|_| TuneRefusal::OutOfRange)?;
            // a station does not move: another frequency than the one it was read on means that the dial has, and the row has not followed
            if !self
                .rig_heard
                .get(&(self.state.radar.epoch(), row.channel))
                .is_some_and(|f| (f - rf).abs() <= STATION_DRIFT_HZ)
            {
                return Err(TuneRefusal::NotHeard);
            }
            rf
        };
        let mut plan = plan_station(&r.state, rf, &self.radio_convention(), false)?;
        if self.sdr_receiving() {
            // the tones are the SDR's: they move with its dial, not with the radio
            plan.shift_audio_hz = 0.0;
        }
        let tone_hz = if self.sdr_follows() {
            crate::sdr_ui::SDR_LISTEN_TONE_HZ
        } else if far {
            self.extra.rig_pitch_hz
        } else {
            row.freq_hz + plan.shift_audio_hz
        };
        let reason = match cw_lang::sap::score_row(&row, &self.extra.sap_profile()).group {
            cw_lang::sap::Group::Window => "window",
            cw_lang::sap::Group::Prepare => "prepare",
            cw_lang::sap::Group::Watch => "watch",
        };
        let station = TunedStation {
            key: (self.state.radar.epoch(), row.channel),
            rf_hz: rf,
            tone_hz,
            reason,
            name: row.call.map_or(String::new(), |c| c.text),
            target_hz: plan.target_hz,
            at: Instant::now(),
        };
        Ok((plan, station))
    }

    /// Notes when the next station became another one (once per frame, from [`CwApp::radar_frame`]).
    pub(crate) fn note_next(&mut self, rows: &[cw_lang::radar::RadarRow]) {
        let queue = self.state.sap.queue().view();
        let by_hand = std::mem::take(&mut self.next_by_hand);
        let key = queue.next_station().map(|c| {
            let call = rows
                .iter()
                .find(|r| r.channel == c)
                .and_then(|r| r.call.as_ref())
                .map_or(String::new(), |c| c.text.clone());
            (queue.epoch, c, call)
        });
        // a letter of the callsign that flickers is no other station
        let same = |a: &NextKey, b: &NextKey| {
            (a.0, a.1) == (b.0, b.1)
                && cw_core::score::edit_distance(a.2.as_bytes(), b.2.as_bytes()) <= 1
        };
        self.next_drawn = match (key, self.next_drawn.take()) {
            (Some(k), Some((old, since))) if same(&k, &old) => Some((k, since)),
            (Some(k), _) => Some((k, (!by_hand).then(Instant::now))),
            (None, _) => None,
        };
    }

    /// The radio is on the station the key went to: from now on the text there says whether it is that station (FUNC2.8).
    pub(crate) fn start_check(&mut self) {
        self.tune_before = (None, None);
        // the menu of the waterfall can move the radio a little on the same station: whether it left it `here_step` sees
        let Some(s) = self.rig_station.clone() else {
            return;
        };
        self.check_told = None;
        self.leave_radio();
        self.state
            .sap
            .set_here(s.key.0, s.key.1, s.tone_hz, &s.name);
        self.on_radio = Some(OnRadio {
            station: s.clone(),
            since: Instant::now(),
            verdict: None,
            others: 0,
        });
        if s.name.is_empty() {
            return;
        }
        let check = cw_lang::tunecheck::TuneCheck::new(&s.name, self.state.stream_time_s);
        self.state.tune_check = Some((check, s.tone_hz));
    }

    /// The radio goes away from the station it is on, which leaves the queue for a while.
    pub(crate) fn leave_radio(&mut self) {
        use cw_lang::tunecheck::Verdict;
        if let Some(o) = self.on_radio.take() {
            let gone = matches!(o.verdict, Some(Verdict::Other(_) | Verdict::Silence));
            let now = self.state.stream_time_s;
            self.state.sap.leave_here(now, gone);
        }
    }

    /// Nothing is known any more of where the radio is: no station is left out for it.
    fn forget_radio(&mut self) {
        if self.on_radio.take().is_some() {
            self.state.sap.forget_here();
        }
    }

    /// Whether the radio is not where the station `s` is. An old reading says nothing.
    fn radio_left(&self, s: &TunedStation) -> bool {
        self.radio_reading()
            .filter(|r| !r.stale())
            .is_some_and(|r| (r.state.freq_hz - s.target_hz).abs() > STATION_DRIFT_HZ)
    }

    /// Whether the radio, or what is heard at the tone, is not where the station `s` is: the dial of an SDR moves without the radio.
    fn left_station(&self, s: &TunedStation) -> bool {
        let tone_left = self
            .rig_reading()
            .filter(|r| !r.stale())
            .and_then(|r| cw_rig::audio_to_rf(&r.state, s.tone_hz, &self.rig_convention()).ok())
            .is_some_and(|f| (f - s.rf_hz).abs() > STATION_DRIFT_HZ);
        self.radio_left(s) || tone_left
    }

    /// Once per frame: whether the radio is still on the station it was tuned to.
    fn here_step(&mut self) {
        if self.worker.is_none() {
            self.forget_radio();
        }
        // the reading of the radio can be one poll behind the outcome of the tuning
        let left = self.rig_pending.is_none()
            && self.on_radio.as_ref().is_some_and(|o| {
                o.since.elapsed().as_secs_f64() > cw_lang::tunecheck::SETTLE_S
                    && self.radio_left(&o.station)
            });
        if left {
            self.leave_radio();
        }
    }

    /// The radio frequency of a tone of the window as text, kHz; `None` without a fresh reading.
    pub(crate) fn tone_khz(&self, audio_hz: f64) -> Option<String> {
        self.tone_rf(audio_hz).map(khz_text)
    }

    /// The radio frequency of a tone, Hz; `None` without a frequency of the radio.
    pub(crate) fn tone_rf(&self, audio_hz: f64) -> Option<f64> {
        let r = self.rig_reading().filter(|r| !r.stale())?;
        cw_rig::audio_to_rf(&r.state, audio_hz, &self.rig_convention()).ok()
    }

    /// Where the radio is, for the card of the next stations; `None` without a connected radio.
    pub(crate) fn here_line(&self) -> Option<crate::next_ui::HereLine> {
        use crate::strings::{fill, s as txt};
        use cw_lang::tunecheck::{Verdict, BESIEGED_AFTER};
        if !self.rig_connected() {
            return None;
        }
        let Some(o) = &self.on_radio else {
            let khz = self
                .radio_reading()
                .filter(|r| !r.stale())
                .map_or("\u{2013}".into(), |r| khz_text(r.state.freq_hz));
            return Some(crate::next_ui::HereLine {
                name: String::new(),
                khz,
                word: String::new(),
                tone: NoteTone::Plain,
                sdr_off: self.ears_lost(),
                home: self.home_khz(),
            });
        };
        // a radio that does not answer: nothing is said of where it is now
        if self.radio_reading().is_none_or(|r| r.stale()) {
            return Some(crate::next_ui::HereLine {
                name: o.station.name.clone(),
                khz: "\u{2013}".into(),
                word: txt().rig_refuse_stale.to_string(),
                tone: NoteTone::Warn,
                sdr_off: self.ears_lost(),
                home: self.home_khz(),
            });
        }
        let besieged = o.others >= BESIEGED_AFTER;
        let (word, tone) = match &o.verdict {
            None | Some(Verdict::Checking) if self.state.tune_check.is_some() => {
                (txt().here_checking.to_string(), NoteTone::Plain)
            }
            None | Some(Verdict::Checking) => (String::new(), NoteTone::Plain),
            Some(Verdict::Target) => {
                let mut t = format!("\u{2713} {}", txt().here_target);
                if besieged {
                    let n = o.others.to_string();
                    t = format!("{t} · \u{26a0} {}", fill(txt().here_busy, &[&n]));
                }
                // it is the right one, but it works others: time to think of going on
                let tone = if besieged {
                    NoteTone::Warn
                } else {
                    NoteTone::Good
                };
                (t, tone)
            }
            Some(Verdict::Other(who)) => {
                let who = fill(txt().here_other_who, &[who]);
                let t = format!("\u{2715} {}: {who}", txt().here_other);
                (t, NoteTone::Warn)
            }
            Some(Verdict::Silence) => {
                // the station can be a few hundred Hz beside it (FUNC2.12)
                let unsure = crate::ears::is_far(o.station.key.1) && self.ears_ppm().is_none();
                let t = if unsure {
                    txt().ears_quiet
                } else {
                    txt().here_silence
                };
                let t = format!("\u{2715} {t}");
                (t, NoteTone::Warn)
            }
            Some(Verdict::Unknown) => (txt().here_unknown.to_string(), NoteTone::Plain),
        };
        Some(crate::next_ui::HereLine {
            name: match self.worked_at(&o.station.name, self.mode_kind()) {
                Some(_) => format!("{} {}", o.station.name, crate::n1mm::WORKED_MARK),
                None => o.station.name.clone(),
            },
            khz: khz_text(o.station.rf_hz),
            word,
            tone,
            sdr_off: self.ears_lost(),
            home: self.home_khz(),
        })
    }

    /// Once per frame: the clock of the check, its end when the station is not on its tone any more, and what it says when that is new. The
    /// queue is not changed here: the station the radio is on is not in it. The radio is not touched.
    fn check_step(&mut self) {
        use crate::strings::{fill, s as txt};
        use cw_lang::tunecheck::{Verdict, SETTLE_S};
        let Some((check, tone)) = &mut self.state.tune_check else {
            return;
        };
        let now = self.state.stream_time_s;
        check.tick(now, self.state.tx.transmitting());
        let tone = *tone;
        let (age, verdict, others) = (check.age_s(), check.verdict(), check.others());
        let over = check.over();
        let Some(s) = self.rig_station.clone() else {
            self.state.tune_check = None;
            return;
        };
        // the reading of the radio can be one poll behind the outcome of the tuning
        let at = TunedStation {
            tone_hz: tone,
            ..s.clone()
        };
        if over || self.worker.is_none() || (age > SETTLE_S && self.left_station(&at)) {
            self.state.tune_check = None;
            return;
        }
        if let Some(o) = &mut self.on_radio {
            o.verdict = Some(verdict.clone());
            o.others = others;
        }
        if verdict == Verdict::Checking || self.check_told.as_ref() == Some(&verdict) {
            return;
        }
        let (text, note_tone, heard) = match &verdict {
            Verdict::Target => (fill(txt().check_target, &[&s.name]), NoteTone::Good, None),
            Verdict::Other(o) => (
                fill(txt().check_other, &[o, &s.name]),
                NoteTone::Warn,
                Some(o.clone()),
            ),
            Verdict::Silence => (fill(txt().check_silence, &[&s.name]), NoteTone::Warn, None),
            Verdict::Checking | Verdict::Unknown => {
                (fill(txt().check_unknown, &[&s.name]), NoteTone::Plain, None)
            }
        };
        self.check_note = Some((text, note_tone, Instant::now()));
        if let Some(log) = self.session.as_mut() {
            log.tune(cw_engine::eventlog::LogRecord::Tune {
                t: now,
                call: s.name,
                freq_hz: s.target_hz,
                reason: s.reason.into(),
                result: verdict.as_str().into(),
                heard,
                after_s: age,
                logged_s: self
                    .n1mm_log
                    .last_t
                    .map(|t| now - age - t)
                    .filter(|d| *d >= 0.0),
            });
        }
        self.check_told = Some(verdict);
    }

    /// Remembers on which radio frequency each station of the Radar was first read (once per frame, from [`CwApp::radar_frame`]), so that
    /// the key does not go by a dial that has moved since.
    pub(crate) fn note_heard(&mut self, rows: &[cw_lang::radar::RadarRow]) {
        if !self.rig_connected() {
            self.rig_heard.clear();
            return;
        }
        let epoch = self.state.radar.epoch();
        self.rig_heard
            .retain(|(e, ch), _| *e == epoch && rows.iter().any(|r| r.channel == *ch));
        // while a tuning waits, the dial and the rows can be of two moments
        if self.rig_pending.is_some() {
            return;
        }
        let Some(shown) = self.rig_reading().filter(|r| !r.stale()) else {
            return;
        };
        let conv = self.rig_convention();
        for r in rows {
            if r.age_s.is_some_and(|a| a <= STATION_FRESH_S) {
                if let Ok(rf) = cw_rig::audio_to_rf(&shown.state, r.freq_hz, &conv) {
                    self.rig_heard.entry((epoch, r.channel)).or_insert(rf);
                }
            }
        }
    }

    /// The row of the station the queue names as the next one, as it was last drawn, while it is still heard. RTTY has one station, the
    /// one that is received.
    fn next_station(&self) -> Result<cw_lang::radar::RadarRow, TuneRefusal> {
        if self.extra.rtty_enabled {
            return Err(TuneRefusal::NoTarget);
        }
        let queue = self.state.sap.queue().view();
        let channel = queue.next_station().ok_or(TuneRefusal::NoTarget)?;
        let rows = self.radar_rows();
        let far = self.ears_rows(&rows);
        rows.into_iter()
            .chain(far)
            .find(|r| r.channel == channel)
            .filter(|r| r.closed_for_s.is_none())
            .filter(|r| r.age_s.is_some_and(|a| a <= cw_lang::chase::HEARD_NOW_S))
            .ok_or(TuneRefusal::NotHeard)
    }

    /// The SDR as a panadapter of the radio (T44.13): while the setting is on the dial follows the radio, so that the signal the radio is on
    /// lands at the listening tone; the tracks and the window move by the same step (as after a tuning of the radio). Not while the radio
    /// transmits, is being tuned from here, or its reading is stale or has no CW mode.
    pub(crate) fn sdr_follow_step(&mut self) {
        if !self.sdr_follows() {
            self.sdr_follow_last = None;
            return;
        }
        if self.rig_pending.is_some() {
            return;
        }
        let Some(r) = self.radio_reading().filter(|r| !r.typed && !r.stale()) else {
            return;
        };
        if r.state.ptt == Some(true) {
            return;
        }
        let Ok(signal) =
            cw_rig::audio_to_rf(&r.state, self.extra.rig_pitch_hz, &self.radio_convention())
        else {
            return;
        };
        // the dial goes after the radio only when the radio moved: between two moves the operator's own dial stays
        if self
            .sdr_follow_last
            .is_some_and(|l| (l - signal).abs() < FOLLOW_MIN_HZ)
        {
            return;
        }
        let target = signal - crate::sdr_ui::SDR_LISTEN_TONE_HZ;
        let Some(run) = self.sdr.as_ref() else { return };
        let step = target - run.handle.dial_hz();
        if !(100_000.0..=60_000_000.0).contains(&target) {
            return;
        }
        if step.abs() < FOLLOW_MIN_HZ {
            self.sdr_follow_last = Some(signal);
            return;
        }
        self.sdr_follow_last = Some(signal);
        self.sdr_move_dial(target, step);
        self.shift_spectrum(-step);
        if std::mem::take(&mut self.relisten) {
            // back on the own frequency: the one signal of the window is the one at the listening tone, not the station it left
            let moved_hz = crate::sdr_ui::SDR_LISTEN_TONE_HZ - self.freq_hz;
            self.freq_hz = crate::sdr_ui::SDR_LISTEN_TONE_HZ;
            let reach_hz = self.extra.capture_hz;
            self.state.exch.tune_to(self.freq_hz, reach_hz);
            self.state.exch.tune_signal(moved_hz, 0.0);
            self.note_sent_mode();
            if self.worker.is_some() {
                self.send(cw_engine::worker::Command::SetMode(self.engine_mode()));
            }
        }
    }

    /// Tells the transmit gate (T40.9) whether the radio transmits, once per frame: only from a radio read live (not a typed frequency),
    /// only while a sound card is captured (a file has its own time), and a stale or missing reading counts as "not transmitting" so that
    /// a lost link can never leave the gate shut.
    pub(crate) fn feed_tx_gate(&mut self) {
        let live = self.live_source() && self.worker.is_some();
        let tx = operator_transmits(live, self.rig_reading());
        let t = self.state.stream_time_s;
        self.state
            .tx
            .report(cw_lang::txgate::TxSource::Radio, t, tx);
        // the radio is read another way: N1MM says it too, and either is enough
        let logger = live && self.n1mm_transmits();
        self.state
            .tx
            .report(cw_lang::txgate::TxSource::Logger, t, logger);
    }

    /// Writes the radio's state to the session log when the frequency moved by more than [`RIG_LOG_STEP_HZ`], the mode changed, or the log
    /// has none yet (T40.6); a stale reading is not written.
    fn log_rig(&mut self) {
        let writing = self.session.as_ref().is_some_and(|s| s.is_writing());
        if !writing {
            self.rig_logged = None;
            return;
        }
        let Some(r) = self.rig_reading().filter(|r| !r.stale()) else {
            return;
        };
        let mode = match r.state.mode {
            cw_rig::RigMode::Cw => "CW",
            cw_rig::RigMode::CwR => "CW-R",
            cw_rig::RigMode::Usb => "USB",
            cw_rig::RigMode::Lsb => "LSB",
            cw_rig::RigMode::Other => "",
        };
        let changed = self
            .rig_logged
            .is_none_or(|(f, m)| (f - r.state.freq_hz).abs() > RIG_LOG_STEP_HZ || m != mode);
        if changed {
            let t = self.state.stream_time_s;
            if let Some(s) = self.session.as_mut() {
                s.rig(t, r.state.freq_hz, mode);
            }
            self.rig_logged = Some((r.state.freq_hz, mode));
        }
    }

    /// Takes the confirmation of a tuning: the radio read back at the new frequency, then every channel of the engine and the tuning of
    /// the window move by the shift the tuning causes ([`CwApp::shift_spectrum`]; the exchange cards stay: it is the same station). A
    /// failure or no answer is a note, and the window stays as it was.
    pub(crate) fn take_tune_outcome(&mut self) {
        self.check_doubt();
        let Some(p) = self.rig_pending else { return };
        let outcome = self
            .rig
            .as_ref()
            .and_then(|l| l.status().tune)
            .filter(|t| t.id == p.id);
        match outcome {
            Some(TuneOutcome { result: Ok(_), .. }) => {
                self.rig_pending = None;
                self.dial.forget();
                if self.rig_station.is_some() || p.kind == TuneKind::Place {
                    self.note_jump(p.from_hz, p.plan.target_hz);
                }
                // with an SDR following the radio the dial's move does the shift (`sdr_follow_step`)
                let d = p.plan.shift_audio_hz;
                if self.is_jump(d, p.kind) {
                    self.jump();
                } else if !self.sdr_follows() {
                    self.shift_spectrum(d);
                }
                self.start_check();
                match p.kind {
                    TuneKind::Back => {
                        self.arrived_home(p.plan.target_hz);
                        self.cq.tuned_hz = None;
                    }
                    TuneKind::Place => self.cq_arrived(p.plan.target_hz),
                    TuneKind::Here => self.cq.tuned_hz = None,
                }
            }
            Some(TuneOutcome { result: Err(e), .. }) => {
                self.rig_pending = None;
                // without a command nothing can have moved
                if matches!(e, TuneFail::Unconfirmed(_)) {
                    self.rig_doubt = Some((p.from_hz, Instant::now()));
                    self.doubt_jump = self.rig_station.is_some() || p.kind == TuneKind::Place;
                    self.doubt_place = (p.kind == TuneKind::Place).then_some(p.plan.target_hz);
                }
                (self.state.tune_check, self.rig_station) = std::mem::take(&mut self.tune_before);
                self.rig_note = Some((self.tune_failed_text(&e), Instant::now()));
            }
            None if p.since.elapsed() > TUNE_GIVE_UP => {
                self.rig_pending = None;
                self.rig_doubt = Some((p.from_hz, Instant::now()));
                self.doubt_jump = self.rig_station.is_some() || p.kind == TuneKind::Place;
                self.doubt_place = (p.kind == TuneKind::Place).then_some(p.plan.target_hz);
                (self.state.tune_check, self.rig_station) = std::mem::take(&mut self.tune_before);
                self.rig_note = Some((
                    self.tune_failed_text(&TuneFail::Unconfirmed("no answer".into())),
                    Instant::now(),
                ));
            }
            None => {}
        }
    }

    /// The note of a tuning that was not confirmed.
    fn tune_failed_text(&self, why: &TuneFail) -> String {
        use crate::strings::{fill, s as txt};
        let n1mm = self.extra.rig_source == "n1mm";
        match why {
            TuneFail::Transmits => txt().rig_refuse_tx.to_string(),
            TuneFail::NotSent(RigError::Timeout) if n1mm => txt().rig_refuse_stale.to_string(),
            TuneFail::Unconfirmed(_) if n1mm => txt().rig_tune_n1mm.to_string(),
            TuneFail::NotSent(e) => fill(txt().rig_tune_failed, &[&e.to_string()]),
            TuneFail::Unconfirmed(e) => fill(txt().rig_tune_failed, &[e]),
        }
    }

    /// A tuning that was not confirmed can have moved the radio all the same: the first reading after it says so, and a far move leaves
    /// nothing of the audio before it.
    fn check_doubt(&mut self) {
        let Some((from, at)) = self.rig_doubt else {
            return;
        };
        let read = self
            .radio_reading()
            .filter(|r| !r.stale() && r.age_s < at.elapsed().as_secs_f64())
            // a reading of N1MM is a look at its last packet, which can be from before the tuning
            .filter(|r| self.extra.rig_source != "n1mm" || self.n1mm_said_after(at, &r.state));
        if let Some(r) = read {
            self.rig_doubt = None;
            let moved = (r.state.freq_hz - from).abs() > STATION_DRIFT_HZ;
            if std::mem::take(&mut self.doubt_jump) && moved {
                self.note_jump(from, r.state.freq_hz);
            }
            // the radio did go to the place to call CQ: the panel says so and shows the way back
            let there = |hz: &f64| moved && (r.state.freq_hz - hz).abs() <= STATION_DRIFT_HZ;
            if let Some(hz) = self.doubt_place.take().filter(there) {
                self.cq_arrived(hz);
            }
            // the tones of an SDR do not move with the radio
            let far = (r.state.freq_hz - from).abs() > DIAL_FAR_HZ;
            if far && !self.sdr_receiving() && self.band.is_none() {
                self.jump();
            }
        }
    }

    /// Whether nothing of the audio from before a tuning by `shift_hz` is left after it, so that no track goes on: the radio went further than its
    /// passband, or the one signal the window follows is of another station (FUNC2.12); on the way back and at a quiet place it is nobody's.
    fn is_jump(&self, shift_hz: f64, kind: TuneKind) -> bool {
        let far = self
            .rig_station
            .as_ref()
            .is_some_and(|s| crate::ears::is_far(s.key.1));
        !self.sdr_receiving()
            && self.band.is_none()
            && (shift_hz.abs() > DIAL_FAR_HZ
                || ((far || kind != TuneKind::Here)
                    && self.mode == crate::settings::ModeChoice::Single))
    }

    /// The radio is somewhere else, and the window listens at the pitch ([`CwApp::start_over`]).
    fn jump(&mut self) {
        self.freq_hz = self.extra.rig_pitch_hz;
        self.start_over();
    }

    /// Nothing of the audio from before is left: every channel is closed, the exchange card and the Radar start over.
    fn start_over(&mut self) {
        self.dial.forget();
        self.note_sent_mode();
        self.state.leave();
        self.send(cw_engine::worker::Command::LeaveBand(self.engine_mode()));
    }

    /// What the radio did since the last look: a tuning from here that ended, its dial, its transmission. The engine and what is known of the
    /// stations have to know of it also while nobody sees the window.
    pub(crate) fn follow_radio(&mut self) {
        self.take_tune_outcome();
        self.dial_step();
        self.note_dial();
        self.feed_tx_gate();
    }

    /// The dial of the radio was turned by hand, or by another program (T39.36, the decision of 2026-12-23). The band moves under the tone the
    /// operator listens to, and what is known of the stations moves with it when the engine says so (`EngineEvent::DialTurned`): the engine keeps
    /// the channels at their stations. After a turn that no reading showed (the link was lost) nobody knows which callsign is of which tone. Without a
    /// linked radio whose sound is heard, or while it does not say whether it transmits, nobody knows that the band moved.
    fn dial_step(&mut self) {
        use cw_rig::Turned;
        let heard = self.worker.is_some() && self.live_source() && self.sdr.is_none();
        // any link that reads a radio, N1MM too
        if !heard || self.rig.is_none() || self.rtty_sent.is_some() {
            self.dial.forget();
            return;
        }
        // where a tuning of our own took the radio is not known yet
        if self.rig_pending.is_some() || self.rig_doubt.is_some() {
            return;
        }
        let Some(st) = self.rig.as_ref().map(RigLink::status) else {
            return;
        };
        let (Some(now), Some(read_at)) = (st.state, st.read_at) else {
            return;
        };
        if self.dial_read.replace(read_at) == Some(read_at) {
            return;
        }
        let one = self.mode != crate::settings::ModeChoice::Multi;
        let tone = one.then_some(self.freq_hz);
        let at_s = read_at
            .saturating_duration_since(self.dial_clock)
            .as_secs_f64();
        let conv = self.radio_convention();
        match self.dial.read(&now, at_s, tone, &conv) {
            Some(Turned::By(hz)) => self.send(cw_engine::worker::Command::TurnDial(hz)),
            Some(Turned::Away) => self.start_over(),
            Some(Turned::Unseen) => self.state.exch.leave_place(),
            Some(Turned::Mirrored(c)) => self.state.exch.mirror_freqs(c),
            None => {}
        }
    }

    /// The conversion rule of the settings (what the display shows, the pitch).
    pub(crate) fn rig_convention(&self) -> cw_rig::Convention {
        // the SDR's reading is the signal at the listening tone, whatever the radio's display shows
        if self.sdr_receiving() {
            return cw_rig::Convention {
                display: cw_rig::DisplayKind::Signal,
                pitch_hz: crate::sdr_ui::SDR_LISTEN_TONE_HZ,
            };
        }
        self.radio_convention()
    }

    /// The conversion rule of the radio itself (what its display shows, the pitch), also while an SDR receives.
    pub(crate) fn radio_convention(&self) -> cw_rig::Convention {
        cw_rig::Convention {
            display: if self.extra.rig_display == "carrier" {
                cw_rig::DisplayKind::Carrier
            } else {
                cw_rig::DisplayKind::Signal
            },
            pitch_hz: self.extra.rig_pitch_hz,
        }
    }
}

/// The smallest move of the radio that the SDR dial follows, Hz (below it the dial stays: a radio's last digit does not shake the picture).
const FOLLOW_MIN_HZ: f64 = 1.0;

/// The tone of the radio's own axis (its audio, pitch at the display) at which the radio hears the signal on `rf_hz`; `None` when the
/// radio's mode has no such axis.
pub(crate) fn radio_tone_of_rf(
    state: &RigState,
    conv: &cw_rig::Convention,
    rf_hz: f64,
) -> Option<f64> {
    let at_pitch = cw_rig::audio_to_rf(state, conv.pitch_hz, conv).ok()?;
    let up = cw_rig::audio_to_rf(state, conv.pitch_hz + 100.0, conv).ok()? - at_pitch;
    // a mode where the tone rises as the frequency falls (CW-R, LSB) has the opposite sign
    let sign = if up < 0.0 { -1.0 } else { 1.0 };
    Some(conv.pitch_hz + sign * (rf_hz - at_pitch))
}

/// The frequency in kHz with a tenth, in the decimal mark of the language (`7 030,1`).
pub fn khz_text(hz: f64) -> String {
    crate::iq_file::local(&format!("{:.1}", hz / 1000.0))
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn the_operator_transmits_only_on_a_fresh_ptt_of_a_real_radio_in_a_live_capture() {
        let reading = |ptt: Option<bool>, age_s: f64, typed: bool| {
            Some(RigReading {
                state: RigState {
                    freq_hz: 7_030_000.0,
                    mode: cw_rig::RigMode::Cw,
                    ptt,
                },
                age_s,
                typed,
            })
        };
        assert!(operator_transmits(true, reading(Some(true), 0.2, false)));
        assert!(
            !operator_transmits(false, reading(Some(true), 0.2, false)),
            "a file has its own time"
        );
        assert!(
            !operator_transmits(true, reading(Some(true), 5.0, false)),
            "a stale reading"
        );
        assert!(
            !operator_transmits(true, reading(Some(true), 0.0, true)),
            "a typed frequency"
        );
        assert!(!operator_transmits(true, reading(Some(false), 0.2, false)));
        assert!(
            !operator_transmits(true, reading(None, 0.2, false)),
            "PTT unknown"
        );
        assert!(!operator_transmits(true, None), "no radio");
    }

    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// T39.36 with FUNC2.12: after a jump of the radio another station is at the very tone of the one before, and the label does not name that one.
    #[test]
    fn after_a_jump_no_callsign_from_before_is_at_the_tone() {
        use cw_engine::EngineEvent;
        for jumped in [false, true] {
            let file = format!("cw-app-{}-jump-label", std::process::id());
            let settings = crate::settings::Settings::default();
            let mut app =
                crate::app::CwApp::with_settings(settings, cw_testkit::temp_dir().join(file));
            app.mode = crate::settings::ModeChoice::Single;
            app.extra.rig_pitch_hz = 600.0;
            app.step_freq_to(app.freq_hz + 10.0);
            let open = |app: &mut crate::app::CwApp, channel: u32, time_s: f64| {
                app.apply_event(EngineEvent::ChannelOpened {
                    channel,
                    freq_hz: 600.0,
                    time_s,
                });
            };
            open(&mut app, 0, 0.0);
            let mut said = cw_core::token::encode("CQ CQ DE DL5QSL DL5QSL K").unwrap();
            said.push(cw_core::token::SPACE);
            for (i, token) in said.into_iter().enumerate() {
                let ch = cw_core::decoder::DecodedChar::new(token, 1.0 + 0.1 * i as f64, 0.9);
                app.apply_event(EngineEvent::Char { channel: 0, ch });
            }
            if jumped {
                app.jump();
                assert!((app.freq_hz - 600.0).abs() < 1e-9, "{} Hz", app.freq_hz);
                assert!(
                    app.stepped_hz.abs() < 1e-9,
                    "the steps before it are of the past"
                );
            }
            let (channel, time_s) = (0, 5.0);
            app.apply_event(EngineEvent::ChannelClosed { channel, time_s });
            open(&mut app, 1, time_s);
            let labels = app.channel_call_labels();
            let named = labels.contains(&(1, "CQ DL5QSL".to_string()));
            assert_eq!(named, !jumped, "{labels:?}");
            assert!(!jumped || labels.is_empty(), "{labels:?}");
        }
    }

    /// A station at 600 Hz that sends its callsign once, 40 words a minute, and is silent then, 8000 samples a second.
    fn a_call() -> Vec<f32> {
        use cw_sim::scenario::{Scenario, Station};
        let sc = Scenario {
            seed: 1,
            lead_in_s: 0.5,
            lead_out_s: 0.5,
            min_content_s: 0.0,
            primary: Station {
                // the first word is lost while the decoder finds the speed
                text: "VVV CQ CQ DE DL5QSL DL5QSL K".into(),
                fist: cw_sim::keying::Fist::machine(40.0),
                tx: cw_sim::tx::TxParams::clean(600.0),
                fading: cw_sim::fading::Fading::None,
            },
            callsigns: vec![],
            snr_db: 30.0,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: cw_sim::rx::RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        cw_sim::render::render(&sc).0
    }

    /// A window that hears a sound, three times as fast as it was, next to a radio whose dial the test turns.
    struct Turning {
        app: crate::app::CwApp,
        ctx: egui::Context,
        events: std::sync::mpsc::Receiver<cw_engine::EngineEvent>,
        dial: Arc<Mutex<u64>>,
        /// Another window is in front of it.
        hidden: bool,
    }

    impl Turning {
        fn new(mode: crate::settings::ModeChoice, mut sound: Vec<f32>, ptt: &'static str) -> Self {
            let (addr, _, dial) = radio(ptt);
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let file = format!("cw-app-{}-dial-{n}", std::process::id());
            let settings = crate::settings::Settings::default();
            let mut app =
                crate::app::CwApp::with_settings(settings, cw_testkit::temp_dir().join(file));
            (app.mode, app.freq_hz) = (mode, 600.0);
            (app.extra.rig_source, app.extra.rig_addr) = ("rigctld".into(), addr);
            (app.extra.rig_tune, app.extra.rig_pitch_hz) = (true, 600.0);
            let mut cfg = app.current_settings().to_engine_config(8000);
            cfg.decoder = cw_engine::DecoderKind::Classic;
            sound.resize(sound.len() + 8000 * 100, 0.0);
            let source = crate::demo::DemoSource::with_rate(sound, 3.0, 8000);
            let (worker, events) = cw_engine::Worker::spawn(cfg, Box::new(source)).unwrap();
            app.worker = Some(worker);
            app.note_sent_mode();
            app.test_live = true;
            let ctx = egui::Context::default();
            let mut w = Turning {
                app,
                ctx,
                events,
                dial,
                hidden: false,
            };
            w.frames(400, |a| a.dial_read.is_some());
            w
        }

        /// The frames of up to `ms`, until `done`.
        fn frames(&mut self, ms: u64, done: impl Fn(&crate::app::CwApp) -> bool) {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end && !done(&self.app) {
                for ev in self.events.try_iter() {
                    self.app.apply_event(ev);
                }
                if self.hidden {
                    self.app.drain_while_hidden(&self.ctx);
                } else {
                    self.app.sync_rig(&self.ctx);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// The frames until the station was read: its channel.
        fn read_it(&mut self) -> Vec<u32> {
            let heard = |a: &crate::app::CwApp| !a.channel_call_labels().is_empty();
            self.frames(8000, heard);
            // the rest of its transmission
            self.frames(1000, |_| false);
            let open = self.open();
            assert_eq!(self.labels(), [(open[0], "CQ DL5QSL".to_string())]);
            open
        }

        /// Turns the dial and waits until three more readings were taken.
        fn turn(&mut self, hz: i64) {
            {
                let mut dial = self.dial.lock().unwrap();
                *dial = dial.saturating_add_signed(hz);
            }
            for _ in 0..3 {
                let read = self.app.dial_read;
                self.frames(2000, |a| a.dial_read != read);
            }
            self.frames(150, |_| false);
        }

        fn say(&mut self, channel: u32, text: &str) {
            let mut said = cw_core::token::encode(text).unwrap();
            said.push(cw_core::token::SPACE);
            let t0 = self.app.state.stream_time_s;
            for (i, token) in said.into_iter().enumerate() {
                let ch = cw_core::decoder::DecodedChar::new(token, t0 + 0.01 * i as f64, 0.9);
                self.app
                    .apply_event(cw_engine::EngineEvent::Char { channel, ch });
            }
        }

        /// The open channels and their labels.
        fn labels(&self) -> Vec<(u32, String)> {
            let open = |c: u32| {
                self.app
                    .state
                    .channels
                    .iter()
                    .any(|x| x.id == c && !x.closed)
            };
            let mut l = self.app.channel_call_labels();
            l.retain(|(c, _)| open(*c));
            l
        }

        fn open(&self) -> Vec<u32> {
            let open = self.app.state.channels.iter().filter(|c| !c.closed);
            open.map(|c| c.id).collect()
        }
    }

    #[test]
    fn a_turn_of_the_dial_takes_the_callsign_with_its_station_in_the_view_of_one_signal() {
        let mut w = Turning::new(crate::settings::ModeChoice::Single, a_call(), "0");
        let first = w.read_it();
        assert_eq!(first.len(), 1);
        let named = |c: u32| vec![(c, "CQ DL5QSL".to_string())];
        // a station that is still near the tone goes on in its channel: nothing is interrupted
        for hz in [12, 70] {
            w.turn(hz);
            assert_eq!((w.open(), w.labels()), (first.clone(), named(first[0])));
        }
        // another station is at the tone now: a new channel, nobody's yet, and the tone of the window stays
        w.turn(830);
        let second = w.open();
        assert!(second.len() == 1 && second != first, "{second:?}");
        assert_eq!(w.labels(), []);
        assert!((w.app.freq_hz - 600.0).abs() < 1e-9);
        // back again, from where the first station was not heard
        w.turn(-912);
        let third = w.open();
        assert_eq!(w.labels(), named(third[0]));
        // a tuning from the window is not one of the dial: the station goes on in its channel, at the tone it was taken to
        w.app.rig_tune_here(700.0);
        w.frames(3000, |a| a.rig_pending.is_none());
        assert!((w.app.freq_hz - 500.0).abs() < 1.5, "{}", w.app.freq_hz);
        w.turn(0);
        assert_eq!((w.open(), w.labels()), (third.clone(), named(third[0])));
        // somewhere else on the band, and back: nobody is known there any more
        w.turn(20_000);
        assert!(w.open() != third && w.labels().is_empty());
        w.turn(-20_000);
        assert_eq!(w.labels(), []);
    }

    #[test]
    fn a_hidden_window_follows_the_radio() {
        // the program behind the window of a logger: the operator turns the dial there as ever
        let mut w = Turning::new(crate::settings::ModeChoice::Single, a_call(), "0");
        let first = w.read_it();
        w.hidden = true;
        w.turn(900);
        assert!(w.open() != first && w.labels().is_empty());
        w.turn(-900);
        let back = w.open();
        assert_eq!(w.labels(), [(back[0], "CQ DL5QSL".to_string())]);
        // and what the operator sends is known as such
        let mut w = Turning::new(crate::settings::ModeChoice::Single, vec![], "1");
        w.hidden = true;
        w.frames(600, |_| false);
        let now_s = w.app.state.stream_time_s;
        assert!(now_s > 0.5 && w.app.state.tx.covers(now_s - 0.1));
    }

    #[test]
    fn a_turn_that_n1mm_tells_of_takes_the_callsign_with_its_station() {
        use crate::n1mm::tests::{free_port, packet, send};
        let mut w = Turning::new(crate::settings::ModeChoice::Single, a_call(), "0");
        let first = w.read_it();
        // the radio is read by N1MM now, and the program hears of it from there
        let port = free_port();
        (w.app.extra.rig_source, w.app.extra.n1mm_enabled) = ("n1mm".into(), true);
        w.app.extra.n1mm_port = port;
        w.frames(2000, |a| a.n1mm.is_some());
        let read = |w: &mut Turning, units: u32| {
            send(port, packet(&units.to_string(), "False", "1").as_bytes());
            let hz = f64::from(units) * 10.0;
            let there = |a: &crate::app::CwApp| {
                let st = a.rig.as_ref().and_then(|l| l.status().state);
                st.is_some_and(|s| (s.freq_hz - hz).abs() < 1.0)
            };
            w.frames(2000, there);
            assert!(there(&w.app), "{units}");
            w.frames(700, |_| false);
        };
        read(&mut w, 703_000);
        let tone = |w: &Turning| {
            let c = w.app.state.channels.iter().find(|c| c.id == first[0]);
            c.map(|c| c.freq_hz).unwrap()
        };
        let before = tone(&w);
        // 60 Hz up: the station goes down by as much, in its channel and with its callsign
        read(&mut w, 703_006);
        assert_eq!(w.labels(), [(first[0], "CQ DL5QSL".to_string())]);
        assert!((before - tone(&w) - 60.0).abs() < 1.0, "{}", tone(&w));
        // the tone of the window stays
        assert!((w.app.freq_hz - 600.0).abs() < 1e-9);
    }

    #[test]
    fn a_tuning_through_n1mm_moves_the_channels_and_the_callsigns_once() {
        use crate::n1mm::tests::{free_port, heard, packet, send, stand_in};
        for hidden in [false, true] {
            let mut w = Turning::new(crate::settings::ModeChoice::Single, a_call(), "0");
            let first = w.read_it();
            let n1mm = stand_in();
            let port = free_port();
            (w.app.extra.rig_source, w.app.extra.n1mm_enabled) = ("n1mm".into(), true);
            w.app.extra.n1mm_port = port;
            w.frames(2000, |a| a.n1mm.is_some());
            let say = |units: u32| {
                send(port, packet(&units.to_string(), "False", "1").as_bytes());
            };
            say(703_000);
            w.frames(3000, |a| a.radio_reading().is_some());
            w.frames(700, |_| false);
            w.hidden = hidden;
            let tone = |w: &Turning| {
                let c = w.app.state.channels.iter().find(|c| c.id == first[0]);
                c.map(|c| c.freq_hz).unwrap()
            };
            let named = [(first[0], "CQ DL5QSL".to_string())];
            // a neighbour whose channel is closed: only the way of the tones tells where its callsign is now
            let neighbour = |w: &mut Turning, channel: u32, freq_hz: f64| {
                let time_s = 0.0;
                w.app.apply_event(cw_engine::EngineEvent::ChannelOpened {
                    channel,
                    freq_hz,
                    time_s,
                });
            };
            neighbour(&mut w, 50, 900.0);
            w.say(50, "CQ CQ DE G4QRN G4QRN K");
            let (channel, time_s) = (50, 0.0);
            w.app
                .apply_event(cw_engine::EngineEvent::ChannelClosed { channel, time_s });
            let before = tone(&w);
            // the signal 60 Hz above the tone is asked for: the radio goes up by as much, and so says each packet after it
            w.app.rig_tune_here(660.0);
            assert!(w.app.rig_pending.is_some() && heard(&n1mm).is_some());
            say(703_000);
            w.frames(300, |_| false);
            say(703_006);
            w.frames(3000, |a| a.rig_pending.is_none());
            assert!(w.app.rig_pending.is_none() && w.app.rig_doubt.is_none());
            for _ in 0..4 {
                say(703_006);
                w.frames(300, |_| false);
            }
            let after = tone(&w);
            assert!((before - after - 60.0).abs() < 1.5, "{before} {after}");
            let window = w.app.freq_hz;
            assert!((window - 540.0).abs() < 1.5, "{window}");
            assert_eq!(w.labels(), named, "hidden: {hidden}");
            // the dial turned by hand after it moves them by its own way only
            say(703_009);
            w.frames(1200, |_| false);
            let turned = tone(&w);
            assert!((after - turned - 30.0).abs() < 1.5, "{after} {turned}");
            assert!((w.app.freq_hz - window).abs() < 1e-9);
            assert_eq!(w.labels(), named, "hidden: {hidden}");
            // 60 Hz by the tuning and 30 Hz by hand, each once
            for (channel, hz) in [(51, 720.0), (52, 810.0)] {
                neighbour(&mut w, channel, hz);
                w.say(channel, "TEST");
                let name = w.labels().into_iter().find(|l| l.0 == channel);
                let there = name.is_some_and(|l| l.1.contains("G4QRN"));
                assert_eq!(there, channel == 52, "{hz} Hz, hidden: {hidden}");
            }
        }
    }

    #[test]
    fn a_turn_that_no_reading_showed_leaves_no_callsign_at_the_tones() {
        // the link was lost for a while: nobody knows when the dial was turned, so the station that is at the tone is heard before it is named
        let mut w = Turning::new(crate::settings::ModeChoice::Multi, vec![], "0");
        let open = |w: &mut Turning, channel: u32, freq_hz: f64| {
            let time_s = 0.0;
            let e = cw_engine::EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s,
            };
            w.app.apply_event(e);
        };
        open(&mut w, 50, 900.0);
        w.say(50, "CQ CQ DE DL5QSL DL5QSL K");
        let (channel, time_s) = (50, 0.0);
        let closed = cw_engine::EngineEvent::ChannelClosed { channel, time_s };
        w.app.apply_event(closed);
        w.frames(1000, |_| false);
        // the readings of three seconds are missing: the program sees none until the radio has told of the turn. (A reading from before the
        // turn that is taken after the three seconds would end the gap, and the turn after it would be one that a reading showed.)
        *w.dial.lock().unwrap() += 250;
        let dial = *w.dial.lock().unwrap() as f64;
        let told = |a: &crate::app::CwApp| {
            let state = a.rig.as_ref().and_then(|r| r.status().state);
            state.is_some_and(|s| (s.freq_hz - dial).abs() < 0.5)
        };
        let end = Instant::now() + Duration::from_secs(20);
        while !told(&w.app) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(told(&w.app), "the radio never told of the turn");
        w.app.dial_clock -= Duration::from_secs(3);
        w.turn(0); // the readings after it are taken
        for (channel, freq_hz) in [(51, 900.0), (52, 650.0)] {
            open(&mut w, channel, freq_hz);
            w.say(channel, "TEST");
        }
        assert_eq!(w.labels(), []);
    }

    #[test]
    fn a_turn_of_the_dial_moves_the_callsigns_of_all_the_stations() {
        use cw_engine::EngineEvent;
        let mut w = Turning::new(crate::settings::ModeChoice::Multi, vec![], "0");
        let (freq_hz, time_s) = (900.0, 0.0);
        w.app.apply_event(EngineEvent::ChannelOpened {
            channel: 50,
            freq_hz,
            time_s,
        });
        w.say(50, "CQ CQ DE DL5QSL DL5QSL K");
        w.app.apply_event(EngineEvent::ChannelClosed {
            channel: 50,
            time_s,
        });
        w.turn(-250);
        // a new channel at the old tone is another station, the one 250 Hz higher is the same
        for (channel, freq_hz) in [(51, 900.0), (52, 1150.0)] {
            w.app.apply_event(EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s,
            });
            w.say(channel, "TEST");
        }
        assert_eq!(w.labels(), [(52, "CQ DL5QSL".to_string())]);
        assert!((w.app.freq_hz - 600.0).abs() < 1e-9);
    }

    fn stand_in(freq: &'static str) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            l.set_nonblocking(true).unwrap();
            let end = Instant::now() + Duration::from_secs(6);
            while Instant::now() < end {
                let Ok((mut c, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                c.set_nonblocking(false).unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let reply = match line.trim_end() {
                        "f" => format!("{freq}\n"),
                        "m" => "CW\n500\n".to_string(),
                        "t" => "1\n".to_string(),
                        _ => "RPRT -1\n".to_string(),
                    };
                    if c.write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        addr
    }

    fn wait_for(link: &RigLink, ok: impl Fn(&RigStatus) -> bool) -> RigStatus {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let s = link.status();
            if ok(&s) || Instant::now() > end {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_signal_of_the_sdr_axis_has_one_tone_on_the_radios_axis() {
        let conv = cw_rig::Convention {
            display: cw_rig::DisplayKind::Signal,
            pitch_hz: 600.0,
        };
        let st = |mode| RigState {
            freq_hz: 7_030_000.0,
            mode,
            ptt: Some(false),
        };
        // CW: a signal 100 Hz above the displayed frequency is heard at pitch + 100
        let t = radio_tone_of_rf(&st(cw_rig::RigMode::Cw), &conv, 7_030_100.0).unwrap();
        assert!((t - 700.0).abs() < 1e-6, "{t}");
        // CW-R: the tone falls as the frequency rises
        let t = radio_tone_of_rf(&st(cw_rig::RigMode::CwR), &conv, 7_030_100.0).unwrap();
        assert!((t - 500.0).abs() < 1e-6, "{t}");
        // and back: the tone maps to the frequency it was made from
        for mode in [cw_rig::RigMode::Cw, cw_rig::RigMode::CwR] {
            let s = st(mode);
            let rf = 7_030_250.0;
            let t = radio_tone_of_rf(&s, &conv, rf).unwrap();
            assert!((cw_rig::audio_to_rf(&s, t, &conv).unwrap() - rf).abs() < 1e-6);
        }
    }

    #[test]
    fn the_link_brings_the_reading_of_the_radio_to_the_window() {
        let link = RigLink::start(&stand_in("7030123"), false);
        let s = wait_for(&link, |s| s.state.is_some());
        let st = s.state.unwrap();
        assert!((st.freq_hz - 7_030_123.0).abs() < 1e-9);
        assert_eq!(st.ptt, Some(true));
        assert!(s.read_at.is_some() && s.error.is_none());
    }

    #[test]
    fn a_dead_address_gives_an_error_count_and_no_reading_without_a_hang() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = free.local_addr().unwrap().to_string();
        drop(free);
        let link = RigLink::start(&a, false);
        let s = wait_for(&link, |s| s.errors > 0);
        assert!(s.errors > 0 && s.state.is_none() && s.error.is_some());
    }

    #[test]
    fn a_hostile_answer_is_an_error_and_never_a_frequency() {
        let link = RigLink::start(&stand_in("99999999999"), false);
        let s = wait_for(&link, |s| s.errors > 0);
        assert!(s.state.is_none() && s.errors > 0);
    }

    #[test]
    fn a_stale_reading_is_told_from_a_fresh_one_and_kilohertz_have_a_tenth() {
        let st = RigState {
            freq_hz: 7_030_123.0,
            mode: cw_rig::RigMode::Cw,
            ptt: None,
        };
        let fresh = RigReading {
            state: st,
            age_s: 0.3,
            typed: false,
        };
        assert!(!fresh.stale());
        assert!(RigReading {
            age_s: 5.0,
            ..fresh
        }
        .stale());
        assert!(khz_text(7_030_123.0).starts_with("7030"));
    }

    /// A radio on `127.0.0.1` that follows `F`: (address, the `F` lines it got, its frequency now).
    pub(crate) type Radio = (String, Arc<Mutex<Vec<String>>>, Arc<Mutex<u64>>);

    pub(crate) fn radio(ptt: &'static str) -> Radio {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let sets = Arc::new(Mutex::new(Vec::new()));
        let freq = Arc::new(Mutex::new(7_030_000u64));
        let (s2, f2) = (sets.clone(), freq.clone());
        std::thread::spawn(move || {
            l.set_nonblocking(true).unwrap();
            let end = Instant::now() + Duration::from_secs(8);
            while Instant::now() < end {
                let Ok((mut c, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                c.set_nonblocking(false).unwrap();
                let mut r = BufReader::new(c.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let cmd = line.trim_end().to_string();
                    let reply = match cmd.as_str() {
                        "f" => format!("{}\n", *f2.lock().unwrap()),
                        "m" => "CW\n500\n".to_string(),
                        "t" => format!("{ptt}\n"),
                        c if c.starts_with("F ") => {
                            s2.lock().unwrap().push(c.to_string());
                            *f2.lock().unwrap() = c[2..].parse().unwrap();
                            "RPRT 0\n".to_string()
                        }
                        _ => "RPRT -1\n".to_string(),
                    };
                    if c.write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        (addr, sets, freq)
    }

    fn reading(ptt: Option<bool>, age_s: f64, mode: cw_rig::RigMode) -> RigReading {
        RigReading {
            state: RigState {
                freq_hz: 7_030_000.0,
                mode,
                ptt,
            },
            age_s,
            typed: false,
        }
    }

    fn conv() -> cw_rig::Convention {
        cw_rig::Convention {
            display: cw_rig::DisplayKind::Signal,
            pitch_hz: 600.0,
        }
    }

    #[test]
    fn the_rules_refuse_each_case_and_name_the_reason() {
        let ok = Some(reading(Some(false), 0.2, cw_rig::RigMode::Cw));
        let plan = |en, con, r, a| plan_tune(en, con, r, a, &conv());
        assert_eq!(plan(false, true, ok, 800.0), Err(TuneRefusal::Off));
        assert_eq!(plan(true, false, ok, 800.0), Err(TuneRefusal::NoRadio));
        assert_eq!(plan(true, true, None, 800.0), Err(TuneRefusal::Stale));
        let stale = Some(reading(Some(false), 5.0, cw_rig::RigMode::Cw));
        assert_eq!(plan(true, true, stale, 800.0), Err(TuneRefusal::Stale));
        let tx = Some(reading(Some(true), 0.2, cw_rig::RigMode::Cw));
        assert_eq!(plan(true, true, tx, 800.0), Err(TuneRefusal::Transmitting));
        let unknown = Some(reading(None, 0.2, cw_rig::RigMode::Cw));
        assert_eq!(
            plan(true, true, unknown, 800.0),
            Err(TuneRefusal::PttUnknown)
        );
        let fm = Some(reading(Some(false), 0.2, cw_rig::RigMode::Other));
        assert_eq!(plan(true, true, fm, 800.0), Err(TuneRefusal::OutOfRange));
        // 800 Hz is 200 Hz above the pitch: the radio goes 200 Hz up, every tone 200 Hz down
        let p = plan(true, true, ok, 800.0).unwrap();
        assert!((p.target_hz - 7_030_200.0).abs() < 1e-9);
        assert!((p.shift_audio_hz + 200.0).abs() < 1e-9);
        // CW-R: the other way round
        let r = Some(reading(Some(false), 0.2, cw_rig::RigMode::CwR));
        let p = plan(true, true, r, 800.0).unwrap();
        assert!((p.target_hz - 7_029_800.0).abs() < 1e-9);
        assert!((p.shift_audio_hz + 200.0).abs() < 1e-9);
    }

    #[test]
    fn nothing_sets_the_frequency_without_a_request_of_the_operator() {
        let (addr, sets, _) = radio("0");
        let link = RigLink::start(&addr, false);
        let s = wait_for(&link, |s| s.state.is_some());
        assert!(s.state.is_some());
        // more than a second of readings, texts, reconnections: no `F` line
        std::thread::sleep(Duration::from_millis(1200));
        assert!(sets.lock().unwrap().is_empty());
        assert!(link.status().tune.is_none());
    }

    #[test]
    fn a_request_sets_the_radio_reads_it_back_and_reports() {
        let (addr, sets, freq) = radio("0");
        let link = RigLink::start(&addr, false);
        wait_for(&link, |s| s.state.is_some());
        let id = link.request_tune(7_030_200.0);
        let s = wait_for(&link, |s| s.tune.is_some());
        let t = s.tune.unwrap();
        assert_eq!(t.id, id);
        assert!((t.result.unwrap() - 7_030_200.0).abs() < 1e-9);
        assert_eq!(sets.lock().unwrap().as_slice(), ["F 7030200"]);
        assert_eq!(*freq.lock().unwrap(), 7_030_200);
    }

    #[test]
    fn a_radio_that_transmits_is_not_set_even_when_asked() {
        let (addr, sets, _) = radio("1");
        let link = RigLink::start(&addr, false);
        wait_for(&link, |s| s.state.is_some());
        link.request_tune(7_030_200.0);
        let s = wait_for(&link, |s| s.tune.is_some());
        assert!(s.tune.unwrap().result.is_err());
        assert!(sets.lock().unwrap().is_empty());
    }

    #[test]
    fn a_request_the_radio_did_not_take_in_time_is_dropped() {
        let (addr, sets, _) = radio("0");
        let mut client = RigctldClient::new(&addr);
        let old = Instant::now()
            .checked_sub(TUNE_SEND_BY + Duration::from_millis(1))
            .unwrap();
        assert!(do_tune(&mut client, 7_030_200.0, old, Pace::SERVER).is_err());
        assert!(sets.lock().unwrap().is_empty());
        assert!(do_tune(&mut client, 7_030_200.0, Instant::now(), Pace::SERVER).is_ok());
    }

    /// The source text of the crate says who may ask for a tuning: the radio is set from one place of the window, and that place is
    /// reached from the waterfall's menu and from `Ctrl+Enter` only (no event of the engine, no text and no data from a server calls it).
    #[test]
    fn the_frequency_read_back_is_known_before_the_next_poll() {
        let state = RigState {
            freq_hz: 7_030_000.0,
            mode: cw_rig::RigMode::Cw,
            ptt: Some(false),
        };
        let mut s = RigStatus {
            state: Some(state),
            ..RigStatus::default()
        };
        s.note_read_back(&Err(TuneFail::NotSent(RigError::Timeout)));
        assert_eq!(s.state.as_ref().unwrap().freq_hz as i64, 7_030_000);
        s.note_read_back(&Ok(7_031_000.0));
        assert_eq!(s.state.as_ref().unwrap().freq_hz as i64, 7_031_000);
        assert!(s.read_at.is_none(), "the rest is as old as before");
    }

    #[test]
    fn only_the_menu_of_the_waterfall_and_the_key_reach_the_setting_of_the_radio() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sources = Vec::new();
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let name = p.file_name().unwrap().to_string_lossy().to_string();
                    sources.push((name, std::fs::read_to_string(&p).unwrap()));
                }
            }
        }
        // up to the module of the tests (a file can have single items for tests before it), and without the files that are only tests
        sources.retain(|(n, _)| n != "tests.rs");
        let code = |t: &str| {
            let end = ["mod tests", "pub(crate) mod tests"]
                .iter()
                .filter_map(|m| t.find(&format!("#[cfg(test)]\n{m}")))
                .min();
            t[..end.unwrap_or(t.len())].to_string()
        };
        let count = |name: &str, pat: &str| {
            sources
                .iter()
                .filter(|(n, _)| n == name)
                .map(|(_, t)| code(t).matches(pat).count())
                .sum::<usize>()
        };
        let total = |pat: &str| {
            sources
                .iter()
                .map(|(_, t)| code(t).matches(pat).count())
                .sum::<usize>()
        };
        // the button of the card: one place sets the click, one takes it
        assert_eq!(total("tune_clicked = "), 1);
        assert_eq!(count("cards.rs", "tune_clicked = "), 1);
        assert_eq!(total("tune_clicked.take()"), 1);
        assert_eq!(total(".take_tune_click()"), 1);
        // no name is used without a call (`CwApp::rig_tune_next(self)`): the definition and the calls are all there is
        let bare = |name: &str| {
            sources
                .iter()
                .flat_map(|(_, t)| code(t).lines().map(str::to_string).collect::<Vec<_>>())
                .filter(|l| !l.trim_start().starts_with("//"))
                .map(|l| l.matches(name).count())
                .sum::<usize>()
        };
        assert_eq!(
            bare("do_tune("),
            3,
            "one definition, the two places of the thread that take a request"
        );
        assert_eq!(bare("request_tune"), 2);
        assert_eq!(bare("rig_tune_here"), 2);
        assert_eq!(bare("rig_tune_next"), 2);
        assert_eq!(bare("rig_tune_back"), 2);
        assert_eq!(bare("rig_tune_place"), 2);
        assert_eq!(bare("start_tune"), 5);
        // the link's request is made in one place, and `set_freq` is called in one place of this crate (the thread of the link)
        assert_eq!(total(".request_tune("), 1);
        assert_eq!(count("rig.rs", ".request_tune("), 1);
        assert_eq!(total(".set_freq("), 1);
        assert_eq!(count("rig.rs", ".set_freq("), 1);
        // N1MM is told one thing, from the client of that link
        assert_eq!(total("send_frequency("), 2, "the definition and one call");
        assert_eq!(count("n1mm.rs", "send_frequency("), 1);
        assert_eq!(total(".send_to("), 1);
        assert_eq!(count("n1mm_tune.rs", ".send_to("), 1);
        // and that place is reached from one call, in the waterfall's menu
        assert_eq!(total(".rig_tune_here("), 1);
        assert_eq!(count("waterfall_ui.rs", ".rig_tune_here("), 1);
        // or from the key
        assert_eq!(total(".start_tune("), 4);
        assert_eq!(count("rig.rs", ".start_tune("), 2);
        assert_eq!(total(".rig_tune_next("), 1);
        assert_eq!(count("app.rs", ".rig_tune_next("), 1);
        // or from the key of the panel of the places to call CQ, whose button is the key too
        assert_eq!(count("cqplace_ui.rs", ".start_tune("), 1);
        assert_eq!(total(".rig_tune_place("), 1);
        assert_eq!(count("app.rs", ".rig_tune_place("), 1);
        assert_eq!(total("cq.clicked = self"), 1);
        assert_eq!(count("cqplace_ui.rs", "cq.clicked = self"), 1);
        assert_eq!(total("cq.clicked.take()"), 1);
        // or from the key of the way back, whose button is the key too
        assert_eq!(count("home.rs", ".start_tune("), 1);
        assert_eq!(total(".rig_tune_back("), 1);
        assert_eq!(count("app.rs", ".rig_tune_back("), 1);
        assert_eq!(total("home_clicked = "), 2);
        assert_eq!(count("cqplace_ui.rs", "home_clicked = "), 1);
        assert_eq!(count("cards.rs", "home_clicked = "), 1);
        assert_eq!(total("home_clicked.take()"), 1);
        assert_eq!(total(".take_home_click()"), 1);
    }

    #[test]
    fn a_station_is_tuned_to_the_pitch_and_only_on_the_band_of_the_radio() {
        let st = |mode, freq_hz| RigState {
            freq_hz,
            mode,
            ptt: Some(false),
        };
        let cw = st(cw_rig::RigMode::Cw, 7_030_000.0);
        let plan = |s: &RigState, rf| plan_station(s, rf, &conv(), false);
        // the display shows the signal at the pitch: the radio goes to the station itself, in tens of hertz
        let p = plan(&cw, 7_030_203.0).unwrap();
        assert!((p.target_hz - 7_030_200.0).abs() < 1e-6);
        assert!((p.shift_audio_hz + 200.0).abs() < 1e-6);
        let p = plan(&st(cw_rig::RigMode::CwR, 7_030_000.0), 7_030_203.0).unwrap();
        assert!((p.target_hz - 7_030_200.0).abs() < 1e-6);
        assert!((p.shift_audio_hz - 200.0).abs() < 1e-6);
        // a sideband dial stands a pitch below the station
        let p = plan(&st(cw_rig::RigMode::Usb, 7_030_000.0), 7_030_800.0).unwrap();
        assert!((p.target_hz - 7_030_200.0).abs() < 1e-6);
        // far away on the same band, then the refusals
        assert!(plan(&cw, 7_005_000.0).is_ok());
        assert_eq!(plan(&cw, 14_025_000.0), Err(TuneRefusal::OtherBand));
        assert!(plan_station(&cw, 14_025_000.0, &conv(), true).is_ok());
        for bad in [7_400_000.0, 9_000_000.0, 0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(plan(&cw, bad), Err(TuneRefusal::OutsideBands), "{bad}");
        }
        // a band the radio cannot be set to, and a mode without a rule
        assert_eq!(
            plan_station(&cw, 144_050_000.0, &conv(), true),
            Err(TuneRefusal::OutOfRange)
        );
        let fm = st(cw_rig::RigMode::Other, 7_030_000.0);
        assert_eq!(plan(&fm, 7_030_200.0), Err(TuneRefusal::OutOfRange));
    }
}
