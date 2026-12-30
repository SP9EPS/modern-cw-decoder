//! Mode "Receiver" (T44.5, M44): the IQ stream of an SDR becomes the audio of an ordinary SSB receiver, which the
//! engine decodes exactly as it decodes sound from a sound card. The receiver is tuned to a dial frequency `F`; a CW
//! signal at RF `F + f` is heard as a tone at `f` Hz. The audio window is [`WINDOW_LO_HZ`]..[`WINDOW_HI_HZ`] (150 to
//! 3850 Hz), 8 kHz, mono.
//!
//! The chain: mix the window centre (`F + 2000 Hz`) to zero, decimate to 8 kHz with [`crate::decimate::Decimator`]
//! (flat to +-3200 Hz), narrow it to the +-1850 Hz window with a 8 kHz FIR (so a signal below the dial, whose image would
//! land in the window, is rejected), move the window up by 2000 Hz (at 8 kHz that is a
//! multiplication by `j^n`) and take the real part. Optionally a slow automatic gain keeps the level in the range the
//! decoders were trained on. The output is a pure function of the input frames, whatever the block sizes.

use crate::decimate::{kaiser_lowpass, DecimateError, Decimator};
use crate::record::{Recorder, RecorderConfig, RecorderView};
use crate::CommandAnswer;
use crate::{
    Command, CountersSnapshot, Frame, LinkState, MarkKind, Monitor, Piece, Receiver, Settings,
};
use cw_engine::hole::SHORT_HOLE_S;
use cw_engine::AudioSource;
use cw_iq::band_level::BandLevel;
use cw_iq::listen::Agc;
use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Audio sample rate (Hz).
pub const AUDIO_RATE: u32 = 8000;
/// Lowest frequency of the audio window (Hz).
pub const WINDOW_LO_HZ: f64 = 150.0;
/// Highest frequency of the audio window (Hz).
pub const WINDOW_HI_HZ: f64 = 3850.0;
/// Centre of the audio window (Hz).
pub const WINDOW_CENTER_HZ: f64 = 2000.0;
/// Where the dial sits relative to the centre of the stream after a retune: the window is 150 to 3850 Hz above the dial, so the
/// centre (with the DC spike of the receiver) stays well outside it.
pub const CENTER_BELOW_DIAL_HZ: f64 = 15_000.0;
/// The window must stay at least this far from the centre (Hz): the DC spike and the 1/f noise of a direct-conversion receiver.
pub const MIN_FROM_CENTER_HZ: f64 = 6_000.0;
/// The window may go this far from the centre as a fraction of the sample rate before the SDR is retuned.
pub const MAX_FROM_CENTER: f64 = 0.35;

/// The centre the SDR is tuned to for a dial frequency.
pub fn center_for(dial_hz: f64) -> f64 {
    dial_hz - CENTER_BELOW_DIAL_HZ
}

/// Whether the dial has moved so far from the centre (or so close to it) that the SDR must be tuned again.
pub fn needs_retune(dial_hz: f64, center_hz: f64, rate: u32) -> bool {
    let away = (dial_hz + WINDOW_CENTER_HZ - center_hz).abs();
    !(MIN_FROM_CENTER_HZ..=MAX_FROM_CENTER * f64::from(rate)).contains(&away)
}
/// Half of the window (Hz).
const WINDOW_HALF_HZ: f64 = 1850.0;
/// The rotation of the mixer is renormalised every this many input frames.
const RENORM: u64 = 1024;
/// Edge of the stop band of the window filter (Hz from the window centre): 300 Hz transition.
const WINDOW_STOP_HZ: f64 = 2150.0;
/// Attenuation of the window filter (dB).
const WINDOW_ATTEN_DB: f64 = 80.0;
/// Longest gap that is filled with silence (seconds); a longer or unknown loss only restarts the filters.
const MAX_FILL_S: f64 = 5.0;
/// After a reopening the frames wait until there are so many seconds of them, to measure the noise of the band (T44.46d) ...
const BACK_LOOK_S: f64 = 0.25;
/// ... and at least so many.
const BACK_LOOK_FRAMES: usize = 4096;
/// When they are let go earlier, with fewer than so many nothing is compared.
const BACK_LEAST_FRAMES: usize = 2048;
/// A level of the band within so many dB of the one before changes nothing.
const BACK_SAME_DB: f64 = 3.0;
/// A difference beyond so many dB is no measurement (e.g. a receiver that hands out zeros, or nearly, in its first moments).
const BACK_MOST_DB: f64 = 40.0;

/// The frames of a reopened receiver that wait to be measured, and the level of the band before.
struct Waiting {
    before: f64,
    frames: Vec<Frame>,
}

/// Errors of the converter set-up.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum RxError {
    /// The decimator cannot be made (the sample rate is not a multiple of 8000 Hz or has a large prime factor).
    #[error("{0}")]
    Decimate(DecimateError),
    /// The audio window does not fit in the band the SDR delivers.
    #[error("the window {lo:.0}..{hi:.0} Hz relative to the centre does not fit in the +-{half:.0} Hz of the stream")]
    OutOfBand {
        /// Lower edge of the window relative to the centre (Hz).
        lo: f64,
        /// Upper edge (Hz).
        hi: f64,
        /// Half of the sample rate (Hz).
        half: f64,
    },
}

/// The converter from IQ frames to receiver audio.
pub struct SsbConverter {
    in_rate: u32,
    center_hz: f64,
    tune_hz: f64,
    dec: Decimator,
    taps: Vec<f32>,
    hist: Vec<Frame>,
    agc: Option<Agc>,
    /// The noise of the whole band, kept with the automatic gain (T44.46d).
    band: Option<BandLevel>,
    waiting: Option<Waiting>,
    gain: f32,
    rot: (f64, f64),
    step: (f64, f64),
    n_in: u64,
    n_audio: u64,
    mixed: Vec<Frame>,
    z: Vec<Frame>,
}

impl SsbConverter {
    /// A converter for a stream of `in_rate` frames per second centred on `center_hz`, tuned to `tune_hz` (the dial).
    /// With `agc` a slow automatic gain sets the level; without it the audio is multiplied by `gain` (linear).
    pub fn new(
        in_rate: u32,
        center_hz: f64,
        tune_hz: f64,
        agc: bool,
        gain: f32,
    ) -> Result<Self, RxError> {
        let dec = Decimator::new(in_rate, AUDIO_RATE).map_err(RxError::Decimate)?;
        let mut c = SsbConverter {
            in_rate,
            center_hz,
            tune_hz,
            dec,
            taps: kaiser_lowpass(
                f64::from(AUDIO_RATE),
                WINDOW_HALF_HZ,
                WINDOW_STOP_HZ,
                WINDOW_ATTEN_DB,
            )
            .iter()
            .map(|&t| t as f32)
            .collect(),
            hist: Vec::new(),
            agc: agc.then(Agc::new),
            // (a rate that has a decimator has a spectrum too)
            band: agc.then(|| BandLevel::new(in_rate).ok()).flatten(),
            waiting: None,
            gain,
            rot: (1.0, 0.0),
            step: (1.0, 0.0),
            n_in: 0,
            n_audio: 0,
            mixed: Vec::new(),
            z: Vec::new(),
        };
        c.set_mixer()?;
        Ok(c)
    }

