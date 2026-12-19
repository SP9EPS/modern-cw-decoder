//! The link to the radio (T40.5, M40): a helper thread reads the frequency, mode and PTT of the radio through Hamlib `rigctld` and the
//! window takes the last reading from a shared place (so the GUI thread never waits for the radio, and nothing here runs in the audio callback).
//! The thread is started only when the source "rigctld" or "flrig" is chosen in the settings; with the source off no socket is opened.

use cw_rig::{FlrigClient, RigClient, RigState, RigctldClient};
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
/// The tolerance of the read-back, Hz (the radio may round to its step).
pub const TUNE_TOLERANCE_HZ: f64 = 1.0;
/// The most a sleep of the thread lasts, so that it sees the end of the link soon.
const SLICE: Duration = Duration::from_millis(50);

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
    /// The frequency the radio reported after the setting (Hz), or why it did not tune (text).
    pub result: Result<f64, String>,
}

/// The helper thread that polls a `rigctld`. Dropping the link ends the thread (within a moment, without waiting for it).
pub struct RigLink {
    shared: Arc<Mutex<RigStatus>>,
    quit: Arc<AtomicBool>,
    requests: Sender<(u64, f64)>,
    next_id: AtomicU64,
}

/// The one place that sets the frequency of the radio: only an explicit request of the operator gets here ([`RigLink::request_tune`]).
/// The transmit state is read again just before, and the frequency read back after (within [`TUNE_TOLERANCE_HZ`]).
fn do_tune(client: &mut dyn RigClient, target_hz: f64) -> Result<f64, String> {
    let before = client.poll().map_err(|e| e.to_string())?;
    if before.ptt != Some(false) {
        return Err("transmitting or unknown".into());
    }
    client.set_freq(target_hz).map_err(|e| e.to_string())?;
    let end = Instant::now() + TUNE_READ_BACK;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let st = client.poll().map_err(|e| e.to_string())?;
        if (st.freq_hz - target_hz).abs() <= TUNE_TOLERANCE_HZ {
            return Ok(st.freq_hz);
        }
        if Instant::now() >= end {
            return Err(format!("read back {:.0} Hz", st.freq_hz));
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
}

/// What a tuning will do: the frequency to set and the shift of every tone it causes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TunePlan {
    /// The frequency the radio is set to, Hz.
    pub target_hz: f64,
    /// By how much every audio tone moves when the radio is there, Hz (the station clicked goes to the pitch).
    pub shift_audio_hz: f64,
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
    if !enabled {
        return Err(TuneRefusal::Off);
    }
    if !connected {
        return Err(TuneRefusal::NoRadio);
    }
    let r = reading.filter(|r| !r.stale()).ok_or(TuneRefusal::Stale)?;
    match r.state.ptt {
        Some(true) => return Err(TuneRefusal::Transmitting),
        None => return Err(TuneRefusal::PttUnknown),
        Some(false) => {}
    }
    let target_hz =
        cw_rig::tune_target(&r.state, audio_hz, conv).map_err(|_| TuneRefusal::OutOfRange)?;
    let s = match r.state.mode {
        cw_rig::RigMode::CwR | cw_rig::RigMode::Lsb => -1.0,
        _ => 1.0,
    };
    Ok(TunePlan {
        target_hz,
        shift_audio_hz: -s * (target_hz - r.state.freq_hz),
    })
}

