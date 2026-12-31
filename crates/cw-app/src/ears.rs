//! The SDR in the background (FUNC2.12): while the audio of the radio is decoded, a thread listens to the whole band with an SDR and its
//! stations compete for the queue of the next stations with those the radio hears. The window polls it and does not wait for it: when the
//! SDR becomes the main source, the thread that opens it waits a moment ([`wait_until_free`]). The thread also opens
//! the device and loads the model, so that a slow driver never stops the window.
//!
//! The stations of the SDR have the radio's own axis (the tone the radio would hear them at, which can be far outside its audio), so the
//! scoring, the queue and the key work with them as with the rows of the Radar. The audio engine, its Radar and the waterfall know nothing of them.

use crate::app::CwApp;
use crate::rig::radio_tone_of_rf;
use crate::sdr::{self, Fault, SdrSettings};
use crate::strings::{fill, s as txt};
use cw_iq::ears::BandEars;
use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::spectrum::USABLE_FRACTION;
use cw_lang::cqplace::{QuietFeed, QuietPlaces};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::radar::{Freshness, RadarRow};
use cw_lang::reception::HeardRow;
use cw_lang::sap::{is_lasting, HERE_HZ, LASTING_KEYS};
use cw_rig::RigState;
use cw_sdr::band::BandRunner;
use cw_sdr::rx::{OVERLOAD_HOLD, OVERLOAD_PEAK};
use cw_sdr::{Command, LinkState, Receiver};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver as CmdRx, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Frames the thread takes from the receiver at a time.
const PUMP_FRAMES: usize = 32_768;
/// What the SDR heard is not shown when it is older than this (seconds), except while the radio transmits.
pub const EARS_STALE_S: f64 = 3.0;
/// A receiver that did not open is tried again after this time.
const RETRY: Duration = Duration::from_secs(15);
/// The thread that opens the device for another part of the program waits so long for it; that part tries again by itself.
const FREE_WAIT: Duration = Duration::from_secs(1);
/// A receiver may take so long to start before that looks like a fault.
const STARTING: Duration = Duration::from_secs(10);
/// The own transmitter overdrives the input: for so long after it that is not said.
const OVERLOAD_QUIET: Duration = Duration::from_secs(1);
/// A new thread waits so long for the one before it.
const BEFORE_WAIT: Duration = Duration::from_secs(15);
/// Both receivers read a callsign within this time, seconds: later it can have moved.
const PAIR_S: f64 = 4.0;
/// Two stations that disagree about the clock by more than this tell nothing yet, ppm.
const CLOCK_AGREE_PPM: f64 = 4.0;
/// The last frequency of the radio is used for the list so long when a reading fails (seconds); a tuning wants a fresh one.
const RADIO_KEEP_S: f64 = 8.0;
/// The band is moved when the radio is nearer to the edge of the received part than this, Hz.
const EDGE_HZ: f64 = 1_000.0;
/// How far below the edge of the band the received part starts, Hz.
const BELOW_BAND_HZ: f64 = 500.0;
/// The two receivers can hear one station this far apart while the clock of the SDR is not known, Hz.
const CLOCK_SLACK_HZ: f64 = 400.0;
/// The same callsign this near is the same station, Hz.
const SAME_CALL_HZ: f64 = 1_500.0;
/// The largest error of the clock of an SDR, ppm.
pub const PPM_MAX: f64 = 100.0;
/// The stations the clock is compared by.
const CLOCK_CALLS: usize = 9;
/// So many stations change a correction that is known.
const CLOCK_AGAIN: usize = 3;
/// A correction that changes less is not written again, ppm.
const CLOCK_STEP_PPM: f64 = 0.3;
/// The clocks of the two streams may part so far before the times are matched again, seconds.
const DELTA_MAX_S: f64 = 1.0;

/// What the SDR heard at one look.
#[derive(Clone, Debug)]
pub struct Heard {
    /// The stations, at the frequencies the SDR measures.
    pub rows: Vec<HeardRow>,
    /// The time of the stream.
    pub time_s: f64,
    /// When it was.
    pub at: Instant,
    /// The part of the band that is received, kHz.
    pub range_khz: (f64, f64),
    /// The signals with a decoder.
    pub signals: usize,
}

/// What the thread tells the window.
#[derive(Clone, Debug, Default)]
pub struct EarsView {
    /// The state of the link, `None` while the device is being opened.
    pub link: Option<LinkState>,
    /// Why it stopped.
    pub error: Option<Fault>,
    /// The input is overdriven.
    pub overload: bool,
    /// Frames that were lost, at `rate` frames a second.
    pub lost: u64,
    pub rate: u32,
    /// Holes come so often that callsigns are missing ([`crate::lost`]).
    pub lossy: bool,
    /// The last look.
    pub heard: Option<Heard>,
    /// What the receiver said last when its link does not run.
    pub why: String,
    /// The averages of the spectrum, for the places to call CQ (FUNC4.3), at the frequencies the SDR measures.
    pub quiet: Option<Quiet>,
}

/// The averages of the spectrum and when their last row came.
pub(crate) type Quiet = (Arc<QuietPlaces>, Instant);

/// Gives the mean rows of `band` to `feed`; `sending` says whether the radio transmitted since the last call. The new averages, when there are any.
pub(crate) fn feed_quiet(
    band: &mut LiveBand,
    feed: &mut QuietFeed,
    sending: bool,
) -> Option<Quiet> {
    let rows = band.take_means();
    if rows.is_empty() {
        return None;
    }
    for r in rows {
        let first = r.center_hz.unwrap_or_default() + r.first_bb_hz;
        feed.push_row(first, r.col_hz, r.dt_s, &r.db, sending);
    }
    feed.quiet().map(|q| (Arc::new(q.clone()), Instant::now()))
}

enum Cmd {
    Retune(f64),
    Configure(ExchangeFormat, String),
    Command(Command),
}

/// How the thread gets its receiver.
pub type Opener = Box<dyn FnOnce() -> Result<Receiver, Fault> + Send>;

/// The thread and what the window can ask of it.
pub struct EarsRun {
    shared: Arc<Mutex<EarsView>>,
    tx: Sender<Cmd>,
    quit: Arc<AtomicBool>,
    sending: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    /// The centre asked for last, Hz.
    pub center_hz: f64,
    /// Ends the numbers of an earlier run ([`far_key`]).
    run_no: u32,
}