    /// The mixing frequency (Hz): the window centre relative to the centre of the stream.
    fn mix_hz(&self) -> f64 {
        self.tune_hz + WINDOW_CENTER_HZ - self.center_hz
    }

    fn set_mixer(&mut self) -> Result<(), RxError> {
        let m = self.mix_hz();
        let half = f64::from(self.in_rate) / 2.0;
        if m.abs() + WINDOW_HALF_HZ > half {
            return Err(RxError::OutOfBand {
                lo: m - WINDOW_HALF_HZ,
                hi: m + WINDOW_HALF_HZ,
                half,
            });
        }
        let w = -TAU * m / f64::from(self.in_rate);
        self.step = (w.cos(), w.sin());
        Ok(())
    }

    /// Retunes inside the stream (the dial moves, the stream does not). The phase of the mixer stays continuous; the
    /// filters keep their state. Fails when the window would not fit in the band.
    pub fn set_tune(&mut self, tune_hz: f64) -> Result<(), RxError> {
        let old = self.tune_hz;
        self.tune_hz = tune_hz;
        self.set_mixer().inspect_err(|_| self.tune_hz = old)
    }

    /// The dial frequency (Hz).
    pub fn tune_hz(&self) -> f64 {
        self.tune_hz
    }

    /// The radio frequency of a tone of the audio (Hz).
    pub fn rf_of_audio(&self, audio_hz: f64) -> f64 {
        self.tune_hz + audio_hz
    }

    /// The SDR was retuned to a new centre: the filters restart (the signal jumped).
    pub fn set_center(&mut self, center_hz: f64) -> Result<(), RxError> {
        let old = self.center_hz;
        self.center_hz = center_hz;
        if let Err(e) = self.set_mixer() {
            self.center_hz = old;
            return Err(e);
        }
        self.moved_from(old);
        self.restart();
        Ok(())
    }

    /// The SDR was retuned to a new centre and the dial is `tune_hz` (a jump of the dial that is wider than the stream has both change at
    /// once): the filters restart. Fails (nothing changes) when the window would not fit in the band.
    pub fn set_center_tune(&mut self, center_hz: f64, tune_hz: f64) -> Result<(), RxError> {
        let (old_c, old_t) = (self.center_hz, self.tune_hz);
        self.center_hz = center_hz;
        self.tune_hz = tune_hz;
        if let Err(e) = self.set_mixer() {
            self.center_hz = old_c;
            self.tune_hz = old_t;
            return Err(e);
        }
        self.moved_from(old_c);
        self.restart();
        Ok(())
    }

    /// Restarts the filters (after a loss of frames or a jump of the signal); the audio clock and the gain go on.
    pub fn restart(&mut self) {
        if let Ok(d) = Decimator::new(self.in_rate, AUDIO_RATE) {
            self.dec = d;
        }
        self.rot = (1.0, 0.0);
        self.hist.clear();
    }

    /// The centre of the stream is no longer `old`: the noise measured there says nothing of the new one.
    fn moved_from(&mut self, old: f64) {
        #[allow(clippy::float_cmp)]
        if self.center_hz != old {
            if let Some(band) = self.band.as_mut() {
                band.forget();
            }
        }
    }

    /// The receiver was opened again (T44.46d): with a level of the band from before, the next frames wait to be measured against it.
    fn came_back(&mut self) {
        if let Some(before) = self.band.as_ref().and_then(BandLevel::usual) {
            self.waiting = Some(Waiting {
                before,
                frames: Vec::new(),
            });
        }
    }

    /// Lets frames that wait after a reopening go, into `out` (before anything else happens to the stream). Without any it goes on waiting.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        if self.waiting.as_ref().is_some_and(|w| !w.frames.is_empty()) {
            self.release(out);
        }
    }

    /// Compares the band of the waiting frames (of the first [`SsbConverter::look_frames`] of them) with the level before, takes the automatic
    /// gain to the new level and converts them all.
    fn release(&mut self, out: &mut Vec<f32>) {
        let Some(w) = self.waiting.take() else {
            return;
        };
        let part = &w.frames[..w.frames.len().min(self.look_frames())];
        if let Some(band) = self.band.as_mut() {
            if part.len() >= BACK_LEAST_FRAMES {
                if let Some(now) = band.of(part) {
                    // zero, not a number or an absurd difference is no measurement: the gain stays
                    let ratio = now / w.before;
                    let db = 10.0 * ratio.log10();
                    let measured = now > 0.0 && w.before > 0.0 && db.abs() <= BACK_MOST_DB;
                    if measured && db.abs() > BACK_SAME_DB {
                        band.scale(ratio);
                        if let Some(agc) = self.agc.as_mut() {
                            agc.scale(ratio.sqrt());
                        }
                    }
                }
            }
        }
        self.convert(&w.frames, out);
    }

    /// The frames that wait after a reopening before they are measured.
    fn look_frames(&self) -> usize {
        ((BACK_LOOK_S * f64::from(self.in_rate)).ceil() as usize).max(BACK_LOOK_FRAMES)
    }

    /// The ratio of the input rate to the audio rate.
    pub fn ratio(&self) -> u32 {
        self.dec.ratio()
    }

    /// Delay of the conversion in input frames.
    pub fn delay_frames(&self) -> f64 {
        self.dec.delay_frames()
            + (self.taps.len() as f64 - 1.0) / 2.0 * f64::from(self.in_rate / AUDIO_RATE)
    }

    /// Feeds frames and appends the audio they complete to `out`. Frames of a reopened receiver wait for at most [`BACK_LOOK_S`] (T44.46d).
    pub fn process(&mut self, input: &[Frame], out: &mut Vec<f32>) {
        let need = self.look_frames();
        match self.waiting.as_mut() {
            Some(w) => {
                w.frames.extend_from_slice(input);
                if w.frames.len() >= need {
                    self.release(out);
                }
            }
            None => self.convert(input, out),
        }
    }

    fn convert(&mut self, input: &[Frame], out: &mut Vec<f32>) {
        if let Some(band) = self.band.as_mut() {
            band.hear(input);
        }
        self.mixed.clear();
        self.mixed.reserve(input.len());
        for &(i, q) in input {
            let (i, q) = (f64::from(i), f64::from(q));
            self.mixed.push((
                (i * self.rot.0 - q * self.rot.1) as f32,
                (i * self.rot.1 + q * self.rot.0) as f32,
            ));
            let r = (
                self.rot.0 * self.step.0 - self.rot.1 * self.step.1,
                self.rot.0 * self.step.1 + self.rot.1 * self.step.0,
            );
            self.rot = r;
            self.n_in += 1;
            if self.n_in.is_multiple_of(RENORM) {
                let mag = (self.rot.0 * self.rot.0 + self.rot.1 * self.rot.1).sqrt();
                self.rot = (self.rot.0 / mag, self.rot.1 / mag);
            }
        }
        self.z.clear();
        self.dec.process(&self.mixed, &mut self.z);
        // the window filter: valid convolution over the history kept between calls
        self.hist.extend_from_slice(&self.z);
        let n = self.taps.len();
        let mut used = 0;
        let start = out.len();
        while used + n <= self.hist.len() {
            let (mut a, mut b) = (0.0f32, 0.0f32);
            for (t, &(x, y)) in self.taps.iter().zip(&self.hist[used..used + n]) {
                a += t * x;
                b += t * y;
            }
            used += 1;
            let v = match self.n_audio % 4 {
                0 => a,
                1 => -b,
                2 => -a,
                _ => b,
            };
            out.push(v * self.gain);
            self.n_audio += 1;
        }
        self.hist.drain(..used);
        if let Some(agc) = self.agc.as_mut() {
            agc.process(&mut out[start..]);
        }
    }
}