impl RigLink {
    /// Starts reading the radio at `addr` (`host:port` of a `rigctld`, or of an `flrig` when `flrig` is set).
    pub fn start(addr: &str, flrig: bool) -> Self {
        let shared = Arc::new(Mutex::new(RigStatus::default()));
        let quit = Arc::new(AtomicBool::new(false));
        let (s2, q2, addr) = (shared.clone(), quit.clone(), addr.to_string());
        let (requests, rx) = channel::<(u64, f64)>();
        std::thread::spawn(move || {
            let mut client: Box<dyn RigClient> = if flrig {
                Box::new(FlrigClient::new(&addr))
            } else {
                Box::new(RigctldClient::new(&addr))
            };
            while !q2.load(Ordering::Relaxed) {
                // a request of the operator goes first; nothing else in this thread sets the frequency
                while let Ok((id, target)) = rx.try_recv() {
                    let result = do_tune(client.as_mut(), target);
                    if let Ok(mut s) = s2.lock() {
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
                        RETRY_PAUSE
                    }
                };
                let end = Instant::now() + wait;
                while Instant::now() < end && !q2.load(Ordering::Relaxed) {
                    // wait for the next reading, or for a request that must not wait for it
                    if let Ok((id, target)) = rx.recv_timeout(SLICE) {
                        let result = do_tune(client.as_mut(), target);
                        if let Ok(mut s) = s2.lock() {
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
        let _ = self.requests.send((id, target_hz));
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
        // the key holds the kind and the address: a change of either starts a new thread
        let want = match self.extra.rig_source.as_str() {
            "rigctld" => Some(format!("rigctld {}", self.extra.rig_addr)),
            "flrig" => Some(format!("flrig {}", self.extra.rig_flrig_addr)),
            _ => None,
        };
        if want != self.rig_for {
            self.rig = want.as_deref().map(|k| match k.split_once(' ') {
                Some(("flrig", a)) => RigLink::start(a, true),
                Some((_, a)) => RigLink::start(a, false),
                None => RigLink::start(k, false),
            });
            self.rig_for = want;
        }
        if self.rig.is_none() {
            self.rig_pending = None;
        }
        self.take_tune_outcome();
        self.sdr_follow_step();
        self.feed_tx_gate();
        self.log_rig();
        if self.rig_pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.rig.is_some() {
            // the bar shows the frequency of the radio: look again at the pace of the readings
            ctx.request_repaint_after(POLL_INTERVAL);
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
            "rigctld" | "flrig" => {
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

    /// What the radio says now, as one text (the tab "Radio" and the bar): the frequency and mode, "TX" while it transmits, or why there is none.
    pub(crate) fn rig_status_text(&self) -> String {
        use crate::strings::{fill, s as txt};
        if self.rig_pending.is_some() {
            return txt().rig_tuning.to_string();
        }
        if let Some((note, at)) = &self.rig_note {
            if at.elapsed() < RIG_NOTE_SHOWN {
                return note.clone();
            }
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
                let mode = if self.sdr_receiving() { "SDR" } else { mode };
                let mut t = fill(txt().rig_status_qrg, &[&khz_text(r.state.freq_hz), mode]);
                if r.stale() {
                    t = fill(txt().rig_status_stale, &[&t]);
                }
                if r.state.ptt == Some(true) {
                    t = format!("{t} · {}", txt().rig_status_tx);
                }
                t
            }
            None => match self.extra.rig_source.as_str() {
                "rigctld" | "flrig" => txt().rig_status_error.to_string(),
                _ => String::new(),
            },
        }
    }

    /// The label of an axis tick: the radio's kHz when the setting asks for it and the QRG is fresh, else the audio label.
    pub(crate) fn rig_axis_label(&self, audio_hz: f64, audio_label: String) -> String {
        // while a tuning waits for the radio the axis stays in audio: never an old RF axis with the new frequency
        if !self.extra.rig_axis_rf || self.rig_pending.is_some() {
            return audio_label;
        }
        match self.rig_reading() {
            Some(r) if !r.stale() => {
                match cw_rig::audio_to_rf(&r.state, audio_hz, &self.rig_convention()) {
                    Ok(f) => khz_text(f),
                    Err(_) => audio_label,
                }
            }
            _ => audio_label,
        }
    }

    /// "Tune radio here" (T40.6): only the operator's action gets here (the menu of the waterfall). The rules of [`plan_tune`] decide; a
    /// refusal is a note in the status bar and nothing is sent. The radio is set by the link's thread; the confirmation is taken in
    /// [`CwApp::sync_rig`].
    pub(crate) fn rig_tune_here(&mut self, audio_hz: f64) {
        use crate::strings::s as txt;
        if self.rig_pending.is_some() {
            return;
        }
        let connected =
            self.rig.is_some() && matches!(self.extra.rig_source.as_str(), "rigctld" | "flrig");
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
        match plan {
            Err(why) => {
                let t = match why {
                    TuneRefusal::Off => txt().rig_refuse_off,
                    TuneRefusal::NoRadio => txt().rig_refuse_source,
                    TuneRefusal::Stale => txt().rig_refuse_stale,
                    TuneRefusal::Transmitting => txt().rig_refuse_tx,
                    TuneRefusal::PttUnknown => txt().rig_refuse_ptt,
                    TuneRefusal::OutOfRange => txt().rig_refuse_range,
                };
                self.rig_note = Some((t.to_string(), Instant::now()));
            }
            Ok(plan) => {
                if let Some(link) = &self.rig {
                    let id = link.request_tune(plan.target_hz);
                    self.rig_pending = Some(PendingTune {
                        id,
                        plan,
                        since: Instant::now(),
                    });
                }
            }
        }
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
        self.sdr_set_dial(target);
        if self.worker.is_some() {
            self.send(cw_engine::worker::Command::ShiftTracks(-step));
        }
        self.freq_hz -= step;
        self.sent_freq_hz -= step;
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
    /// the window move by the shift the tuning causes (`Command::ShiftTracks`; the exchange cards stay: it is the same station). A
    /// failure or no answer is a note, and the window stays as it was.
    fn take_tune_outcome(&mut self) {
        use crate::strings::{fill, s as txt};
        let Some(p) = self.rig_pending else { return };
        let outcome = self
            .rig
            .as_ref()
            .and_then(|l| l.status().tune)
            .filter(|t| t.id == p.id);
        match outcome {
            Some(TuneOutcome { result: Ok(_), .. }) => {
                self.rig_pending = None;
                // with an SDR following the radio the dial's move does the shift (`sdr_follow_step`)
                if !self.sdr_follows() {
                    let d = p.plan.shift_audio_hz;
                    if self.worker.is_some() {
                        self.send(cw_engine::worker::Command::ShiftTracks(d));
                    }
                    // the engine moved its mode's frequency with the spectrum: the window follows without sending the mode again
                    self.freq_hz += d;
                    self.sent_freq_hz += d;
                }
            }
            Some(TuneOutcome { result: Err(e), .. }) => {
                self.rig_pending = None;
                self.rig_note = Some((fill(txt().rig_tune_failed, &[&e]), Instant::now()));
            }
            None if p.since.elapsed() > TUNE_GIVE_UP => {
                self.rig_pending = None;
                self.rig_note = Some((fill(txt().rig_tune_failed, &["no answer"]), Instant::now()));
            }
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
mod tests {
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
    type Radio = (String, Arc<Mutex<Vec<String>>>, Arc<Mutex<u64>>);

    fn radio(ptt: &'static str) -> Radio {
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

    /// The source text of the crate says who may ask for a tuning: the radio is set from one place of the window, and that place is
    /// reached from the waterfall's menu only (no event of the engine, no text and no data from a server calls it).
    #[test]
    fn only_the_menu_of_the_waterfall_reaches_the_setting_of_the_radio() {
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
        let code = |t: &str| t.split("#[cfg(test)]").next().unwrap_or("").to_string();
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
        // the link's request is made in one place, and `set_freq` is called in one place of this crate (the thread of the link)
        assert_eq!(total(".request_tune("), 1);
        assert_eq!(count("rig.rs", ".request_tune("), 1);
        assert_eq!(total(".set_freq("), 1);
        assert_eq!(count("rig.rs", ".set_freq("), 1);
        // and that place is reached from one call, in the waterfall's menu
        assert_eq!(total(".rig_tune_here("), 1);
        assert_eq!(count("waterfall_ui.rs", ".rig_tune_here("), 1);
    }
}