impl EarsRun {
    /// Starts the thread; `before` is the thread of the run before this one, which must let go of the device first.
    pub fn start(
        open: Opener,
        model_dir: PathBuf,
        max_tracks: usize,
        center_hz: f64,
        run_no: u32,
        before: Option<Arc<JoinHandle<()>>>,
    ) -> Result<EarsRun, String> {
        let shared = Arc::new(Mutex::new(EarsView::default()));
        let (tx, cmds) = channel();
        let quit = Arc::new(AtomicBool::new(false));
        let sending = Arc::new(AtomicBool::new(false));
        let (sh, q, s) = (Arc::clone(&shared), Arc::clone(&quit), Arc::clone(&sending));
        let handle = std::thread::Builder::new()
            .name("ears".into())
            .spawn(move || {
                let since = Instant::now();
                while before.as_ref().is_some_and(|h| !h.is_finished()) {
                    if q.load(Ordering::Relaxed) {
                        return;
                    }
                    if since.elapsed() > BEFORE_WAIT {
                        // the driver hangs; the next try is later
                        if let Ok(mut v) = sh.lock() {
                            v.error = Some(Fault::Said(txt().sdr_link_stuck.to_string()));
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                if q.load(Ordering::Relaxed) {
                    return;
                }
                if let Err(e) = run(open, model_dir, max_tracks, &cmds, &sh, &q, &s) {
                    if let Ok(mut v) = sh.lock() {
                        v.error = Some(e);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(EarsRun {
            shared,
            tx,
            quit,
            sending,
            handle: Some(handle),
            center_hz,
            run_no,
        })
    }

    /// A copy of the state.
    pub fn view(&self) -> EarsView {
        self.shared.lock().map(|v| v.clone()).unwrap_or_default()
    }

    /// Moves the SDR (not the radio) to a new centre.
    pub fn retune(&mut self, center_hz: f64) {
        self.center_hz = center_hz;
        let _ = self.tx.send(Cmd::Retune(center_hz));
    }

    /// The format of the exchange and the own callsign, as for the Radar.
    pub fn configure(&self, format: ExchangeFormat, own_call: &str) {
        let _ = self.tx.send(Cmd::Configure(format, own_call.into()));
    }

    /// A command (gain, AGC) for the receiver.
    pub fn command(&self, c: Command) {
        let _ = self.tx.send(Cmd::Command(c));
    }

    /// Whether the radio transmits: the SDR does not hear the band then.
    pub fn sending(&self, on: bool) {
        self.sending.store(on, Ordering::Relaxed);
    }

    /// Tells the thread to end and gives its handle, for the one that needs the device next.
    pub fn end(mut self) -> Option<JoinHandle<()>> {
        self.quit.store(true, Ordering::Relaxed);
        self.handle.take()
    }

    /// A run that is only its view (the tests of the window).
    #[cfg(test)]
    pub fn of_view(view: EarsView, center_hz: f64) -> EarsRun {
        EarsRun {
            shared: Arc::new(Mutex::new(view)),
            tx: channel().0,
            quit: Arc::default(),
            sending: Arc::default(),
            handle: None,
            center_hz,
            run_no: 1,
        }
    }

    /// Changes the view of [`EarsRun::of_view`].
    #[cfg(test)]
    pub fn with_view(&self, f: impl FnOnce(&mut EarsView)) {
        f(&mut self.shared.lock().unwrap());
    }
}

impl Drop for EarsRun {
    fn drop(&mut self) {
        // not joined: a driver that hangs must not hang the window
        self.quit.store(true, Ordering::Relaxed);
    }
}

fn run(
    open: Opener,
    model_dir: PathBuf,
    max_tracks: usize,
    cmds: &CmdRx<Cmd>,
    shared: &Mutex<EarsView>,
    quit: &AtomicBool,
    sending: &AtomicBool,
) -> Result<(), Fault> {
    let model = cw_iq::trackdec::load_model(&model_dir).map_err(|e| Fault::Other(e.to_string()))?;
    if quit.load(Ordering::Relaxed) {
        return Ok(());
    }
    let rx = open()?;
    let settings = rx.settings();
    let mut cfg = LiveConfig::new(settings.sample_rate, Some(settings.center_hz));
    cfg.max_tracks = max_tracks.clamp(1, 32);
    cfg.mean_s = cw_lang::cqplace::ROW_S;
    let mut runner = BandRunner::new(rx, cfg, model).map_err(|e| Fault::Other(e.to_string()))?;
    if let Some(unix_s) = crate::app::system_unix_s() {
        runner.set_start(unix_s);
    }
    let mut ears = BandEars::new(Some(settings.center_hz));
    let mut events: Vec<LiveEvent> = Vec::new();
    let mut overload_until: Option<Instant> = None;
    let mut sent: Option<Instant> = None;
    let (mut feed, mut feed_tx) = (QuietFeed::default(), false);
    let mut lost_watch = crate::lost::LostWatch::default();
    while !quit.load(Ordering::Relaxed) {
        while let Ok(c) = cmds.try_recv() {
            // a refusal shows in what the runner says of itself: the stations are placed by the centre it really has
            let _ = match c {
                Cmd::Retune(hz) => runner.receiver().command(Command::Retune(hz)).err(),
                Cmd::Command(c) => runner.receiver().command(c).err(),
                Cmd::Configure(format, own) => {
                    ears.configure(format, &own);
                    None
                }
            };
        }
        let n = runner.pump(PUMP_FRAMES, &mut events);
        ears.set_ages(cw_engine::utc::Ages::new(runner.clock(), 0.0));
        for e in events.drain(..) {
            ears.apply(&e);
        }
        let tx = sending.load(Ordering::Relaxed);
        feed_tx |= tx;
        if let Some(q) = feed_quiet(runner.band_mut(), &mut feed, feed_tx) {
            feed_tx = tx;
            if let Ok(mut v) = shared.lock() {
                v.quiet = Some(q);
            }
        }
        // what was heard before a loss of the receiver says nothing of the band after it
        if feed.quiet().is_some() && runner.receiver().link_state() != LinkState::Running {
            feed.reset();
            if let Ok(mut v) = shared.lock() {
                v.quiet = None;
            }
        }
        let looked = ears.observe(runner.band(), tx, &[]);
        let now = Instant::now();
        if tx {
            sent = Some(now);
            overload_until = None;
        }
        let loud = runner.receiver().counters().take_peak() >= OVERLOAD_PEAK;
        if loud && sent.is_none_or(|t| now >= t + OVERLOAD_QUIET) {
            overload_until = Some(now + OVERLOAD_HOLD);
        }
        if looked || n == 0 {
            let band = runner.band();
            let center = runner.center_hz();
            // while the radio transmits the list stands as it was: what the SDR hears then is the own transmitter
            let heard = (looked && !tx).then(|| {
                let (lo, hi) = band.window_bb_hz();
                let khz = |bb: f64| (center + bb) / 1000.0;
                Heard {
                    rows: ears.rows(band.time_s()),
                    time_s: band.time_s(),
                    at: now,
                    range_khz: (khz(lo), khz(hi)),
                    signals: band.signals().iter().filter(|s| s.decoded).count(),
                }
            });
            let error = runner.error().map(str::to_string);
            let rx = runner.receiver();
            let (link, c) = (rx.link_state(), rx.counters().snapshot());
            let why = if link == LinkState::Running {
                String::new()
            } else {
                rx.last_error()
            };
            if let Ok(mut v) = shared.lock() {
                v.link = Some(link);
                v.why = why;
                v.lost = c.lost_frames + c.ring_drops;
                v.rate = settings.sample_rate;
                v.lossy = lost_watch.look(c.overflows + c.ring_drops, runner.band().time_s());
                v.overload = link == LinkState::Running && overload_until.is_some_and(|t| now < t);
                if heard.is_some() {
                    v.heard = heard;
                }
            }
            if let Some(e) = error {
                return Err(Fault::Other(e));
            }
            if link == LinkState::Ended && n == 0 {
                return Err(Fault::Said(txt().sdr_link_ended.to_string()));
            }
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    let _ = runner.finish(&mut events);
    Ok(())
}

/// The key of a station of the SDR in the queue: apart from the channels of the Radar and from the numbers of an earlier run.
pub fn far_key(run_no: u32, track: u32) -> u32 {
    LASTING_KEYS | (run_no & 0x3ff) << 21 | (track & 0x1f_ffff)
}

/// The centre of the SDR for a radio on `rf_hz`: `now` stays while the radio is well inside the received part (`half_hz` on each side), else the
/// part starts at the lower edge of the band (where the CW is) or, for a radio higher up, has the radio in the middle, but does not go
/// over the edges of the band.
pub fn centre_for(rf_hz: f64, now: Option<f64>, half_hz: f64) -> f64 {
    if let Some(c) = now {
        if (rf_hz - c).abs() <= half_hz - EDGE_HZ
            && cw_iq::info::band_edges(c) == cw_iq::info::band_edges(rf_hz)
        {
            return c;
        }
    }
    let Some((lo, hi)) = cw_iq::info::band_edges(rf_hz) else {
        return rf_hz;
    };
    let first = lo - BELOW_BAND_HZ + half_hz;
    if rf_hz <= first + half_hz - EDGE_HZ {
        return first;
    }
    rf_hz.min((hi - half_hz).max(first))
}

/// The clock of the SDR against the radio, from the stations both hear.
#[derive(Clone, Debug, Default)]
pub struct Clock {
    /// The callsign and the difference, ppm; the newest last.
    pairs: VecDeque<(String, f64)>,
}

impl Clock {
    /// A station read by the radio at `radio_hz` and by the SDR at `sdr_hz`.
    pub fn pair(&mut self, call: &str, radio_hz: f64, sdr_hz: f64) {
        let off = sdr_hz - radio_hz;
        let ppm = off / radio_hz * 1e6;
        if off.abs() > SAME_CALL_HZ || ppm.is_nan() || ppm.abs() > PPM_MAX {
            return;
        }
        match self.pairs.iter_mut().find(|p| p.0 == call) {
            Some(p) => p.1 = ppm,
            None => {
                self.pairs.push_back((call.into(), ppm));
                if self.pairs.len() > CLOCK_CALLS {
                    self.pairs.pop_front();
                }
            }
        }
    }

    /// The correction to use when `known` is the one in the settings. Without that one station is enough, but two that disagree tell nothing.
    pub fn ppm(&self, known: Option<f64>) -> Option<f64> {
        let mut d: Vec<f64> = self.pairs.iter().map(|p| p.1).collect();
        if d.is_empty() || (known.is_some() && d.len() < CLOCK_AGAIN) {
            return known;
        }
        d.sort_by(f64::total_cmp);
        let n = d.len();
        if n < CLOCK_AGAIN && d[n - 1] - d[0] > CLOCK_AGREE_PPM {
            return None;
        }
        let m = 0.5 * (d[(n - 1) / 2] + d[n / 2]);
        match known {
            Some(k) if (k - m).abs() < CLOCK_STEP_PPM => known,
            _ => Some(m),
        }
    }

    /// The correction to write in the settings: one that [`CLOCK_AGAIN`] stations gave, so that a single false one ends with the program.
    pub fn sure(&self, known: Option<f64>) -> Option<f64> {
        if self.pairs.len() < CLOCK_AGAIN {
            known
        } else {
            self.ppm(known)
        }
    }
}

/// What the stations of the SDR are seen from.
pub struct Seat<'a> {
    /// The radio.
    pub radio: &'a RigState,
    /// The convention of its display.
    pub conv: &'a cw_rig::Convention,
    /// The correction of the clock of the SDR, when it is known.
    pub ppm: Option<f64>,
    /// The own callsign.
    pub own_call: &'a str,
    /// The run of the SDR.
    pub run_no: u32,
    /// The station the radio was tuned to: it stays in the list, where the queue leaves it out itself.
    pub here: Option<u32>,
    /// What to add to a time of the SDR to have the time of the audio, seconds.
    pub delta_s: f64,
    /// How old the look is, seconds.
    pub old_s: f64,
}

/// The stations of the SDR on the axis of the radio, without those the radio hears itself (`audio`: the radio frequency, Hz, and the row),
/// the own signal and what is on the frequency of the radio.
pub fn far_rows(heard: &[HeardRow], seat: &Seat, audio: &[(f64, &RadarRow)]) -> Vec<RadarRow> {
    let true_hz = |h: &HeardRow| h.freq_khz * 1000.0 / (1.0 + seat.ppm.unwrap_or(0.0) * 1e-6);
    let slack = HERE_HZ
        + if seat.ppm.is_some() {
            0.0
        } else {
            CLOCK_SLACK_HZ
        };
    let Ok(on) = cw_rig::audio_to_rf(seat.radio, seat.conv.pitch_hz, seat.conv) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for h in heard {
        let rf = true_hz(h);
        // the radio went to another band and the SDR has not followed yet: the key must not take the radio back
        if cw_iq::info::band_edges(rf) != cw_iq::info::band_edges(on) {
            continue;
        }
        let channel = far_key(seat.run_no, h.row.channel);
        let call = h.row.call.as_ref().map(|c| c.text.as_str());
        if call.is_some_and(|c| c.eq_ignore_ascii_case(seat.own_call.trim())) {
            continue;
        }
        let same = |(f, r): &(f64, &RadarRow)| {
            let named = call.is_some() && r.call.as_ref().map(|c| c.text.as_str()) == call;
            (f - rf).abs() <= if named { SAME_CALL_HZ } else { slack }
        };
        if seat.here != Some(channel) && ((rf - on).abs() <= slack || audio.iter().any(same)) {
            continue;
        }
        let Some(tone) = radio_tone_of_rf(seat.radio, seat.conv, rf) else {
            continue;
        };
        let mut row = h.row.clone();
        row.channel = channel;
        row.freq_hz = tone;
        row.last_read_s = row.last_read_s.map(|t| t + seat.delta_s);
        row.age_s = row.age_s.map(|a| a + seat.old_s);
        if row.age_s.is_some_and(|a| a > cw_lang::radar::RECENT_S) {
            row.freshness = Freshness::Old;
        }
        if let Some(p) = &mut row.phase {
            p.t_end += seat.delta_s;
        }
        row.events.clear();
        out.push(row);
    }
    out
}

/// What the window keeps for the SDR in the background.
#[derive(Default)]
pub struct Ears {
    /// The thread, while it runs.
    pub run: Option<EarsRun>,
    /// The thread of the last run, until it let go of the device.
    old: Option<Arc<JoinHandle<()>>>,
    /// The settings of the device the run was started with.
    started: Option<SdrSettings>,
    runs: u32,
    /// The state at the last frame.
    pub view: EarsView,
    /// When the run was started.
    since: Option<Instant>,
    /// Why the last start failed, and when; it stands until the SDR is heard.
    failed: Option<(Fault, Instant)>,
    told: Option<(ExchangeFormat, String)>,
    delta_s: Option<f64>,
    clock: Clock,
    /// The axis of the radio the clock was compared with (display, pitch, link).
    clock_axis: Option<(String, u64, String, String)>,
    /// The radio at the last good reading.
    radio: Option<(RigState, Instant)>,
    /// When the radio last transmitted.
    sent: Option<Instant>,
    /// `--ears`: this recording stands in for the receiver (the screenshots).
    pub file: Option<PathBuf>,
}

impl Ears {
    /// Ends the thread without waiting for it.
    pub fn stop(&mut self) {
        if let Some(h) = self.run.take().and_then(EarsRun::end) {
            self.old = Some(Arc::new(h));
        }
        self.view = EarsView::default();
        self.started = None;
        self.told = None;
        self.delta_s = None;
        self.radio = None;
        self.sent = None;
    }

    /// Ends the thread for another part of the program that opens the device, and gives the thread that may still have it, for
    /// [`wait_until_free`].
    pub fn stop_for_another(&mut self) -> Option<Arc<JoinHandle<()>>> {
        self.stop();
        self.old = self.old.take().filter(|h| !h.is_finished());
        self.old.clone()
    }
}

/// Gives the device that `old` has a moment to get free. A driver that hangs does not hold the caller for long: it tries again until it has the
/// device.
pub fn wait_until_free(old: &JoinHandle<()>) {
    let since = Instant::now();
    while !old.is_finished() && since.elapsed() < FREE_WAIT {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The part of the settings that a running receiver cannot change.
fn device_of(s: &SdrSettings) -> SdrSettings {
    SdrSettings {
        device: s.device.clone(),
        helper_path: s.helper_path.clone(),
        label: s.label.clone(),
        antenna: s.antenna.clone(),
        rate: s.rate,
        max_tracks: s.max_tracks,
        ..SdrSettings::default()
    }
}

/// The word of the state of the SDR in the background and whether it needs the operator.
pub struct EarsState {
    /// The words, with the reason (the settings and the tooltip).
    pub text: String,
    /// The words for the bar.
    pub short: String,
    /// It does not listen as it should.
    pub bad: bool,
    /// It should listen now: the bar shows it only then.
    pub now: bool,
}

impl CwApp {
    /// Whether an SDR may listen in the background: the switch is on, the sound card is the source, and there is a queue its stations go to, or
    /// a list of places to call CQ (FUNC4.3).
    fn ears_wanted(&self) -> bool {
        self.extra.sdr.ears
            && !self.extra.sdr.use_sdr
            && self.band.is_none()
            && self.worker.is_some()
            && (self.live_source() || self.ears.file.is_some())
            && self.cq_area()
            && !self.extra.rtty_enabled
    }

    /// Whether a receiver is chosen (the stations of the Demo are not on the air).
    fn ears_device(&self) -> bool {
        self.extra.sdr.device == sdr::HELPER || self.ears.file.is_some()
    }

    /// The fresh reading of a radio that is connected: a typed frequency says neither where the radio is now nor whether it transmits.
    fn ears_radio(&self) -> Option<crate::rig::RigReading> {
        self.radio_reading().filter(|r| !r.stale() && !r.typed)
    }

    /// The correction of the clock of the SDR, ppm; `None` while it is not known.
    pub(crate) fn ears_ppm(&self) -> Option<f64> {
        self.ears.clock.ppm(self.extra.sdr.ears_ppm)
    }

    /// Once per frame: starts and ends the thread as the settings and the reception say, takes the SDR to the band of the radio and reads
    /// the state. Without the switch nothing of the SDR is touched.
    pub(crate) fn ears_step(&mut self, ctx: &egui::Context) {
        if !self.ears_wanted() || !self.ears_device() {
            if self.ears.run.is_some() || self.ears.failed.is_some() {
                self.ears.stop();
                self.ears.failed = None;
            }
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        let device = device_of(&self.extra.sdr);
        if self.ears.started.as_ref().is_some_and(|s| *s != device) {
            self.ears.stop();
            self.ears.failed = None;
        }
        // the thread ended on an error
        if let Some(r) = &self.ears.run {
            self.ears.view = r.view();
            if self.ears.view.heard.is_some() {
                self.ears.failed = None;
            }
            if let Some(e) = self.ears.view.error.clone() {
                self.ears.stop();
                self.ears.failed = Some((e, Instant::now()));
            }
        }
        let now = Instant::now();
        if let Some(r) = self.ears_radio() {
            self.ears.radio = Some((r.state, now));
        }
        if self.state.tx.transmitting() {
            self.ears.sent = Some(now);
        }
        // another rule for the frequency of the radio, or another radio: what the clock was compared with is not true any more
        let x = &self.extra;
        let axis = (
            x.rig_display.clone(),
            x.rig_pitch_hz.to_bits(),
            x.rig_source.clone(),
            x.rig_addr.clone(),
        );
        if self.ears.clock_axis.as_ref() != Some(&axis) {
            if self.ears.clock_axis.is_some() {
                self.ears_forget_clock();
            }
            self.ears.clock_axis = Some(axis);
        }
        let rf = self
            .ears_radio()
            .filter(|_| self.rig_pending.is_none())
            .and_then(|r| {
                let conv = self.radio_convention();
                cw_rig::audio_to_rf(&r.state, conv.pitch_hz, &conv).ok()
            });
        let half = USABLE_FRACTION * f64::from(self.extra.sdr.rate);
        if let Some(run) = &mut self.ears.run {
            if let Some(rf) = rf {
                let c = centre_for(rf, Some(run.center_hz), half);
                if (c - run.center_hz).abs() > 1.0 {
                    run.retune(c);
                }
            }
        } else if let Some(rf) = rf {
            let wait = self.ears.failed.as_ref();
            if wait.is_none_or(|f| f.1.elapsed() >= RETRY) {
                self.start_ears(centre_for(rf, None, half));
            }
        }
        let told = (
            self.exchange_format(),
            self.extra.my_call.trim().to_string(),
        );
        if let Some(run) = &self.ears.run {
            if self.ears.told.as_ref() != Some(&told) {
                run.configure(told.0.clone(), &told.1);
                self.ears.told = Some(told);
            }
        }
        // the times of the SDR on the clock of the audio: matched once, else every look would shift them a little
        if let Some(h) = &self.ears.view.heard {
            let d = self.state.stream_time_s - h.time_s - h.at.elapsed().as_secs_f64();
            if !self.state.tx.transmitting()
                && self
                    .ears
                    .delta_s
                    .is_none_or(|k| (k - d).abs() > DELTA_MAX_S)
            {
                self.ears.delta_s = Some(d);
            }
        }
    }

    fn start_ears(&mut self, center_hz: f64) {
        let Some(model) = self.model_path(crate::settings::DecoderChoice::NeuralSmall) else {
            let e = Fault::Other(txt().iq_run_no_model.to_string());
            self.ears.failed = Some((e, Instant::now()));
            return;
        };
        let mut s = self.extra.sdr.clone();
        s.dial_hz = center_hz;
        let exe_dir = self.exe_dir.clone();
        let open: Opener = match self.ears.file.clone() {
            Some(f) => Box::new(move || sdr::open_file(&f)),
            None => Box::new(move || {
                let _turn = sdr::HelperTurn::of(&s);
                let from = sdr::From {
                    exe_dir: exe_dir.as_deref(),
                    hello_wait: cw_sdr::REPLY_WAIT,
                    over: &|| false,
                };
                sdr::open_band(&s, &from, true).map(|x| x.0)
            }),
        };
        self.ears.runs += 1;
        let (tracks, n) = (self.extra.sdr.max_tracks, self.ears.runs);
        match EarsRun::start(open, model, tracks, center_hz, n, self.ears.old.take()) {
            Ok(r) => {
                self.ears.run = Some(r);
                self.ears.since = Some(Instant::now());
                self.ears.started = Some(device_of(&self.extra.sdr));
            }
            Err(e) => self.ears.failed = Some((Fault::Said(e), Instant::now())),
        }
    }

    /// What the SDR heard, while it can be trusted: the link runs and the look is new, or the radio transmits and the list stands.
    fn ears_heard(&self) -> Option<(&EarsRun, &Heard)> {
        let run = self.ears.run.as_ref()?;
        let h = self.ears.view.heard.as_ref()?;
        // after the own transmission the next look takes a moment: the list stands till then
        let fresh = h.at.elapsed().as_secs_f64() <= EARS_STALE_S
            || self.state.tx.transmitting()
            || self
                .ears
                .sent
                .is_some_and(|t| t.elapsed().as_secs_f64() <= EARS_STALE_S);
        (fresh && self.ears.view.link == Some(LinkState::Running)).then_some((run, h))
    }

    /// The stations only the SDR hears, on the axis of the radio now; `audio` are the rows of the Radar.
    pub(crate) fn ears_rows(&self, audio: &[RadarRow]) -> Vec<RadarRow> {
        // one reading that failed does not take the stations away with their pins
        let radio = self
            .ears
            .radio
            .as_ref()
            .filter(|r| r.1.elapsed().as_secs_f64() <= RADIO_KEEP_S);
        let (Some((run, h)), Some((radio, _))) = (self.ears_heard(), radio) else {
            return Vec::new();
        };
        let conv = self.radio_convention();
        let audio: Vec<(f64, &RadarRow)> = audio
            .iter()
            .filter(|r| r.closed_for_s.is_none())
            .filter_map(|a| {
                let rf = cw_rig::audio_to_rf(radio, a.freq_hz, &conv).ok()?;
                Some((rf, a))
            })
            .collect();
        let seat = Seat {
            radio,
            conv: &conv,
            ppm: self.ears_ppm(),
            own_call: &self.extra.my_call,
            run_no: run.run_no,
            here: self.on_radio.as_ref().map(|o| o.station.key.1),
            delta_s: self.ears.delta_s.unwrap_or(0.0),
            old_s: h.at.elapsed().as_secs_f64(),
        };
        far_rows(&h.rows, &seat, &audio)
    }

    /// The radio frequency (Hz) of a station of the SDR, corrected; it does not depend on where the radio is.
    pub(crate) fn ears_rf(&self, key: u32) -> Option<f64> {
        let (run, h) = self.ears_heard()?;
        let row = h
            .rows
            .iter()
            .find(|r| far_key(run.run_no, r.row.channel) == key)?;
        let ppm = self.ears_ppm().unwrap_or(0.0);
        Some(row.freq_khz * 1000.0 / (1.0 + ppm * 1e-6))
    }

    /// Compares the clock of the SDR with the radio by the stations both hear (once per frame, from [`CwApp::radar_frame`]).
    pub(crate) fn ears_clock(&mut self, audio: &[RadarRow]) {
        let Some((_, h)) = self.ears_heard() else {
            return;
        };
        let Some(r) = self.ears_radio().filter(|_| self.rig_pending.is_none()) else {
            return;
        };
        let Some(delta) = self.ears.delta_s else {
            return;
        };
        let old = h.at.elapsed().as_secs_f64();
        let conv = self.radio_convention();
        let epoch = self.state.radar.epoch();
        // a callsign that is not sure yet is, when two receivers read the same one there
        let named = |r: &RadarRow| {
            let new = r.closed_for_s.is_none() && r.age_s.is_some_and(|a| a + old <= PAIR_S);
            let call = r.call.as_ref().filter(|_| new).map(|c| c.text.clone());
            call.filter(|c| !c.contains('?'))
        };
        let mut found = Vec::new();
        for a in audio {
            let Some(call) = named(a) else { continue };
            // where it was first read, and still is: a dial on the move gives no frequency
            let (Some(first), Ok(rf)) = (
                self.rig_heard.get(&(epoch, a.channel)),
                cw_rig::audio_to_rf(&r.state, a.freq_hz, &conv),
            ) else {
                continue;
            };
            if (first - rf).abs() > crate::rig::STATION_DRIFT_HZ {
                continue;
            }
            // the same transmission: a station that moved is read later at the new place
            let far = h.rows.iter().find(|x| {
                named(&x.row).as_ref() == Some(&call)
                    && matches!((x.row.last_read_s, a.last_read_s), (Some(s), Some(t))
                        if (s + delta - t).abs() <= PAIR_S)
            });
            if let Some(x) = far {
                found.push((call, rf, x.freq_khz * 1000.0));
            }
        }
        for (call, rf, sdr) in found {
            self.ears.clock.pair(&call, rf, sdr);
        }
        self.extra.sdr.ears_ppm = self.ears.clock.sure(self.extra.sdr.ears_ppm);
    }

    /// Another receiver has another clock.
    pub(crate) fn ears_forget_clock(&mut self) {
        self.ears.clock = Clock::default();
        self.extra.sdr.ears_ppm = None;
    }

    /// The state of the SDR in the background in words; `None` while the switch is off.
    pub(crate) fn ears_state(&self) -> Option<EarsState> {
        if !self.extra.sdr.ears {
            return None;
        }
        let bad = |text: String| EarsState {
            text,
            short: txt().ears_off.into(),
            bad: true,
            now: true,
        };
        // not now, and nothing is wrong: only the settings say so
        let later = |text: &str, bad: bool| EarsState {
            text: text.into(),
            short: String::new(),
            bad,
            now: false,
        };
        if self.extra.sdr.use_sdr {
            return Some(later(txt().ears_main, true));
        }
        let radio = matches!(self.extra.rig_source.as_str(), "rigctld" | "flrig" | "n1mm");
        let now = self.ears_wanted();
        if !radio {
            return Some(EarsState {
                now,
                ..bad(txt().ears_rig.into())
            });
        }
        if !self.ears_device() {
            let text = fill(txt().ears_pick, &[txt().refresh]);
            return Some(EarsState { now, ..bad(text) });
        }
        if !now {
            return Some(later(txt().ears_wait_rx, false));
        }
        let v = &self.ears.view;
        let Some((_, h)) = self.ears_heard() else {
            // the reason stands also while the next try is on its way
            if let Some((e, _)) = &self.ears.failed {
                let e = crate::sdr_ui::failure_text(e);
                return Some(bad(fill(txt().ears_fail, &[&e])));
            }
            if self.ears.radio.is_none() {
                return Some(bad(txt().ears_wait.into()));
            }
            // a link that runs but has not brought a look yet is still starting
            let link = match v.link {
                None | Some(LinkState::Running) => LinkState::Connecting,
                Some(l) => l,
            };
            let mut text = crate::sdr_ui::link_text(link).to_string();
            if !v.why.is_empty() {
                text = format!(
                    "{text} ({})",
                    crate::sdr_ui::failure_text(&v.why.clone().into())
                );
            }
            let new = v.heard.is_none() && self.ears.since.is_some_and(|t| t.elapsed() < STARTING);
            if new {
                return Some(EarsState {
                    short: text.clone(),
                    text,
                    bad: false,
                    now: true,
                });
            }
            return Some(bad(text));
        };
        let khz = |f: f64| format!("{f:.0}");
        let (lo, hi) = h.range_khz;
        let mut short = fill(txt().ears_run, &[&khz(lo), &khz(hi)]);
        let unsure = self.ears_ppm().is_none();
        if v.overload {
            short = format!("{short} · {}", txt().ears_over);
        } else if unsure {
            short = format!("{short} · {}", txt().ears_unchecked);
        }
        let n = fill(txt().ears_signals, &[&h.signals.to_string()]);
        let mut text = format!("{short} · {n}");
        if v.lost > 0 {
            let comma = crate::strings::lang().decimal_comma();
            let lost = crate::lost::lost_text(v.lost, v.rate, comma);
            let frames = fill(txt().sdr_lost_tip, &[&v.lost.to_string()]);
            text = format!("{text} · {lost} ({frames})");
            if v.lossy {
                text = format!("{text} · {}", txt().sdr_lossy);
            }
        }
        Some(EarsState {
            text,
            short,
            bad: v.overload || unsure,
            now: true,
        })
    }

    /// Whether the stations of the SDR should be there and are not: the card and the bar say so, else the band would only look empty.
    pub(crate) fn ears_lost(&self) -> bool {
        self.ears_heard().is_none() && self.ears_state().is_some_and(|e| e.now && e.bad)
    }

    /// The tone a station is named by, Hz: of an RTTY station the mark, as in the Mark field and in a spot (T67.38a); the row has the middle of
    /// its two tones.
    pub(crate) fn named_hz(&self, r: &RadarRow) -> f64 {
        let rtty = &self.extra.rtty;
        match r.mode {
            cw_lang::radar::RadarMode::Rtty => r.freq_hz + rtty.mark_hz() - rtty.center_hz,
            cw_lang::radar::RadarMode::Cw => r.freq_hz,
        }
    }

    /// The frequency of a station in kHz as text (Hz of its tone without a radio), with `≈` while the clock of the SDR that measured it is
    /// not checked.
    pub(crate) fn station_place(&self, r: &RadarRow) -> String {
        let hz = self.named_hz(r);
        let f = self.tone_khz(hz).unwrap_or_else(|| format!("{hz:.0} Hz"));
        if is_far(r.channel) && self.ears_ppm().is_none() {
            format!("\u{2248}{f}")
        } else {
            f
        }
    }

    /// What is known of the clock of the SDR, and whether that is nothing yet.
    pub(crate) fn ears_clock_text(&self) -> (String, bool) {
        match self.ears_ppm() {
            Some(p) => {
                let p = crate::iq_file::local(&format!("{p:+.1}"));
                (fill(txt().ears_clock, &[&p]), false)
            }
            None => (txt().ears_clock_new.to_string(), true),
        }
    }
}

/// Whether the key of the queue is of a station that only the SDR hears.
pub fn is_far(key: u32) -> bool {
    is_lasting(key)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::settings::Settings;
    use cw_lang::radar::{PhaseKind, PhaseSource, RadarCall, RadarMode, RadarPhase};
    use cw_sim::iq::{render_iq, IqScene, IqStation};

    /// A station that ended its CQ a second ago, at stream time 100.
    fn row(channel: u32, call: &str) -> RadarRow {
        RadarRow {
            channel,
            mode: RadarMode::Cw,
            freq_hz: 0.0,
            call: (!call.is_empty()).then(|| RadarCall {
                text: call.into(),
                uncertain: false,
                in_book: false,
            }),
            first_call: false,
            last_read_s: Some(99.0),
            age_s: Some(1.0),
            freshness: Freshness::Live,
            closed_for_s: None,
            wpm: Some(28.0),
            last_wpm: None,
            baud: None,
            shift_hz: None,
            snr_db: Some(18.0),
            doubt: None,
            tail: String::new(),
            phase: Some(RadarPhase {
                kind: PhaseKind::Cq,
                source: PhaseSource::Words,
                ongoing: false,
                t_end: 99.0,
                quote: String::new(),
            }),
            cq_count: 1,
            events: Vec::new(),
        }
    }

    fn heard(channel: u32, call: &str, khz: f64) -> HeardRow {
        HeardRow {
            row: row(channel, call),
            freq_khz: khz,
        }
    }

    fn view(rows: Vec<HeardRow>) -> EarsView {
        EarsView {
            link: Some(LinkState::Running),
            heard: Some(Heard {
                rows,
                time_s: 100.0,
                at: Instant::now(),
                range_khz: (7_000.0, 7_092.0),
                signals: 4,
            }),
            ..EarsView::default()
        }
    }

    const RADIO: RigState = RigState {
        freq_hz: 7_030_000.0,
        mode: cw_rig::RigMode::Cw,
        ptt: None,
    };
    const CONV: cw_rig::Convention = cw_rig::Convention {
        display: cw_rig::DisplayKind::Signal,
        pitch_hz: 600.0,
    };

    fn seat(ppm: Option<f64>) -> Seat<'static> {
        Seat {
            radio: &RADIO,
            conv: &CONV,
            ppm,
            own_call: "SP9TEST",
            run_no: 1,
            here: None,
            delta_s: 50.0,
            old_s: 0.4,
        }
    }

    #[test]
    fn the_centre_goes_after_the_radio_and_covers_the_low_edge_of_the_band() {
        let half = 46_080.0;
        let c = centre_for(14_025_000.0, None, half);
        assert!((c - 14_045_580.0).abs() < 0.5, "{c}");
        // inside: it stays; a new centre would close every track
        assert!((centre_for(14_080_000.0, Some(c), half) - c).abs() < 1e-9);
        // higher up the radio is in the middle, and never outside the band
        assert!((centre_for(14_200_000.0, Some(c), half) - 14_200_000.0).abs() < 0.5);
        assert!((centre_for(14_349_000.0, Some(c), half) - 14_303_920.0).abs() < 0.5);
        // a narrow band and another one
        assert!((centre_for(10_120_000.0, Some(c), half) - 10_145_580.0).abs() < 0.5);
        assert!((centre_for(27_500_000.0, None, half) - 27_500_000.0).abs() < 0.5);
        // 40 m from a centre that reaches it from the other side of nothing
        assert!((centre_for(7_001_000.0, Some(6_990_000.0), half) - 7_045_580.0).abs() < 0.5);
    }

    #[test]
    fn the_clock_is_the_median_and_one_station_does_not_change_a_known_one() {
        let mut c = Clock::default();
        assert_eq!(c.ppm(None), None);
        assert_eq!(c.ppm(Some(2.0)), Some(2.0));
        c.pair("DL1ABC", 14_020_000.0, 14_020_000.0 * (1.0 + 23.5e-6));
        assert!((c.ppm(None).unwrap() - 23.5).abs() < 1e-3);
        assert_eq!(c.ppm(Some(2.0)), Some(2.0));
        // one station is not written down; a second one that agrees counts, one that does not leaves the clock unknown
        assert_eq!(c.sure(None), None);
        let mut two = c.clone();
        two.pair("OK1XYZ", 14_021_000.0, 14_021_000.0 * (1.0 + 23.7e-6));
        assert!((two.ppm(None).unwrap() - 23.6).abs() < 1e-3);
        two.pair("OK1XYZ", 14_021_000.0, 14_021_600.0);
        assert_eq!((two.ppm(None), two.ppm(Some(2.0))), (None, Some(2.0)));
        // too far to be the clock
        c.pair("DL9XX", 14_020_000.0, 14_022_000.0);
        c.pair("OK1XYZ", 14_021_000.0, 14_021_000.0 * (1.0 + 23.7e-6));
        c.pair("F5ABC", 14_022_000.0, 14_022_000.0 * (1.0 - 60.0e-6));
        assert!((c.ppm(Some(2.0)).unwrap() - 23.5).abs() < 1e-3);
        assert_eq!(c.ppm(Some(23.4)), Some(23.4), "a small change is none");
        assert!((c.sure(None).unwrap() - 23.5).abs() < 1e-3);
    }

    #[test]
    fn a_station_stands_once_and_the_own_signal_never() {
        let list = [
            heard(1, "DL1ABC", 7_050.0),
            heard(2, "OK1XYZ", 7_030.4),
            heard(3, "", 7_031.01),
            heard(4, "SP9TEST", 7_060.0),
            heard(5, "F5ABC", 7_030.02),
            heard(6, "", 7_035.0),
        ];
        let on_audio = [(7_030_390.0, row(7, "OK1XYZ")), (7_031_000.0, row(8, ""))];
        let audio: Vec<(f64, &RadarRow)> = on_audio.iter().map(|(f, r)| (*f, r)).collect();
        let keys = |s: &Seat| {
            let r = far_rows(&list, s, &audio);
            r.iter().map(|r| r.channel & 0xff).collect::<Vec<_>>()
        };
        assert_eq!(keys(&seat(Some(0.0))), vec![1, 6]);
        // the station the radio was tuned to stays: the queue knows it
        let mut s = seat(Some(0.0));
        s.here = Some(far_key(1, 5));
        assert_eq!(keys(&s), vec![1, 5, 6]);
        let r = &far_rows(&list, &seat(Some(0.0)), &audio)[0];
        assert!(is_far(r.channel) && r.channel == far_key(1, 1) && r.channel != far_key(2, 1));
        assert!((r.freq_hz - 20_600.0).abs() < 0.01, "{}", r.freq_hz);
        // the times are of the audio, the age counts on
        assert!((r.phase.as_ref().unwrap().t_end - 149.0).abs() < 1e-9);
        assert!((r.age_s.unwrap() - 1.4).abs() < 1e-9);
        // the clock: 23.5 ppm of 7050 kHz are 166 Hz
        let fast = [heard(1, "DL1ABC", 7_050.0 * (1.0 + 23.5e-6))];
        let r = far_rows(&fast, &seat(Some(23.5)), &[]);
        assert!((r[0].freq_hz - 20_600.0).abs() < 0.01);
        let old = Seat {
            old_s: 40.0,
            ..seat(Some(0.0))
        };
        assert_eq!(far_rows(&list, &old, &audio)[0].freshness, Freshness::Old);
        // the radio is on another band already
        let radio = RigState {
            freq_hz: 14_020_000.0,
            ..RADIO
        };
        let away = Seat {
            radio: &radio,
            ..seat(Some(0.0))
        };
        assert!(far_rows(&list, &away, &[]).is_empty());
    }

    fn wav(dir: &std::path::Path, stations: Vec<IqStation>, secs: f64) -> PathBuf {
        let frames = render_iq(&IqScene {
            seed: 3,
            sample_rate: 96_000,
            duration_s: secs,
            noise_dbfs: -45.0,
            stations,
        });
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("band.wav");
        let head = cw_iq::iqfile::IqHeader {
            sample_rate: 96_000,
            format: cw_iq::iqfile::SampleFormat::S24,
            center_hz: Some(7_045_580.0),
            start_unix: Some(1_795_824_000.0),
        };
        let mut w = cw_iq::iqfile::IqWriter::create(&path, &head, Default::default()).unwrap();
        w.write(&frames).unwrap();
        w.finish().unwrap();
        path
    }

    fn cq(call: &str, offset_hz: f64) -> IqStation {
        IqStation {
            text: format!("CQ TEST {call} {call} TEST"),
            wpm: 28.0,
            offset_hz,
            snr_db: 25.0,
            start_s: 0.5,
            repeat_gap_s: Some(3.0),
            carrier: false,
        }
    }

    /// K10: 16 stations at 96 kS/s in real time on one thread, no frame lost.
    /// `cargo test --release -p cw-app sixteen_stations -- --ignored --nocapture`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn sixteen_stations_in_real_time_lose_no_frame() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-ears-{}-k10", std::process::id()));
        let calls = ["DL1ABC", "OK1XYZ", "G3TXF", "F5IN"];
        let stations = (0..16)
            .map(|k| cq(calls[k % 4], -36_000.0 + 4_500.0 * k as f64))
            .collect();
        let file = wav(&dir, stations, 30.0);
        let model = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(cw_iq::trackdec::DEFAULT_MODEL_DIR);
        let open: Opener = Box::new(move || sdr::open_file(&file));
        let run = EarsRun::start(open, model, 16, 7_045_580.0, 1, None).unwrap();
        let ticks = || -> f64 {
            std::fs::read_dir("/proc/self/task")
                .unwrap()
                .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("stat")).ok())
                .find(|s| s.contains("(ears)"))
                .map(|s| {
                    let f: Vec<&str> = s.split_whitespace().collect();
                    f[13].parse::<f64>().unwrap() + f[14].parse::<f64>().unwrap()
                })
                .unwrap()
        };
        std::thread::sleep(Duration::from_secs(8));
        let (a, t) = (ticks(), Instant::now());
        std::thread::sleep(Duration::from_secs(18));
        let share = (ticks() - a) / t.elapsed().as_secs_f64();
        let v = run.view();
        let n = v.heard.as_ref().unwrap().signals;
        println!("K10: {share:.1} % of a core, {n} signals, {} lost", v.lost);
        assert!(v.error.is_none(), "{:?}", v.error);
        assert_eq!((n, v.lost), (16, 0));
        assert!(share <= 50.0, "{share}");
    }

    /// A window in the Contest area with a radio and an engine that hears nothing.
    fn window(dir: &str) -> (CwApp, crate::rig::tests::Radio) {
        let radio = crate::rig::tests::radio("0");
        let d = cw_testkit::temp_dir().join(format!("cw-app-ears-{}-{dir}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let mut app = CwApp::with_settings(Settings::default(), d.join("settings.json"));
        app.extra.workspace = crate::workspace::Workspace::Contest.as_str().into();
        app.extra.my_call = "SP9TEST".into();
        app.state.radar_on = true;
        app.extra.rig_source = "rigctld".into();
        app.extra.rig_addr = radio.0.clone();
        app.extra.rig_tune = true;
        let mut cfg = Settings::default().to_engine_config(8000);
        cfg.decoder = cw_engine::DecoderKind::Classic;
        let silence = crate::demo::DemoSource::with_rate(vec![0.0; 80_000], 1.0, 8000);
        let (worker, _) = cw_engine::Worker::spawn(cfg, Box::new(silence)).unwrap();
        app.worker = Some(worker);
        app.test_live = true;
        (app, radio)
    }

    fn frames(app: &mut CwApp, ctx: &egui::Context, ms: u64, done: impl Fn(&CwApp) -> bool) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end && !done(app) {
            app.sync_rig(ctx);
            app.radar_frame();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_recording_of_a_band_gives_its_stations_and_the_thread_ends() {
        let dir = cw_testkit::temp_dir().join(format!("cw-app-ears-{}-iq", std::process::id()));
        let file = wav(
            &dir,
            vec![cq("DL1ABC", -30_000.0), cq("OK1XYZ", 21_000.0)],
            12.0,
        );
        let open: Opener = Box::new(move || {
            let spec = format!("file:{}", file.display());
            let o = cw_sdr::spec::open_source(&spec, 0.0, 96_000, None, false, None)
                .map_err(|e| e.0)?;
            let cfg = cw_sdr::ReceiverConfig {
                lossless: true,
                ..Default::default()
            };
            Receiver::spawn(o.factory, o.settings, cfg).map_err(|e| Fault::Said(e.to_string()))
        });
        let model = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(cw_iq::trackdec::DEFAULT_MODEL_DIR);
        let before = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(50)));
        let run = EarsRun::start(
            open,
            model.clone(),
            8,
            7_045_580.0,
            1,
            Some(Arc::new(before)),
        )
        .unwrap();
        run.configure(ExchangeFormat::RstZone, "SP9TEST");
        let end = Instant::now() + Duration::from_secs(40);
        let mut last = EarsView::default();
        while last.error.is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
            last = run.view();
        }
        let h = last.heard.expect("a look");
        let at = |call: &str| {
            h.rows
                .iter()
                .find(|r| r.row.call.as_ref().is_some_and(|c| c.text == call))
                .map(|r| r.freq_khz)
                .unwrap_or_else(|| panic!("{call}: {:?}", h.rows))
        };
        assert!((at("DL1ABC") - 7_015.58).abs() < 0.03);
        assert!((at("OK1XYZ") - 7_066.58).abs() < 0.03);
        assert!((h.range_khz.0 - 6_999.5).abs() < 0.01 && (h.range_khz.1 - 7_091.66).abs() < 0.01);
        // the end of the stream is an end of the listening, said in words
        assert!(last.error.is_some());
        run.end().unwrap().join().unwrap();
        // a receiver that does not open
        let shut: Opener = Box::new(|| Err(Fault::NoDevice));
        let run = EarsRun::start(shut, model, 8, 7.0e6, 2, None).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while run.view().error.is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(run.view().error, Some(Fault::NoDevice));
    }

    #[test]
    fn the_key_takes_the_radio_to_a_station_only_the_sdr_hears_and_the_audio_starts_over() {
        let (mut app, (_, sets, dial)) = window("key");
        let ctx = egui::Context::default();
        let sent = || sets.lock().unwrap().clone();
        frames(&mut app, &ctx, 4000, |a| a.radio_reading().is_some());
        assert!(app.ears.run.is_none() && app.ears_state().is_none(), "off");
        app.extra.sdr.ears = true;
        app.ears_step(&ctx);
        let s = app.ears_state().unwrap();
        assert!(s.bad && s.text.contains(txt().refresh), "{}", s.text);
        assert!(app.ears.run.is_none(), "the Demo is no receiver");
        // the clock of the SDR is 23.5 ppm fast, and one station is heard by both
        let off = 1.0 + 23.5e-6;
        let list = |c: f64| {
            vec![
                heard(1, "OK1XYZ", 7_030.3 * off),
                heard(2, "DL1ABC", c * off),
            ]
        };
        app.ears.file = Some("none.wav".into());
        app.ears.started = Some(device_of(&app.extra.sdr));
        app.ears.run = Some(EarsRun::of_view(view(list(7_050.0)), 7_045_580.0));
        app.state.stream_time_s = 100.0;
        app.state.apply(cw_engine::EngineEvent::ChannelOpened {
            channel: 3,
            freq_hz: 900.0,
            time_s: 90.0,
        });
        for (i, c) in "CQ TEST OK1XYZ TEST ".chars().enumerate() {
            let token = match c {
                ' ' => cw_core::token::SPACE,
                c => cw_core::token::encode(&c.to_string()).unwrap()[0],
            };
            let ch = crate::state::tests::ch(token, 98.0 + 0.1 * i as f64);
            app.state.radar.on_char(3, &ch);
        }
        frames(&mut app, &ctx, 700, |_| false);
        assert!((app.ears_ppm().unwrap() - 23.5).abs() < 1.5);
        assert_eq!(app.extra.sdr.ears_ppm, None, "one station only");
        assert!(!app.ears_clock_text().1);
        let far = far_key(1, 2);
        assert_eq!(app.state.sap.queue().view().next_station(), Some(far));
        let f = app.radar_frame();
        // the Radar has what the radio hears, the queue the other station too, and nobody twice
        assert_eq!(
            f.rows.iter().map(|r| r.channel).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(
            f.queue_rows.iter().map(|r| r.channel).collect::<Vec<_>>(),
            vec![3, far]
        );
        assert!(app.wf_stations.iter().all(|s| s.channel == 3));
        assert_eq!(crate::next_ui::heard_text(&f.queue_rows[1]), "SDR 18 dB");
        // nothing was sent by itself; the radio cannot listen to it where it is
        assert!(sent().is_empty());
        let epoch = app.state.radar.epoch();
        app.sap_act(cw_lang::sap::ActionKind::Listen, Some(far), epoch);
        app.sap_act(
            cw_lang::sap::ActionKind::TogglePin,
            Some(far),
            app.state.radar.epoch(),
        );
        assert_eq!(app.rig_note.take().unwrap().0, txt().ears_listen);
        app.sap_act(cw_lang::sap::ActionKind::TogglePin, Some(far), epoch);
        // one press, one command, within 50 Hz
        app.rig_tune_next(true);
        assert!(app.rig_pending.is_some(), "{:?}", app.rig_note);
        app.rig_tune_next(true);
        frames(&mut app, &ctx, 3000, |a| a.rig_pending.is_none());
        let s = sent();
        assert_eq!(s.len(), 1, "{s:?}");
        let to: f64 = s[0][2..].parse().unwrap();
        assert!((to - 7_050_000.0).abs() <= 50.0, "{to}");
        // what the decoder still held of the station before gets to no card
        let late = crate::state::tests::ch(cw_core::token::encode("E").unwrap()[0], 101.0);
        app.state.apply(cw_engine::EngineEvent::Char {
            channel: 3,
            ch: late,
        });
        assert!(app.radar_frame().rows.is_empty());
        // the audio from before is gone: a new epoch, the window at the pitch, and the station is on the radio
        assert_ne!(app.state.radar.epoch(), epoch);
        assert!((app.freq_hz - app.extra.rig_pitch_hz).abs() < 1e-9);
        app.radar_frame();
        let q = app.state.sap.queue().view();
        // the station that only the radio was to show is far away now: the SDR has it
        assert_eq!((q.here, q.next_station()), (Some(far), Some(far_key(1, 1))));
        assert_eq!(app.here_line().unwrap().name, "DL1ABC");
        // an old look, and a link that is down, have no stations; while the radio transmits the list stands
        let rows = |a: &CwApp| a.ears_rows(&[]).len();
        *dial.lock().unwrap() = 7_010_000;
        frames(&mut app, &ctx, 3000, |a| {
            a.radio_reading().unwrap().state.freq_hz < 7_020_000.0
        });
        assert_eq!(rows(&app), 2);
        app.ears.view.link = Some(LinkState::Reconnecting);
        assert_eq!(rows(&app), 0);
        assert!(app.ears_state().unwrap().bad);
        app.ears.view.link = Some(LinkState::Running);
        app.ears.view.heard.as_mut().unwrap().at = Instant::now() - Duration::from_secs(4);
        assert_eq!(rows(&app), 0);
        // ... but not while the radio transmits: the list stands
        app.state
            .tx
            .report(cw_lang::txgate::TxSource::Radio, 100.0, true);
        assert!(app.state.tx.transmitting());
        assert_eq!(rows(&app), 2);
        app.ears_step(&ctx);
        // ... and till the first look after it, so that no pin is lost
        app.state.tx = Default::default();
        assert_eq!(rows(&app), 2);
        app.ears.sent = Instant::now().checked_sub(Duration::from_secs(4));
        app.ears.view.heard.as_mut().unwrap().at = Instant::now() - Duration::from_secs(4);
        assert_eq!(rows(&app), 0);
        // another axis of the radio: the clock was compared with the old one
        app.extra.sdr.ears_ppm = Some(5.0);
        app.extra.rig_display = "carrier".into();
        app.ears_step(&ctx);
        assert_eq!(app.ears_ppm(), None);
        // a tuning that was not confirmed but did move the radio far: nothing of the old audio stays either
        let epoch = app.state.radar.epoch();
        app.rig_doubt = Some((7_010_500.0, Instant::now()));
        frames(&mut app, &ctx, 3000, |a| a.rig_doubt.is_none());
        assert_eq!(app.state.radar.epoch(), epoch, "it stayed near");
        app.rig_doubt = Some((7_050_000.0, Instant::now()));
        frames(&mut app, &ctx, 3000, |a| a.rig_doubt.is_none());
        assert_ne!(app.state.radar.epoch(), epoch);
        // the switch off: nothing is left
        app.extra.sdr.ears = false;
        app.ears_step(&ctx);
        assert!(app.ears.run.is_none() && app.ears_state().is_none() && rows(&app) == 0);
        assert_eq!(sent().len(), 1);
    }

    #[test]
    fn the_sdr_goes_after_the_band_of_the_radio_and_waits_before_it_tries_again() {
        let (mut app, (_, sets, dial)) = window("band");
        let ctx = egui::Context::default();
        app.extra.sdr.ears = true;
        app.ears.file = Some("there-is-no-such-file.wav".into());
        // without a frequency of the radio nothing is opened
        app.ears_step(&ctx);
        assert!(app.ears.run.is_none());
        assert_eq!(app.ears_state().unwrap().text, txt().ears_wait);
        app.ears.started = Some(device_of(&app.extra.sdr));
        app.ears.run = Some(EarsRun::of_view(view(Vec::new()), 7_045_580.0));
        frames(&mut app, &ctx, 4000, |a| a.radio_reading().is_some());
        frames(&mut app, &ctx, 100, |_| false);
        let centre = |a: &CwApp| a.ears.run.as_ref().unwrap().center_hz;
        assert!((centre(&app) - 7_045_580.0).abs() < 1.0);
        let s = app.ears_state().unwrap();
        assert!(s.short.contains("7000"), "{}", s.short);
        // the clock is not checked: the bar says it and the frequencies of the SDR are about
        assert!(s.bad && s.short.contains(txt().ears_unchecked));
        let mut r = row(far_key(1, 2), "DL1ABC");
        r.freq_hz = 20_600.0;
        assert!(app.station_place(&r).starts_with('\u{2248}'));
        r.channel = 2;
        assert!(!app.station_place(&r).starts_with('\u{2248}'));
        app.extra.sdr.ears_ppm = Some(1.0);
        let s = app.ears_state().unwrap();
        assert!(!s.bad && s.now && !app.ears_lost(), "{}", s.short);
        *dial.lock().unwrap() = 14_020_000;
        frames(&mut app, &ctx, 3000, |a| centre(a) > 14.0e6);
        assert!((centre(&app) - 14_045_580.0).abs() < 1.0);
        assert!(sets.lock().unwrap().is_empty(), "the radio is not touched");
        // it fails: the reason is said, the reception goes on, and the next try is later
        let run = app.ears.run.as_ref().unwrap();
        run.with_view(|v| v.error = Some(Fault::NoDevice));
        app.ears_step(&ctx);
        app.ears_step(&ctx);
        assert!(app.ears.run.is_none() && app.worker.is_some());
        let s = app.ears_state().unwrap();
        assert!(s.bad && s.text.contains(txt().sdr_no_device) && s.short == txt().ears_off);
        assert!(app.ears_lost() && app.here_line().unwrap().sdr_off);
        app.state.radar_on = true;
        let lines = app.bar_next_line();
        assert!(lines[0].contains(txt().ears_card_off), "{lines:?}");
        // a thread that hangs in its driver holds the one that opens the device next for a moment only
        let (go, held) = channel::<()>();
        app.ears.old = Some(Arc::new(std::thread::spawn(move || {
            let _ = held.recv();
        })));
        let t = Instant::now();
        wait_until_free(&app.ears.stop_for_another().unwrap());
        assert!(t.elapsed() < Duration::from_secs(3) && app.ears.old.is_some());
        drop(go);
        // a typed frequency is no radio: nothing says when it transmits
        app.extra.rig_source = "manual".into();
        app.extra.rig_manual_hz = 7_030_000.0;
        frames(&mut app, &ctx, 200, |_| false);
        assert!(app.ears_radio().is_none() && app.ears.run.is_none());
        assert_eq!(app.ears_state().unwrap().text, txt().ears_rig);
        app.extra.rig_source = "rigctld".into();
        // RTTY has no queue
        app.extra.rtty_enabled = true;
        app.ears_step(&ctx);
        let s = app.ears_state().unwrap();
        assert!(s.text == txt().ears_wait_rx && !s.now && !s.bad);
    }
}