/// Lets another thread change the dial frequency of a running [`SdrAudioSource`].
#[derive(Clone, Debug)]
pub struct TuneHandle(Arc<AtomicU64>);

impl TuneHandle {
    /// Sets the dial frequency (Hz); it takes effect at the next read.
    pub fn set(&self, tune_hz: f64) {
        self.0.store(tune_hz.to_bits(), Ordering::Relaxed);
    }
    /// Sets `to` unless another frequency than `from` was set meanwhile.
    fn replace(&self, from: f64, to: f64) {
        let _ = self.0.compare_exchange(
            from.to_bits(),
            to.to_bits(),
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
    /// The frequency last set.
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Audio samples after a change of the dial or the centre in which the audio still carries the old mixing (the delay of the
/// conversion is about 85 samples; this is with margin).
pub const AXIS_GUARD: u64 = 128;
/// Peak (linear, full scale 1.0) from which the input counts as overdriven: -1 dBFS.
pub const OVERLOAD_PEAK: f32 = 0.891;
/// How long the overload indicator stays on after the last overdrive.
pub const OVERLOAD_HOLD: Duration = Duration::from_secs(2);
/// Frames lost this soon after a receiver began to deliver (again) belong to its opening and light no overload.
const OPENING_LOSS: Duration = Duration::from_secs(1);
/// Silence put into the sound when the receiver is back after an outage, seconds: the decoders, the second opinion and the cards end there what
/// was being sent, as after any long pause. It is what the place gets in all: the silence that stands for frames lost right before the return counts
/// into it (T44.43c: a stall says both, and two silences of 3 s made the decoders read noise as a key).
pub const BACK_SILENCE_S: f64 = 3.0;
/// The sound dies away into that silence and comes back out of it over so many samples (10 ms): cut off at once, a tone would click through the whole
/// spectrum, and a letter could come of it.
const SOFT_EDGE: usize = 80;
/// How many times a receiver came back are remembered.
const CLOCK_KEEP: usize = 256;
/// How many changes of the axis are remembered.
const AXIS_KEEP: usize = 2048;

/// A change of what the audio means: from audio sample `audio_index` of the stream the tone `f` Hz is at RF `dial_hz + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisChange {
    /// Index (8 kHz samples since the start of the audio) from which the change holds.
    pub audio_index: u64,
    /// The dial frequency (Hz).
    pub dial_hz: f64,
    /// The centre frequency of the SDR (Hz).
    pub center_hz: f64,
}

/// The receiver came back after an outage: at this sample of the sound it was this hour (T44.41). The sample lies in the middle of the silence
/// at that place ([`BACK_SILENCE_S`], or longer lost frames), so that nothing that was sent is near it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockPoint {
    /// Index (8 kHz samples since the start of the audio).
    pub audio_index: u64,
    /// Unix time, seconds.
    pub unix_s: f64,
}

/// Answers of the receiver kept for the display and the bridge.
const ANSWERS_KEPT: usize = 64;

/// The changes on their way to the receiver and its answers.
#[derive(Default)]
struct Changes {
    /// The number of the last change asked for.
    asked: u64,
    queued: VecDeque<(u64, Command)>,
    /// Sent to the receiver: its number and ours.
    sent: VecDeque<(u64, u64)>,
    /// Those of them that are retunes (our numbers).
    sent_retunes: Vec<u64>,
    /// The centre of the last retune asked for and not yet seen in the settings (the monitor lags the commands).
    want_center: Option<f64>,
    answers: VecDeque<CommandAnswer>,
}

impl Changes {
    fn ask(&mut self, c: Command) -> u64 {
        if let Command::Retune(center) = &c {
            self.want_center = Some(*center);
        }
        self.asked += 1;
        self.queued.push_back((self.asked, c));
        self.asked
    }

    /// Whether a retune has not been answered yet.
    fn retunes(&self) -> bool {
        !self.sent_retunes.is_empty()
            || self
                .queued
                .iter()
                .any(|(_, c)| matches!(c, Command::Retune(_)))
    }
}

/// What the display needs to know of the running receiver.
#[derive(Clone, Debug)]
pub struct SdrStatus {
    /// The state of the link.
    pub link: LinkState,
    /// The counters.
    pub counters: CountersSnapshot,
    /// The settings in force.
    pub settings: Settings,
    /// The text of the last error, or of the fault that stopped the source (empty when none). A refused change is not here: see
    /// [`SdrHandle::answers_after`].
    pub error: String,
    /// The input was overdriven (peak at least [`OVERLOAD_PEAK`], or frames were lost) within the last [`OVERLOAD_HOLD`]. Never while the link brings
    /// nothing: what is lost when a receiver goes away and comes back is an outage, and `link` says so.
    pub overload: bool,
    /// The highest peak since the previous status, dBFS (`None` when no frames came).
    pub peak_dbfs: Option<f32>,
    /// The dial frequency now (Hz).
    pub dial_hz: f64,
}

#[derive(Default)]
struct OverloadMemo {
    seen: CountersSnapshot,
    until: Option<Instant>,
    /// Since when the receiver delivers without a break (`None` while it does not).
    running: Option<Instant>,
}

impl OverloadMemo {
    /// Whether the overload light is on at `now`, from the state of the link, the peak since the last look and the counters.
    fn look(
        &mut self,
        now: Instant,
        link: LinkState,
        peak: f32,
        counters: CountersSnapshot,
    ) -> bool {
        let lost = counters.lost_frames > self.seen.lost_frames
            || counters.overflows > self.seen.overflows
            || counters.ring_drops > self.seen.ring_drops;
        self.seen = counters;
        if link != LinkState::Running {
            (self.until, self.running) = (None, None);
            return false;
        }
        let since = *self.running.get_or_insert(now);
        if peak >= OVERLOAD_PEAK || lost && now.duration_since(since) >= OPENING_LOSS {
            self.until = Some(now + OVERLOAD_HOLD);
        }
        self.until.is_some_and(|u| now < u)
    }
}

/// A cloneable handle to a running [`SdrAudioSource`] that has moved into the engine: tune, send commands, read the state and
/// the log of the axis. Nothing here blocks the audio thread for more than a short lock.
#[derive(Clone)]
pub struct SdrHandle {
    tune: TuneHandle,
    monitor: Monitor,
    changes: Arc<Mutex<Changes>>,
    axis: Arc<Mutex<Vec<AxisChange>>>,
    clock: Arc<Mutex<VecDeque<ClockPoint>>>,
    memo: Arc<Mutex<OverloadMemo>>,
    rec: Arc<Mutex<Option<Option<Recorder>>>>,
    fault: Arc<Mutex<String>>,
}

impl SdrHandle {
    /// Sets the dial frequency; it takes effect at the next read of the audio.
    pub fn set_dial(&self, dial_hz: f64) {
        self.tune.set(dial_hz);
    }

    /// Moves the dial; retunes the SDR first when the window would leave the band the stream covers (`rate` = frames per second).
    /// Returns the number of the retune, if one was needed. When the SDR refuses it, the dial goes back to the one that is received.
    pub fn move_dial(&self, dial_hz: f64, rate: u32) -> Option<u64> {
        let retune = needs_retune(dial_hz, self.effective_center(), rate);
        // both under one lock: the refusal of an older jump must not put back the dial of this one
        let mut ch = self.changes.lock().unwrap_or_else(|p| p.into_inner());
        self.set_dial(dial_hz);
        retune.then(|| ch.ask(Command::Retune(center_for(dial_hz))))
    }

    /// The centre the stream has or is about to have: the last retune asked for until the settings show it, else the settings'.
    fn effective_center(&self) -> f64 {
        let seen = self.monitor.settings().center_hz;
        match self.changes.lock() {
            Ok(mut w) => match w.want_center {
                Some(c) if (c - seen).abs() >= 1.0 => c,
                _ => {
                    w.want_center = None;
                    seen
                }
            },
            Err(_) => seen,
        }
    }

    /// The dial frequency asked for last.
    pub fn dial_hz(&self) -> f64 {
        self.tune.get()
    }

    /// Asks the device for a change (applied between reads; a retune also moves the centre of the axis). Returns the number that the
    /// answer will carry (see [`Self::answers_after`]).
    pub fn command(&self, c: Command) -> u64 {
        self.changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .ask(c)
    }

    /// The answers of the device to the changes after the number `id` (0: all that are kept, the last 64), in order.
    pub fn answers_after(&self, id: u64) -> Vec<CommandAnswer> {
        self.changes
            .lock()
            .map(|ch| ch.answers.iter().filter(|a| a.id > id).cloned().collect())
            .unwrap_or_default()
    }

    /// The settings in force now.
    pub fn settings(&self) -> Settings {
        self.monitor.settings()
    }

    /// The state for the display; `now` is the clock. Reading takes the peak since the last call, so one display thread calls it.
    pub fn status(&self, now: Instant) -> SdrStatus {
        let counters = self.monitor.counters().snapshot();
        let peak = self.monitor.counters().take_peak();
        let link = self.monitor.link_state();
        let overload = self
            .memo
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .look(now, link, peak, counters);
        SdrStatus {
            link,
            counters,
            settings: self.monitor.settings(),
            error: {
                let fault = self.fault.lock().map(|f| f.clone()).unwrap_or_default();
                if fault.is_empty() {
                    self.monitor.last_fault()
                } else {
                    fault
                }
            },
            overload,
            peak_dbfs: (peak > 0.0).then(|| 20.0 * peak.log10()),
            dial_hz: self.tune.get(),
        }
    }

    /// The axis that holds for the whole stretch `start..end` of the audio (sample indices), or `None` when a change falls in it or
    /// came less than [`AXIS_GUARD`] samples before its start (the audio of such a stretch is not entirely on one axis).
    pub fn axis_for(&self, start: u64, end: u64) -> Option<AxisChange> {
        let log = self.axis.lock().ok()?;
        let c = log.iter().rev().find(|c| c.audio_index <= end)?;
        (c.audio_index + AXIS_GUARD <= start || c.audio_index == 0 && start == 0).then_some(*c)
    }

    /// The times the receiver came back after an outage, from the audio sample `after` on (0: all that are kept), in order. A point is here before
    /// the audio after it leaves the source.
    pub fn clock_after(&self, after: u64) -> Vec<ClockPoint> {
        let Ok(log) = self.clock.lock() else {
            return Vec::new();
        };
        let new = log.iter().filter(|p| p.audio_index > after);
        new.copied().collect()
    }

    /// Starts recording the raw IQ stream (see [`crate::record`]); the first file is opened here, so a failure is the answer. The view
    /// shows the progress. A recording that is already running is closed when the source next reads.
    pub fn record_start(&self, cfg: RecorderConfig) -> Result<RecorderView, String> {
        let (r, view) = Recorder::start(cfg)?;
        if let Ok(mut p) = self.rec.lock() {
            *p = Some(Some(r));
        }
        Ok(view)
    }

    /// Stops the recording (the file is closed when the source next reads, or when it is dropped).
    pub fn record_stop(&self) {
        if let Ok(mut p) = self.rec.lock() {
            *p = Some(None);
        }
    }

    /// The axis changes in order (the first is the start of the stream).
    pub fn axis_log(&self) -> Vec<AxisChange> {
        self.axis.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

/// The part of the sound that is left `k` samples into an edge of [`SOFT_EDGE`] samples, from nearly 1 to nearly 0.
fn edge_gain(k: usize) -> f32 {
    let u = (k as f64 + 0.5) / SOFT_EDGE as f64;
    (0.5 + 0.5 * (std::f64::consts::PI * u).cos()) as f32
}

/// What was handed out cannot be made softer any more: `sound` (its end) goes on backwards into the silence that follows it and dies away there.
fn dying_away(sound: &[f32]) -> Vec<f32> {
    let end = sound.iter().rev().take(SOFT_EDGE).enumerate();
    end.map(|(k, x)| x * edge_gain(k)).collect()
}

/// An SDR [`Receiver`] as an [`AudioSource`] for the engine: reads the frames that have arrived, converts them and hands
/// out the audio. A gap of known length becomes silence of the same length; a retune or a loss of unknown length restarts the
/// filters. A receiver that comes back after an outage brings [`BACK_SILENCE_S`] of silence and a [`ClockPoint`]. Never blocks.
pub struct SdrAudioSource {
    rx: Receiver,
    conv: SsbConverter,
    tune: TuneHandle,
    audio: Vec<f32>,
    /// The last [`SOFT_EDGE`] samples of the audio before `audio`.
    last: Vec<f32>,
    /// How many samples of the edge after an outage are still to come.
    rising: usize,
    head: usize,
    scratch: Vec<f32>,
    drained_end: bool,
    error: Option<String>,
    produced: u64,
    changes: Arc<Mutex<Changes>>,
    axis: Arc<Mutex<Vec<AxisChange>>>,
    clock: Arc<Mutex<VecDeque<ClockPoint>>>,
    memo: Arc<Mutex<OverloadMemo>>,
    rec: Arc<Mutex<Option<Option<Recorder>>>>,
    recorder: Option<Recorder>,
    fault: Arc<Mutex<String>>,
    /// The holes in the audio that are not read yet: the index of the first sample after each, and the seconds of silence that it begins with.
    holes: VecDeque<(u64, f64)>,
    /// The one before the samples of the last `read`.
    hole: Option<f64>,
    /// The silence that stands for lost frames at the end of what was made so far: the index after it, and its samples. Sound after it moves the
    /// end on, and it is not the end any more.
    filled: (u64, u64),
}

impl SdrAudioSource {
    /// Starts converting what `rx` delivers; `tune_hz` is the dial frequency, `agc` the automatic gain. The stream rate and centre
    /// are taken from `rx.settings()`.
    pub fn new(rx: Receiver, tune_hz: f64, agc: bool) -> Result<Self, RxError> {
        let s = rx.settings();
        let conv = SsbConverter::new(s.sample_rate, s.center_hz, tune_hz, agc, 1.0)?;
        Ok(SdrAudioSource {
            rx,
            conv,
            tune: TuneHandle(Arc::new(AtomicU64::new(tune_hz.to_bits()))),
            audio: Vec::new(),
            last: Vec::new(),
            rising: 0,
            head: 0,
            scratch: Vec::new(),
            drained_end: false,
            error: None,
            produced: 0,
            changes: Arc::new(Mutex::new(Changes::default())),
            axis: Arc::new(Mutex::new(vec![AxisChange {
                audio_index: 0,
                dial_hz: tune_hz,
                center_hz: s.center_hz,
            }])),
            clock: Arc::new(Mutex::new(VecDeque::new())),
            memo: Arc::new(Mutex::new(OverloadMemo::default())),
            rec: Arc::new(Mutex::new(None)),
            recorder: None,
            fault: Arc::new(Mutex::new(String::new())),
            holes: VecDeque::new(),
            hole: None,
            filled: (0, 0),
        })
    }

    /// A handle for the display and the controls, usable after the source has moved into the engine.
    pub fn handle(&self) -> SdrHandle {
        SdrHandle {
            tune: self.tune.clone(),
            monitor: self.rx.monitor(),
            changes: Arc::clone(&self.changes),
            axis: Arc::clone(&self.axis),
            clock: Arc::clone(&self.clock),
            memo: Arc::clone(&self.memo),
            rec: Arc::clone(&self.rec),
            fault: Arc::clone(&self.fault),
        }
    }

    fn note_axis(&mut self) {
        if let Ok(mut log) = self.axis.lock() {
            log.push(AxisChange {
                audio_index: self.produced,
                dial_hz: self.conv.tune_hz(),
                center_hz: self.conv.center_hz,
            });
            if log.len() > AXIS_KEEP {
                let drop = log.len() - AXIS_KEEP;
                log.drain(..drop);
            }
        }
    }

    /// A handle to change the dial frequency from another thread.
    pub fn tune_handle(&self) -> TuneHandle {
        self.tune.clone()
    }

    /// The underlying receiver (counters, link state, commands).
    pub fn receiver(&mut self) -> &mut Receiver {
        &mut self.rx
    }

    /// Why the source stopped, when the stream became unusable (a rate or centre the converter cannot take).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Hands the changes asked for to the device and takes its answers. A refused retune puts the dial back to the one received.
    fn exchange(&mut self) {
        let changes = Arc::clone(&self.changes);
        let Ok(mut ch) = changes.lock() else {
            return;
        };
        let mut answers: Vec<CommandAnswer> = Vec::new();
        while let Some((id, c)) = ch.queued.pop_front() {
            match self.rx.command(c.clone()) {
                Ok(n) => {
                    ch.sent.push_back((n, id));
                    if matches!(c, Command::Retune(_)) {
                        ch.sent_retunes.push(id);
                    }
                }
                Err(crate::SdrError::QueueFull) => {
                    // the device thread has not caught up: again at the next read
                    ch.queued.push_front((id, c));
                    break;
                }
                Err(e) => answers.push(CommandAnswer {
                    id,
                    command: c,
                    result: Err(e.to_string()),
                }),
            }
        }
        while let Some(a) = self.rx.take_answer() {
            // a change made on the receiver directly has no number here
            if let Some(at) = ch.sent.iter().position(|(n, _)| *n == a.id) {
                if let Some((_, id)) = ch.sent.remove(at) {
                    ch.sent_retunes.retain(|r| *r != id);
                    answers.push(CommandAnswer { id, ..a });
                }
            }
        }
        for a in answers {
            if let (Command::Retune(c), Err(_)) = (&a.command, &a.result) {
                // a later retune is still on its way with a dial of its own
                if ch.want_center == Some(*c) {
                    ch.want_center = None;
                    let asked = self.tune.get();
                    // the dial fits the old centre after all (only the spike of the SDR is close): it is the one received
                    if self.conv.tune_hz() != asked {
                        if self.conv.set_tune(asked).is_ok() {
                            self.note_axis();
                        } else {
                            self.tune.replace(asked, self.conv.tune_hz());
                        }
                    }
                }
            }
            if ch.answers.len() == ANSWERS_KEPT {
                ch.answers.pop_front();
            }
            ch.answers.push_back(a);
        }
    }

    /// Moves what has arrived into the audio queue. Returns the number of frames taken.
    fn pump(&mut self) -> usize {
        // changes the display asked for: commands to the device first, then the dial
        self.exchange();
        let pending = self.rec.lock().ok().and_then(|mut p| p.take());
        if let Some(new) = pending {
            self.recorder = new;
        }
        let want = self.tune.get();
        if want != self.conv.tune_hz() {
            // a dial that is out of the window of the stream waits for the retune mark of the SDR (the centre moves with it): it is
            // not an error, the old frames go on at the old dial
            if self.conv.set_tune(want).is_ok() {
                self.note_axis();
            }
        }
        let mut produced = self.produced;
        let wanted_dial = self.tune.clone();
        // without a retune on its way nothing will bring a centre for a dial that does not fit
        let settled = self.changes.lock().is_ok_and(|ch| !ch.retunes());
        let mut changes: Vec<AxisChange> = Vec::new();
        let mut back: Vec<ClockPoint> = Vec::new();
        let recorder = &self.recorder;
        let (last, rising) = (&self.last, &mut self.rising);
        let (holes, gap) = (&mut self.holes, &mut self.filled);
        let (conv, audio, scratch, error) = (
            &mut self.conv,
            &mut self.audio,
            &mut self.scratch,
            &mut self.error,
        );
        // the audio of the converter goes on, softly after an outage
        let add =
            |sound: &mut Vec<f32>, audio: &mut Vec<f32>, rising: &mut usize, produced: &mut u64| {
                for x in sound.iter_mut().take(*rising) {
                    *rising -= 1;
                    *x *= edge_gain(*rising);
                }
                audio.extend_from_slice(sound);
                *produced += sound.len() as u64;
                sound.clear();
            };
        let mut sink = |p: Piece<'_>| {
            // frames that wait after a reopening go on before anything that a mark does to the stream
            if matches!(p, Piece::Mark(_)) {
                conv.flush(scratch);
                add(scratch, audio, rising, &mut produced);
            }
            match p {
                Piece::Frames(f) => {
                    if let Some(r) = recorder {
                        r.frames(f);
                    }
                    if error.is_none() {
                        conv.process(f, scratch);
                        add(scratch, audio, rising, &mut produced);
                    }
                }
                Piece::Mark(m) => match m.kind {
                    MarkKind::Gap { lost } => {
                        if let Some(r) = recorder {
                            r.gap(lost);
                        }
                        conv.restart();
                        let max = (MAX_FILL_S * f64::from(AUDIO_RATE)) as u64;
                        let gone = lost.map(|l| l / u64::from(conv.ratio()));
                        let filled = gone.filter(|&n| n <= max).unwrap_or(0);
                        if gone.is_none_or(|n| n as f64 > SHORT_HOLE_S * f64::from(AUDIO_RATE)) {
                            holes.push_back((produced, filled as f64 / f64::from(AUDIO_RATE)));
                        }
                        audio.extend(std::iter::repeat_n(0.0, filled as usize));
                        let before = if gap.0 == produced { gap.1 } else { 0 };
                        produced += filled;
                        *gap = (produced, before + filled);
                    }
                    MarkKind::Retune { center_hz } => {
                        if let Some(r) = recorder {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs_f64())
                                .ok();
                            r.retune(center_hz, now);
                        }
                        // the dial asked for may already be past this retune (two quick jumps): then the dial this centre was chosen for
                        // stands until the next mark brings the centre of the later jump
                        let wanted = wanted_dial.get();
                        let fitted = conv.set_center_tune(center_hz, wanted).or_else(|_| {
                            conv.set_center_tune(center_hz, center_hz + CENTER_BELOW_DIAL_HZ)
                        });
                        match fitted {
                            Ok(()) => {
                                if settled {
                                    // e.g. a retune carried out after it had been given up: the dial is the one received
                                    wanted_dial.replace(wanted, conv.tune_hz());
                                }
                                changes.push(AxisChange {
                                    audio_index: produced,
                                    dial_hz: conv.tune_hz(),
                                    center_hz,
                                });
                            }
                            Err(e) => *error = Some(e.to_string()),
                        }
                    }
                    // told at every start of the receiver, also when it is opened again: the gain goes on (T44.46b)
                    MarkKind::Rate { sample_rate } => {
                        let (c, t) = (conv.center_hz, conv.tune_hz());
                        let change = if sample_rate == conv.in_rate {
                            conv.restart();
                            conv.came_back();
                            Ok(())
                        } else {
                            SsbConverter::new(sample_rate, c, t, conv.agc.is_some(), conv.gain).map(
                                |mut n| {
                                    // (the audio has the same rate, so the state of the gain holds)
                                    n.agc = conv.agc.take();
                                    if let (Some(new), Some(old)) =
                                        (n.band.as_mut(), conv.band.as_ref())
                                    {
                                        new.take_over(old);
                                    }
                                    n.came_back();
                                    *conv = n;
                                },
                            )
                        };
                        match change {
                            Ok(()) => changes.push(AxisChange {
                                audio_index: produced,
                                dial_hz: t,
                                center_hz: c,
                            }),
                            Err(e) => *error = Some(e.to_string()),
                        }
                    }
                    MarkKind::State(_) => {}
                    MarkKind::Back { unix_s } => {
                        // the silence of frames lost right before is a part of the one that the return brings
                        let before = if gap.0 == produced { gap.1 } else { 0 };
                        let n = ((BACK_SILENCE_S * f64::from(AUDIO_RATE)) as u64)
                            .saturating_sub(before);
                        let from = audio.len();
                        if before == 0 {
                            let need = SOFT_EDGE.saturating_sub(from).min(last.len());
                            let end = [
                                &last[last.len() - need..],
                                &audio[from.saturating_sub(SOFT_EDGE)..],
                            ];
                            audio.extend(dying_away(&end.concat()));
                        }
                        audio.resize(from + n as usize, 0.0);
                        *rising = SOFT_EDGE;
                        if n > 0 {
                            holes.push_back((produced, n as f64 / f64::from(AUDIO_RATE)));
                        }
                        let half = (before + n) / 2;
                        back.push(ClockPoint {
                            audio_index: produced + n - half,
                            unix_s: unix_s - half as f64 / f64::from(AUDIO_RATE),
                        });
                        produced += n;
                        *gap = (produced, before + n);
                    }
                },
            }
        };
        let n = self.rx.drain(1 << 16, &mut sink);
        let ended = n == 0 && self.rx.link_state() == LinkState::Ended;
        if ended {
            conv.flush(scratch);
            add(scratch, audio, rising, &mut produced);
        }
        self.produced = produced;
        if let (Some(e), Ok(mut f)) = (&self.error, self.fault.lock()) {
            if f.is_empty() {
                f.clone_from(e);
            }
        }
        if !changes.is_empty() {
            if let Ok(mut log) = self.axis.lock() {
                log.extend(changes);
            }
        }
        if !back.is_empty() {
            if let Ok(mut log) = self.clock.lock() {
                log.extend(back);
                let drop = log.len().saturating_sub(CLOCK_KEEP);
                log.drain(..drop);
            }
        }
        if ended {
            self.drained_end = true;
        }
        n
    }
}

impl AudioSource for SdrAudioSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        if self.head >= self.audio.len() {
            let from = self.audio.len().saturating_sub(SOFT_EDGE);
            self.last.extend_from_slice(&self.audio[from..]);
            let more = self.last.len().saturating_sub(SOFT_EDGE);
            self.last.drain(..more);
            self.audio.clear();
            self.head = 0;
            self.pump();
        }
        // up to the next hole; two at one place are told as one
        let at = self.produced - (self.audio.len() - self.head) as u64;
        while let Some((_, filled_s)) = self.holes.pop_front_if(|h| h.0 <= at) {
            self.hole = Some(self.hole.map_or(filled_s, |h| h.max(filled_s)));
        }
        let next = self
            .holes
            .front()
            .map_or(usize::MAX, |h| (h.0 - at) as usize);
        let n = buf.len().min(self.audio.len() - self.head).min(next);
        buf[..n].copy_from_slice(&self.audio[self.head..self.head + n]);
        self.head += n;
        n
    }

    fn take_hole(&mut self) -> Option<f64> {
        self.hole.take()
    }

    fn is_finished(&self) -> bool {
        self.error.is_some() || (self.drained_end && self.head >= self.audio.len())
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use LinkState::{NotResponding, Reconnecting, Running};

    /// The cable falls out and is put back: frames are lost at both ends, and the state of the link says so. While the receiver delivers, a peak lights the
    /// overload at once, and lost frames do.
    #[test]
    fn a_receiver_that_goes_and_comes_back_is_not_overdriven() {
        let t0 = Instant::now();
        let mut memo = OverloadMemo::default();
        let mut look = |ms: u64, link: LinkState, peak: f32, lost_frames: u64| {
            let counters = CountersSnapshot {
                lost_frames,
                ..CountersSnapshot::default()
            };
            memo.look(t0 + Duration::from_millis(ms), link, peak, counters)
        };
        assert!(!look(0, Running, 0.1, 10), "lost while it opened");
        assert!(!look(250, Running, 0.1, 20), "lost while it opened");
        assert!(look(1250, Running, 0.1, 30), "lost while it runs");
        assert!(look(3200, Running, 0.1, 30));
        assert!(!look(3300, Running, 0.1, 30));
        assert!(look(4000, Running, 0.95, 30), "a peak");
        assert!(!look(4250, NotResponding, 0.95, 90));
        assert!(!look(4500, Reconnecting, 0.0, 90));
        assert!(!look(9000, Running, 0.1, 500), "back: what the outage cost");
        assert!(!look(9250, Running, 0.1, 600));
        assert!(look(9500, Running, 0.95, 600), "a peak needs no second");
    }

    use crate::{DeviceError, DeviceInfo, Frame, IqDevice, ReceiverConfig, Settings};
    use std::f64::consts::TAU;

    const RATE: u32 = 96_000;
    const CENTER: f64 = 7_010_000.0;

    /// `s` seconds of white noise at `level` times 0.001, with `stations` keyed carriers 40 dB over it in the audio window.
    fn sound(s: f64, level: f64, stations: usize, seed: u64) -> Vec<Frame> {
        let mut rng = cw_core::rng::Rng::from_seed(seed);
        (0..(s * f64::from(RATE)) as usize)
            .map(|k| {
                let t = k as f64 / f64::from(RATE);
                let (mut i, mut q) = (0.001 * rng.normal(), 0.001 * rng.normal());
                for n in 0..stations {
                    // dots and gaps with edges of 5 ms, as a transmitter has them (hard edges click over the whole band)
                    let dot = 0.04 + 0.006 * n as f64;
                    let at = t % (2.0 * dot);
                    let key = (at.min(dot - at) / 0.005).clamp(0.0, 1.0);
                    if key > 0.0 {
                        let a = 0.05 * (1.0 - (std::f64::consts::PI * key).cos());
                        let f = 200.0 + 170.0 * n as f64;
                        let (sin, cos) = (TAU * (f * t).fract()).sin_cos();
                        i += a * cos;
                        q += a * sin;
                    }
                }
                ((level * i) as f32, (level * q) as f32)
            })
            .collect()
    }

    /// A converter with the automatic gain; `off`: without the measure of the band, which is T44.46b.
    fn converter(off: bool) -> SsbConverter {
        let mut c = SsbConverter::new(RATE, CENTER, CENTER - 300.0, true, 1.0).unwrap();
        if off {
            c.band = None;
        }
        c
    }

    /// The audio of `before`, a reopening and `after`, given in pieces of `piece` frames.
    fn reopened(off: bool, before: &[Frame], after: &[Frame], piece: usize) -> Vec<f32> {
        let mut c = converter(off);
        let mut out = Vec::new();
        c.process(before, &mut out);
        c.restart();
        c.came_back();
        after.chunks(piece).for_each(|p| c.process(p, &mut out));
        c.flush(&mut out);
        out
    }

    #[test]
    fn at_the_same_level_every_sample_is_as_without_the_measure() {
        for stations in [0, 1, 8] {
            let (before, after) = (sound(3.0, 1.0, stations, 1), sound(2.0, 1.0, stations, 2));
            let same = reopened(true, &before, &after, 4096);
            for piece in [1000, 24_000, 65_536] {
                assert_eq!(reopened(false, &before, &after, piece), same, "{stations}");
            }
        }
        // a pile-up that starts with the return is not a louder noise
        let (before, after) = (sound(3.0, 1.0, 0, 1), sound(2.0, 1.0, 8, 2));
        assert_eq!(
            reopened(false, &before, &after, 4096),
            reopened(true, &before, &after, 4096)
        );
    }

    #[test]
    fn with_less_than_a_second_before_nothing_waits_and_nothing_changes() {
        let (before, after) = (sound(0.99, 1.0, 0, 1), sound(1.0, 10.0, 0, 2));
        assert_eq!(
            reopened(false, &before, &after, 4096),
            reopened(true, &before, &after, 4096)
        );
    }

    /// Zeros in the first moments of a return, or before the outage, and a difference beyond 40 dB are no measurement.
    #[test]
    fn zeros_are_no_measurement_and_neither_is_a_difference_beyond_40_db() {
        let zeros = vec![(0.0, 0.0); RATE as usize / 4];
        let quiet = sound(2.0, 1.0, 0, 1);
        for after in [
            [zeros.clone(), sound(1.0, 1.0, 0, 2)].concat(),
            sound(1.0, 200.0, 0, 2),
            sound(1.0, 0.005, 0, 2),
        ] {
            assert_eq!(
                reopened(false, &quiet, &after, 4096),
                reopened(true, &quiet, &after, 4096)
            );
        }
        let before = [
            zeros.clone(),
            zeros.clone(),
            zeros.clone(),
            zeros.clone(),
            zeros,
        ]
        .concat();
        let after = sound(1.0, 1.0, 0, 2);
        assert_eq!(
            reopened(false, &before, &after, 4096),
            reopened(true, &before, &after, 4096)
        );
    }

    #[test]
    fn the_frames_wait_a_quarter_of_a_second_and_then_come_all() {
        let mut c = converter(false);
        let mut out = Vec::new();
        c.process(&sound(2.0, 1.0, 0, 1), &mut out);
        c.restart();
        c.came_back();
        let after = sound(1.0, 1.0, 0, 2);
        out.clear();
        c.process(&after[..23_999], &mut out);
        assert!(out.is_empty());
        c.process(&after[23_999..24_000], &mut out);
        let mut at_once = converter(true);
        let mut all = Vec::new();
        at_once.process(&after[..24_000], &mut all);
        assert_eq!(out.len(), all.len());
        // another centre: what was measured says nothing of it
        c.set_center(CENTER + 500.0).unwrap();
        c.came_back();
        out.clear();
        c.process(&after[..2400], &mut out);
        assert!(!out.is_empty());
    }

    enum Step {
        Frames(Vec<Frame>),
        Lost(u64),
    }

    struct Script {
        steps: VecDeque<Step>,
        at: usize,
        /// Whether it is lost after its last step, or the sound is over.
        goes: bool,
    }

    impl IqDevice for Script {
        fn describe(&self) -> DeviceInfo {
            DeviceInfo {
                name: "a script".into(),
                sample_rates: vec![RATE],
                center_range_hz: (0.0, 30e6),
            }
        }
        fn start(&mut self, settings: &Settings) -> Result<Settings, DeviceError> {
            Ok(settings.clone())
        }
        fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
            match self.steps.pop_front() {
                Some(Step::Frames(x)) => {
                    let n = out.len().min(x.len() - self.at);
                    out[..n].copy_from_slice(&x[self.at..self.at + n]);
                    self.at += n;
                    if self.at < x.len() {
                        self.steps.push_front(Step::Frames(x));
                    } else {
                        self.at = 0;
                    }
                    Ok(n)
                }
                Some(Step::Lost(n)) => Err(DeviceError::Overflow { lost: Some(n) }),
                None if self.goes => Err(DeviceError::Disconnected),
                None => Err(DeviceError::EndOfStream),
            }
        }
        fn apply(&mut self, _: &Command) -> Result<Settings, DeviceError> {
            Err(DeviceError::Refused("a script".into()))
        }
        fn stop(&mut self) {}
    }

    type Heard = (Vec<f32>, Vec<(usize, f64)>, Vec<u64>, Vec<AxisChange>);

    /// What the source hands out for openings of a receiver: the audio, its holes, the places of the clock and the axis.
    fn source(off: bool, openings: &[Vec<(f64, f64, u64)>]) -> Heard {
        // each step: seconds of sound and its level, or (with no seconds) so many frames lost
        let openings: Vec<Vec<(f64, f64, u64)>> = openings.to_vec();
        let mut opened = 0;
        let factory: crate::DeviceFactory = Box::new(move || {
            let k = opened.min(openings.len() - 1);
            opened += 1;
            let steps = openings[k]
                .iter()
                .enumerate()
                .map(|(i, &(s, level, lost))| {
                    if s > 0.0 {
                        Step::Frames(sound(s, level, 1, (10 * k + i) as u64))
                    } else {
                        Step::Lost(lost)
                    }
                });
            Ok(Box::new(Script {
                steps: steps.collect(),
                at: 0,
                goes: opened < openings.len(),
            }))
        });
        let settings = Settings {
            center_hz: CENTER,
            sample_rate: RATE,
            gain_db: None,
            agc: false,
            antenna: None,
        };
        let cfg = ReceiverConfig {
            reconnect_min: Duration::from_millis(1),
            reconnect_max: Duration::from_millis(1),
            lossless: true,
            ..ReceiverConfig::default()
        };
        let rx = Receiver::spawn(factory, settings, cfg).unwrap();
        let mut src = SdrAudioSource::new(rx, CENTER - 300.0, true).unwrap();
        if off {
            src.conv.band = None;
        }
        let (mut audio, mut holes, mut buf) = (Vec::new(), Vec::new(), vec![0.0f32; 1024]);
        let t0 = Instant::now();
        while !src.is_finished() && t0.elapsed() < Duration::from_secs(20) {
            let got = src.read(&mut buf);
            holes.extend(src.take_hole().map(|s| (audio.len(), s)));
            if got == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
            audio.extend_from_slice(&buf[..got]);
        }
        // two holes at one place are one for the engine; a read may give them as one or as two
        holes.dedup_by(|b, a| {
            let same = a.0 == b.0;
            if same {
                a.1 = a.1.max(b.1);
            }
            same
        });
        let handle = src.handle();
        let clock = handle
            .clock_after(0)
            .iter()
            .map(|c| c.audio_index)
            .collect();
        (audio, holes, clock, handle.axis_log())
    }

    /// Lost frames, a second return and the end of the stream while the frames of a reopening wait: none is lost or heard twice, and the
    /// places are as without waiting.
    #[test]
    fn marks_and_the_end_let_the_waiting_frames_go_in_their_places() {
        let first = vec![(2.0, 1.0, 0)];
        let part = |frames: usize| (frames as f64 / f64::from(RATE), 1.0, 0);
        for frames in [0, 1000, 3000, 12_000] {
            let head = |then: (f64, f64, u64)| {
                let mut v = vec![then];
                if frames > 0 {
                    v.insert(0, part(frames));
                }
                v
            };
            let mut lost = head((0.0, 0.0, 24_000));
            lost.push((0.5, 1.0, 0));
            let cases = [
                vec![first.clone(), lost],
                vec![first.clone(), head((0.01, 1.0, 0)), vec![(0.5, 1.0, 0)]],
                vec![first.clone(), head((0.005, 1.0, 0))],
            ];
            for (k, openings) in cases.iter().enumerate() {
                let (with, without) = (source(false, openings), source(true, openings));
                assert!(!without.1.is_empty() && !without.2.is_empty());
                assert_eq!(
                    with.1, without.1,
                    "holes, case {k}, {frames} frames {:?} {:?}",
                    with.1, without.1
                );
                assert_eq!(with.2, without.2, "clock, case {k}, {frames} frames");
                assert_eq!(with.3, without.3, "axis, case {k}, {frames} frames");
                assert_eq!(
                    with.0.len(),
                    without.0.len(),
                    "length, case {k}, {frames} frames"
                );
                assert_eq!(with.0, without.0, "audio, case {k}, {frames} frames");
            }
        }
    }

    /// With fewer than 2048 frames nothing is compared, however loud they are.
    #[test]
    fn a_return_too_short_to_be_measured_is_left_as_it_is() {
        let openings = [vec![(2.0, 1.0, 0)], vec![(0.02, 10.0, 0)]];
        assert_eq!(source(false, &openings), source(true, &openings));
    }
}
