//! The SDR part of `cw-cli bridge --sdr` (M44, T44.12): the page cannot open a USB device or a pipe, so the bridge runs the receiver (the
//! same `cw_sdr` code as the program's mode "Receiver") and gives the page the audio of the dial frequency to poll:
//!
//!   GET  /api/sdr/state            -> {name, rate, link, center_hz, dial_hz, gain_db, agc, overload, peak_dbfs, lost_frames, holes, audio_end, error}
//!   GET  /api/sdr/audio?since=N    -> 16 bytes (u64 first sample, f64 dial of the axis, little endian) and up to 2 s of 8 kHz mono `i16`
//!                                     and, after an outage of the receiver, the header X-CW-Clock: "<sample> <Unix seconds>": the hour of a
//!                                     sample since it came back, the last one before the end of the answer (T44.41)
//!   GET  /api/sdr/key              -> {key}   (a session key for the settings, as the spots key)
//!   POST /api/sdr/set (X-CW-Sdr)   -> {"dial_hz": N, "gain_db": N, "agc": bool}, each optional
//!                                     -> {ok, gain_db, agc}: done, with the values in force; 409 {error}: the receiver refused, with its reason; 504: no
//!                                        answer within 6 s (it may still be carried out: the state says)
//!   POST /api/sdr/open (X-CW-Sdr)  -> {opening}: one new try to open a receiver that did not open or was lost (T44.41); `false`: it works or is
//!                                     being opened, nothing was done. The state says what came of it.
//!
//! A receiver that has been received and is lost (its cable fell out) is opened again without being asked, as in the program: a new helper each
//! 2 to 10 s until it is there. One that has never been received is not: another program may have it, and a person asks for a new try.
//!
//! A chunk of audio never crosses a change of the axis (the dial moved or the SDR was retuned): its dial is the one the samples are on,
//! and a chunk that straddles a change is tagged `NaN` and the page does not draw it (the rule of the program, threshold U1b). The
//! bridge only receives: nothing here sends to the device but the frequency, the gain and the AGC.

use cw_engine::AudioSource;
use cw_sdr::rx::{SdrAudioSource, SdrHandle, SdrStatus, AUDIO_RATE};
use cw_sdr::spec::{demo_receiver, open_source};
use cw_sdr::{Command, DeviceError, DeviceFactory, Receiver, ReceiverConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Seconds of audio kept for the page to catch up on.
const KEEP_S: usize = 8;
/// The most samples one answer carries (2 s).
pub const MAX_CHUNK: usize = 2 * AUDIO_RATE as usize;
/// The pump reads this many samples at a time (64 ms): the unit of the axis tags.
const BLOCK: usize = 512;
/// How long an answer of the receiver to a change is waited for (longer than a helper waits for its device, so that its reason comes through).
const ANSWER_WAIT: Duration = Duration::from_secs(6);
/// How long a helper that was told to end is waited for before the next one starts: it may answer an opening first, and it is killed
/// [`cw_sdr::CHILD_GRACE`] after that (as in the program).
const ENDED_WAIT: Duration = cw_sdr::REPLY_WAIT
    .saturating_add(cw_sdr::CHILD_GRACE)
    .saturating_add(Duration::from_secs(1));
/// How often the state of the receiver is read.
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// The dial range the page may ask for, Hz (as the radio's).
pub const DIAL_MIN_HZ: f64 = 100_000.0;
/// See [`DIAL_MIN_HZ`].
pub const DIAL_MAX_HZ: f64 = 60_000_000.0;

/// One block of audio and the dial of the axis it is on (`NaN`: it straddles a change).
struct Block {
    start: u64,
    dial_hz: f64,
    samples: Vec<i16>,
}

struct State {
    blocks: VecDeque<Block>,
    end: u64,
    /// The holes in the sound of the blocks: the first sample after each, and the seconds of silence that it begins with.
    holes: VecDeque<(u64, f64)>,
    status: Option<SdrStatus>,
    ended: bool,
}

/// The receiver of the bridge: a thread reads the audio into a ring, the page polls it.
pub struct SdrBridge {
    shared: Arc<Mutex<State>>,
    handle: SdrHandle,
    quit: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    name: String,
    rate: u32,
}

/// What the page may ask the receiver to do; every field is optional.
#[derive(Debug, Default, PartialEq)]
pub struct SetRequest {
    /// The dial frequency, Hz.
    pub dial_hz: Option<f64>,
    /// The gain, dB.
    pub gain_db: Option<f32>,
    /// The AGC of the device.
    pub agc: Option<bool>,
}

/// Why a change was not made.
#[derive(Debug, PartialEq)]
pub enum SetFailure {
    /// The receiver refused it; the reason for the person.
    Refused(String),
    /// The receiver has not answered in time.
    NoAnswer,
}

/// A text of a driver as an answer to the page may carry it.
fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// What the console says when the bridge ends because its receiver did not start: for a fault of the helper what to look at, as the banner of the
/// program (`sdr_helper_failed`), and the technical words in brackets.
pub fn start_fault(why: &str) -> String {
    match why.strip_prefix("helper: ") {
        Some(what) => format!(
            "The SDR helper failed. Is cw-sdr-soapy from this package? Does another program use the receiver? Help: sdr\\SDR.md ({what})"
        ),
        None => format!("receiver: {why}"),
    }
}

/// Reads a settings body: only the three fields, each checked; anything else (a number out of range, a wrong type, an unknown field) is `Err`
/// with the word for the refusal.
pub fn parse_set(body: &[u8]) -> Result<SetRequest, &'static str> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| "body")?;
    let obj = v.as_object().ok_or("body")?;
    if obj
        .keys()
        .any(|k| !["dial_hz", "gain_db", "agc"].contains(&k.as_str()))
    {
        return Err("field");
    }
    let mut out = SetRequest::default();
    if let Some(d) = obj.get("dial_hz") {
        let hz = d.as_f64().filter(|h| h.is_finite()).ok_or("range")?;
        if !(DIAL_MIN_HZ..=DIAL_MAX_HZ).contains(&hz) {
            return Err("range");
        }
        out.dial_hz = Some(hz);
    }
    if let Some(g) = obj.get("gain_db") {
        let db = g.as_f64().filter(|h| h.is_finite()).ok_or("range")?;
        if !(0.0..=100.0).contains(&db) {
            return Err("range");
        }
        out.gain_db = Some(db as f32);
    }
    if let Some(a) = obj.get("agc") {
        out.agc = Some(a.as_bool().ok_or("body")?);
    }
    if out == SetRequest::default() {
        return Err("empty");
    }
    Ok(out)
}

/// The name the page shows: never the device text of the command line (it may hold local paths). No simulated station is on the air, so every one
/// of them has the name for which the page makes no spots.
fn shown_name(device: &str) -> &'static str {
    if device == "sim" || device.starts_with("sim:") {
        "Demo"
    } else {
        "SDR"
    }
}

/// The receiver of the command line and what has become of it (T44.41). It is opened when the bridge starts; one that did not open is
/// opened once more when a Start on the page asks for it ([`SdrPlace::open_again`]).
#[derive(Clone)]
pub struct SdrPlace {
    ask: Arc<Ask>,
    now: Arc<Mutex<Now>>,
}

/// What the command line asks for.
struct Ask {
    device: String,
    rate: u32,
    gain: Option<f32>,
    realtime: bool,
}

enum Now {
    /// The bridge has a receiver; whether it works is in its state.
    There(Arc<SdrBridge>),
    /// A new try is under way, with this dial.
    Opening(f64),
    /// The helper of the new try did not start or answer: why, and the dial.
    Failed(String, f64),
}

impl SdrPlace {
    /// [`SdrBridge::start`], with what a later try needs. A helper that sees no receiver is no error: it may be plugged in later (T44.41).
    pub fn start(
        device: &str,
        dial_hz: f64,
        rate: u32,
        gain: Option<f32>,
        realtime: bool,
    ) -> Result<Self, String> {
        let first = match SdrBridge::start(device, dial_hz, rate, gain, realtime) {
            Ok(b) => Now::There(Arc::new(b)),
            Err(why) if why == cw_sdr::spec::NO_DEVICE => Now::Failed(why, dial_hz),
            Err(why) => return Err(why),
        };
        Ok(SdrPlace {
            ask: Arc::new(Ask {
                device: device.to_string(),
                rate,
                gain,
                realtime,
            }),
            now: Arc::new(Mutex::new(first)),
        })
    }

    /// Whether the helper sees no receiver.
    pub fn no_device(&self) -> bool {
        matches!(&*self.lock(), Now::Failed(why, _) if why == cw_sdr::spec::NO_DEVICE)
    }

    fn lock(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The receiver, or the state and the dial of a place that has none.
    fn receiver(&self) -> Result<Arc<SdrBridge>, (&'static str, String, f64)> {
        match &*self.lock() {
            Now::There(b) => Ok(Arc::clone(b)),
            Now::Opening(dial) => Err(("connecting", String::new(), *dial)),
            Now::Failed(why, dial) => Err(("ended", short(why), *dial)),
        }
    }

    /// The state for `GET /api/sdr/state`.
    pub fn state_json(&self) -> serde_json::Value {
        match self.receiver() {
            Ok(b) => b.state_json(),
            Err((link, error, dial)) => serde_json::json!({
                "name": shown_name(&self.ask.device),
                "rate": self.ask.rate,
                "link": link,
                "center_hz": 0.0,
                "dial_hz": dial,
                "gain_db": null,
                "agc": false,
                "overload": false,
                "peak_dbfs": null,
                "lost_frames": 0,
                "holes": 0,
                "audio_end": 0,
                "ended": link == "ended",
                "error": error,
            }),
        }
    }

    /// The body of `GET /api/sdr/audio?since=N` ([`SdrBridge::audio`]); without a receiver there are no samples.
    pub fn audio(&self, since: Option<u64>) -> Vec<u8> {
        match self.receiver() {
            Ok(b) => b.audio(since),
            Err((_, _, dial)) => [0u64.to_le_bytes(), dial.to_le_bytes()].concat(),
        }
    }

    /// What the header `X-CW-Holes` of an answer with the samples `start` to `end` says ([`SdrBridge::holes_in`]).
    pub fn holes_in(&self, start: u64, end: u64) -> Option<String> {
        self.receiver().ok()?.holes_in(start, end)
    }

    /// What the header `X-CW-Clock` of an answer that ends at sample `end` says ([`SdrBridge::clock_before`]).
    pub fn clock_before(&self, end: u64) -> Option<String> {
        self.receiver().ok()?.clock_before(end)
    }

    /// Applies a checked request ([`SdrBridge::apply`]).
    pub fn apply(&self, r: &SetRequest) -> Result<cw_sdr::Settings, SetFailure> {
        match self.receiver() {
            Ok(b) => b.apply(r),
            Err(("connecting", ..)) => Err(SetFailure::Refused(
                "the receiver is being opened".to_string(),
            )),
            Err((_, why, _)) => Err(SetFailure::Refused(why)),
        }
    }

    /// Opens the receiver once more when it did not open; returns whether a try has begun. One that works, is being opened or comes back by itself
    /// after a loss is left alone. The try runs on a thread of its own, and its helper starts only when the one before is gone.
    pub fn open_again(&self) -> bool {
        let mut now = self.lock();
        let dial = match &*now {
            Now::There(b) if b.gone() => b.handle.dial_hz(),
            Now::Failed(_, dial) => *dial,
            Now::There(_) | Now::Opening(_) => return false,
        };
        let old = std::mem::replace(&mut *now, Now::Opening(dial));
        drop(now);
        let place = self.clone();
        let thread = std::thread::Builder::new()
            .name("bridge-sdr-open".into())
            .spawn(move || {
                let next = place.once_more(old, dial, ENDED_WAIT);
                *place.lock() = match next {
                    Ok(b) => Now::There(Arc::new(b)),
                    Err(why) => Now::Failed(why, dial),
                };
            });
        if let Err(e) = thread {
            *self.lock() = Now::Failed(e.to_string(), dial);
        }
        true
    }

    /// The body of the thread of [`SdrPlace::open_again`]; what was there before may take `limit` to end.
    fn once_more(&self, old: Now, dial_hz: f64, limit: Duration) -> Result<SdrBridge, String> {
        if let Now::There(b) = old {
            // a request that is still being answered holds it a moment longer
            let end = Instant::now() + limit;
            while Arc::strong_count(&b) > 1 {
                if Instant::now() >= end {
                    return Err("a request to the receiver before has not ended".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if !cw_sdr::wait_for_ended_helpers(limit) {
            return Err("helper: the one before has not ended".into());
        }
        let a = &self.ask;
        SdrBridge::start(&a.device, dial_hz, a.rate, a.gain, a.realtime)
    }
}

impl SdrBridge {
    /// Whether the receiver did not open, so that nothing more comes of it; one that was received is opened again without being asked.
    fn gone(&self) -> bool {
        let Ok(st) = self.shared.lock() else {
            return true;
        };
        st.status.as_ref().is_some_and(|s| {
            // (a receiver that waits between two vain tries looks like one that is being opened; the end of a file is no fault)
            let serves = matches!(
                s.link,
                cw_sdr::LinkState::Running | cw_sdr::LinkState::NotResponding
            );
            let comes_back = st.end > 0 && s.link != cw_sdr::LinkState::Ended;
            !serves && !comes_back && !s.error.is_empty()
        })
    }

    /// Opens `device` (`sim`, `file:`, `helper`, `helper:`; plain `sim` is the Demo of the program: three stations above the dial) and starts reading its
    /// audio.
    pub fn start(
        device: &str,
        dial_hz: f64,
        rate: u32,
        gain: Option<f32>,
        realtime: bool,
    ) -> Result<Self, String> {
        if !(DIAL_MIN_HZ..=DIAL_MAX_HZ).contains(&dial_hz) {
            return Err(format!(
                "--sdr-dial {dial_hz} is outside {DIAL_MIN_HZ} to {DIAL_MAX_HZ} Hz"
            ));
        }
        if let Some(g) = gain {
            if !(0.0..=100.0).contains(&g) {
                return Err(format!("--sdr-gain {g} is outside 0 to 100 dB"));
            }
        }
        let spec = if device == "sim" {
            demo_receiver()
        } else {
            device.to_string()
        };
        let center = cw_sdr::rx::center_for(dial_hz);
        let s =
            open_source(&spec, center, rate, gain, realtime, None).map_err(|e| e.to_string())?;
        let settings = s.settings.clone();
        let received = Arc::new(AtomicBool::new(false));
        let factory = match s.label {
            Some(label) => reopening(
                s.factory,
                spec,
                label,
                settings.clone(),
                Arc::clone(&received),
            ),
            None => s.factory,
        };
        let cfg = ReceiverConfig {
            ring_frames: 1 << 19,
            lossless: s.lossless,
            ..ReceiverConfig::default()
        };
        let rx = Receiver::spawn(factory, s.settings, cfg).map_err(|e| e.to_string())?;
        SdrBridge::receive(
            rx,
            dial_hz,
            settings.sample_rate,
            shown_name(device),
            received,
        )
    }

    /// Reads the audio of `rx`; `received` is set once it has brought some.
    fn receive(
        rx: Receiver,
        dial_hz: f64,
        rate: u32,
        name: &str,
        received: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let src = SdrAudioSource::new(rx, dial_hz, true).map_err(|e| e.to_string())?;
        let handle = src.handle();
        let shared = Arc::new(Mutex::new(State {
            blocks: VecDeque::new(),
            end: 0,
            holes: VecDeque::new(),
            status: None,
            ended: false,
        }));
        let quit = Arc::new(AtomicBool::new(false));
        let (sh, q, h) = (Arc::clone(&shared), Arc::clone(&quit), handle.clone());
        let thread = std::thread::Builder::new()
            .name("bridge-sdr".into())
            .spawn(move || pump(src, h, sh, q, received))
            .map_err(|e| e.to_string())?;
        Ok(SdrBridge {
            shared,
            handle,
            quit,
            thread: Some(thread),
            name: name.into(),
            rate,
        })
    }

    /// The state for `GET /api/sdr/state`.
    pub fn state_json(&self) -> serde_json::Value {
        let Ok(st) = self.shared.lock() else {
            return serde_json::json!({"error": "internal"});
        };
        let now = self.handle.settings();
        let link = st.status.as_ref().map_or("connecting", |s| match s.link {
            cw_sdr::LinkState::Connecting => "connecting",
            cw_sdr::LinkState::Running => "running",
            cw_sdr::LinkState::NotResponding => "not-responding",
            cw_sdr::LinkState::Reconnecting => "reconnecting",
            cw_sdr::LinkState::Ended => "ended",
        });
        // how often sound was lost: the page says that callsigns are missing when this rises often (T44.45)
        let holes = st.status.as_ref().map_or(0, |s| {
            s.counters.overflows.saturating_add(s.counters.ring_drops)
        });
        let (center, gain, agc, overload, peak, lost, dial, error) = match &st.status {
            Some(s) => (
                // now, not at the last look: the page that has just changed them must not see the old ones
                now.center_hz,
                now.gain_db,
                now.agc,
                s.overload,
                s.peak_dbfs,
                s.counters.lost_frames.saturating_add(s.counters.ring_drops),
                self.handle.dial_hz(),
                short(&s.error),
            ),
            None => (
                0.0,
                None,
                false,
                false,
                None,
                0,
                self.handle.dial_hz(),
                String::new(),
            ),
        };
        serde_json::json!({
            "name": self.name,
            "rate": self.rate,
            "link": link,
            "center_hz": center,
            "dial_hz": dial,
            "gain_db": gain,
            "agc": agc,
            "overload": overload,
            "peak_dbfs": peak,
            "lost_frames": lost,
            "holes": holes,
            "audio_end": st.end,
            "ended": st.ended,
            "error": error,
        })
    }

    /// The holes in the sound between the samples `start` and `end` (T44.43): `"<sample>:<seconds>"` for each, with spaces between: the first sample after
    /// the hole, and how many seconds of silence it begins with in the place of what is missing. `None`: no hole there.
    pub fn holes_in(&self, start: u64, end: u64) -> Option<String> {
        let st = self.shared.lock().ok()?;
        let here = st.holes.iter().filter(|h| (start..end).contains(&h.0));
        let said: Vec<String> = here.map(|(at, s)| format!("{at}:{s:.3}")).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// The last time the receiver came back after an outage, before sample `end` of the audio: `"<sample> <Unix seconds>"`, the hour of that sample.
    /// The sound between the two is missing, so whoever counts the hours in samples needs it (T44.41). `None`: no outage yet.
    pub fn clock_before(&self, end: u64) -> Option<String> {
        let points = self.handle.clock_after(0);
        let p = points.iter().rev().find(|p| p.audio_index < end)?;
        Some(format!("{} {:.3}", p.audio_index, p.unix_s))
    }

    /// The body of `GET /api/sdr/audio?since=N`: 16 bytes (first sample number as `u64`, the dial of the axis as `f64`, little endian) and the
    /// samples (`i16` little endian) from `since` on, up to [`MAX_CHUNK`], not across a change of the axis. A `since` that is gone (older than
    /// the ring) or absent starts at the oldest block kept; one at the end gives no samples.
    pub fn audio(&self, since: Option<u64>) -> Vec<u8> {
        let Ok(st) = self.shared.lock() else {
            return Vec::new();
        };
        let want = since.unwrap_or(0);
        let first = st
            .blocks
            .iter()
            .position(|b| b.start + b.samples.len() as u64 > want);
        let Some(i) = first else {
            let mut out = Vec::with_capacity(16);
            out.extend_from_slice(&st.end.to_le_bytes());
            out.extend_from_slice(&self.handle.dial_hz().to_le_bytes());
            return out;
        };
        let head = &st.blocks[i];
        let skip = want
            .saturating_sub(head.start)
            .min(head.samples.len() as u64) as usize;
        let start = head.start + skip as u64;
        let dial = head.dial_hz;
        let mut samples: Vec<i16> = head.samples[skip..].to_vec();
        for b in st.blocks.iter().skip(i + 1) {
            let same = (b.dial_hz.is_nan() && dial.is_nan()) || (b.dial_hz - dial).abs() < 0.5;
            if !same || samples.len() + b.samples.len() > MAX_CHUNK {
                break;
            }
            samples.extend_from_slice(&b.samples);
        }
        let mut out = Vec::with_capacity(16 + samples.len() * 2);
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&dial.to_le_bytes());
        for s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    /// Applies a checked request: the dial (the SDR is retuned when the window would leave the stream), the gain, the AGC.
    /// Waits for the answers of the receiver (the audio goes on meanwhile) and returns the settings in force, or the first refusal.
    pub fn apply(&self, r: &SetRequest) -> Result<cw_sdr::Settings, SetFailure> {
        let mut ids: Vec<u64> = Vec::new();
        let retune = r.dial_hz.and_then(|d| self.handle.move_dial(d, self.rate));
        ids.extend(retune);
        ids.extend(r.gain_db.map(|g| self.handle.command(Command::Gain(g))));
        ids.extend(r.agc.map(|a| self.handle.command(Command::Agc(a))));
        let end = Instant::now() + ANSWER_WAIT;
        let mut refused = None;
        while let Some(&first) = ids.first() {
            for a in self.handle.answers_after(first - 1) {
                if ids.contains(&a.id) {
                    ids.retain(|id| *id != a.id);
                    // a refused centre does not matter when the dial is received on the old one
                    let received = Some(a.id) == retune && r.dial_hz == Some(self.handle.dial_hz());
                    if !received {
                        refused = refused.or(a.result.err());
                    }
                }
            }
            if ids.is_empty() {
                break;
            }
            if Instant::now() >= end {
                return Err(SetFailure::NoAnswer);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        match refused {
            Some(why) => Err(SetFailure::Refused(short(&why))),
            None => Ok(self.handle.settings()),
        }
    }
}

impl Drop for SdrBridge {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The openings of the receiver of a helper: `first` is the one of the helper that has just answered; once sound was `received`, each later one starts
/// a new helper, when the one before is gone, and opens the same device. (The receiver itself waits 2 to 10 s between two tries.)
fn reopening(
    mut first: DeviceFactory,
    spec: String,
    label: String,
    settings: cw_sdr::Settings,
    received: Arc<AtomicBool>,
) -> DeviceFactory {
    Box::new(move || {
        if !received.load(Ordering::Relaxed) {
            return first();
        }
        let other = |why: String| DeviceError::Other(why);
        if !cw_sdr::wait_for_ended_helpers(cw_sdr::CHILD_GRACE) {
            return Err(other("helper: the one before has not ended".into()));
        }
        let (center, rate) = (settings.center_hz, settings.sample_rate);
        let mut s = open_source(&spec, center, rate, settings.gain_db, true, Some(&label))
            .map_err(|e| other(e.to_string()))?;
        (s.factory)()
    })
}

fn pump(
    mut src: SdrAudioSource,
    handle: SdrHandle,
    shared: Arc<Mutex<State>>,
    quit: Arc<AtomicBool>,
    received: Arc<AtomicBool>,
) {
    let mut buf = vec![0.0f32; BLOCK];
    let mut total: u64 = 0;
    let mut last = Instant::now() - STATUS_EVERY;
    // why the first opening failed: the tries after it have no helper any more and only say that the device is gone
    let mut first_fault = String::new();
    while !quit.load(Ordering::Relaxed) {
        let n = src.read(&mut buf);
        if let (Some(filled_s), Ok(mut s)) = (src.take_hole(), shared.lock()) {
            // the receiver goes away (nothing is known yet) and comes back: two at one place are one
            match s.holes.back_mut().filter(|h| h.0 == total) {
                Some(last) => last.1 = last.1.max(filled_s),
                None => s.holes.push_back((total, filled_s)),
            }
            let gone = s.blocks.front().map_or(0, |b| b.start);
            s.holes.retain(|h| h.0 >= gone);
        }
        let now = Instant::now();
        if now.duration_since(last) >= STATUS_EVERY {
            last = now;
            let mut st = handle.status(now);
            if total == 0 {
                if first_fault.is_empty() {
                    first_fault.clone_from(&st.error);
                }
                st.error.clone_from(&first_fault);
            }
            if let Ok(mut s) = shared.lock() {
                s.status = Some(st);
                s.ended = src.is_finished();
            }
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }
        let end = total + n as u64;
        let dial = handle.axis_for(total, end).map_or(f64::NAN, |a| a.dial_hz);
        let samples: Vec<i16> = buf[..n]
            .iter()
            .map(|&v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16)
            .collect();
        if let Ok(mut s) = shared.lock() {
            s.blocks.push_back(Block {
                start: total,
                dial_hz: dial,
                samples,
            });
            s.end = end;
            // keep KEEP_S seconds of audio whatever the size of the blocks the device gave
            while s
                .blocks
                .front()
                .is_some_and(|b| end - b.start > (KEEP_S * AUDIO_RATE as usize) as u64)
            {
                s.blocks.pop_front();
            }
        }
        total = end;
        received.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn a_helper_that_does_not_start_is_said_with_what_to_look_at() {
        let said = start_fault("helper: end of stream");
        assert!(said.contains("cw-sdr-soapy from this package"), "{said}");
        assert!(
            said.ends_with(r"Help: sdr\SDR.md (end of stream)"),
            "{said}"
        );
        assert_eq!(start_fault("--sdr-gain 200"), "receiver: --sdr-gain 200");
    }

    /// T44.41: the hour of a sample after an outage goes with the answers that reach it, and with no earlier one.
    #[test]
    fn the_hour_of_the_receiver_that_came_back_goes_with_the_audio_from_there_on() {
        let mut opened = 0;
        let back = Arc::new(Mutex::new(None::<Instant>));
        let seen = Arc::clone(&back);
        let factory: DeviceFactory = Box::new(move || {
            opened += 1;
            let at = *seen
                .lock()
                .unwrap()
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(400));
            if opened > 1 && Instant::now() < at {
                return Err(DeviceError::Disconnected);
            }
            let faults = cw_sdr::SimFaults {
                // 1 s of sound, then the cable falls out
                disconnect_at: (opened == 1).then_some(96_000),
                ..cw_sdr::SimFaults::default()
            };
            let scene = cw_sdr::SimScene {
                seed: 1,
                noise: 0.01,
                tones: Vec::new(),
                rates: vec![96_000],
            };
            Ok(Box::new(
                cw_sdr::SimDevice::new(scene, faults).realtime(true),
            ))
        });
        let settings = cw_sdr::Settings {
            center_hz: cw_sdr::rx::center_for(7_030_000.0),
            sample_rate: 96_000,
            gain_db: None,
            agc: false,
            antenna: None,
        };
        let cfg = ReceiverConfig {
            reconnect_min: Duration::from_millis(50),
            reconnect_max: Duration::from_millis(50),
            ..ReceiverConfig::default()
        };
        let rx = Receiver::spawn(factory, settings, cfg).unwrap();
        let received = Arc::new(AtomicBool::new(false));
        let b = SdrBridge::receive(rx, 7_030_000.0, 96_000, "SDR", received).unwrap();
        let t0 = Instant::now();
        let clock = loop {
            assert!(t0.elapsed() < Duration::from_secs(20), "not back");
            if let Some(c) = b.clock_before(u64::MAX) {
                break c;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let (sample, unix) = clock.split_once(' ').unwrap();
        let (sample, unix): (u64, f64) = (sample.parse().unwrap(), unix.parse().unwrap());
        // the middle of the 3 s of silence that follow the first second of sound
        assert!((19_000..=20_100).contains(&sample), "{sample}");
        assert!((now - 1.5 - unix).abs() < 0.5, "{unix} {now}");
        assert_eq!(b.clock_before(sample), None);
        assert_eq!(b.clock_before(sample + 1), Some(clock));
        // T44.43: the hole begins 1.5 s before that hour, with its 3 s of silence, and goes with the answer that holds this sample
        let at = sample - 12_000;
        assert_eq!(b.holes_in(0, u64::MAX), Some(format!("{at}:3.000")));
        assert_eq!(b.holes_in(at, at + 1), Some(format!("{at}:3.000")));
        assert_eq!(
            (b.holes_in(0, at), b.holes_in(at + 1, u64::MAX)),
            (None, None)
        );
        assert!(b.state_json()["holes"].is_u64());
    }

    /// T44.41: the bridge is started before the receiver is plugged in: it stays, and a Start on the page finds the receiver that came meanwhile. A
    /// helper that does not start ends it as before.
    #[cfg(unix)]
    #[test]
    fn a_receiver_that_is_not_plugged_in_yet_is_opened_when_a_start_asks() {
        use cw_sdr::proto::{encode_text, FrameKind};
        let dir = cw_testkit::temp_dir().join(format!("cw-bridge-later-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        for (name, kind, text) in [
            (
                "hello",
                FrameKind::Hello,
                r#"{"proto":"CWIQ/1","helper":"stand-in"}"#,
            ),
            ("list", FrameKind::Reply, r#"{"re":"list","devices":[]}"#),
            (
                "plugged",
                FrameKind::Reply,
                r#"{"re":"list","devices":[{"label":"a","name":"A"}]}"#,
            ),
        ] {
            let mut b = Vec::new();
            encode_text(&mut b, kind, text);
            std::fs::write(dir.join(name), b).unwrap();
        }
        let script = dir.join("helper.sh");
        let text =
            r#"cd "$(dirname "$0")"; cat hello; read -r a; cat list; read -r a; cat > /dev/null"#;
        std::fs::write(&script, text).unwrap();
        let device = format!("helper:sh {}", script.display());
        let place = SdrPlace::start(&device, 7_030_000.0, 96_000, None, true).unwrap();
        assert!(place.no_device());
        let s = place.state_json();
        assert_eq!(s["error"], cw_sdr::spec::NO_DEVICE);
        assert_eq!((&s["link"], &s["audio_end"]), (&"ended".into(), &0.into()));
        std::fs::rename(dir.join("plugged"), dir.join("list")).unwrap();
        assert!(place.open_again());
        let t0 = Instant::now();
        while place.receiver().is_err() {
            assert!(t0.elapsed() < Duration::from_secs(20), "not opened");
            assert!(!place.no_device());
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(place);
        std::fs::remove_dir_all(&dir).ok();
        let gone = format!("helper:{}", dir.join("none").display());
        assert!(SdrPlace::start(&gone, 7_030_000.0, 96_000, None, true).is_err());
    }

    /// A request that does not end holds the receiver before: the try is given up with a reason, and the next Start may try again.
    #[test]
    fn a_new_try_does_not_wait_for_a_hanging_request_without_end() {
        let place = SdrPlace::start("sim", 7_030_000.0, 96_000, None, true).unwrap();
        let held = place.receiver().ok().unwrap();
        let old = std::mem::replace(&mut *place.lock(), Now::Opening(7_030_000.0));
        let t0 = Instant::now();
        let why = place
            .once_more(old, 7_030_000.0, Duration::from_millis(100))
            .err()
            .unwrap();
        assert!(why.contains("has not ended"), "{why}");
        assert!(t0.elapsed() >= Duration::from_millis(100));
        drop(held);
        let old = Now::Failed(why, 7_030_000.0);
        assert!(place.once_more(old, 7_030_000.0, ENDED_WAIT).is_ok());
    }

    #[test]
    fn a_settings_body_has_three_checked_fields_and_nothing_else() {
        let ok = parse_set(br#"{"dial_hz": 7030000, "gain_db": 30, "agc": true}"#).unwrap();
        assert_eq!(ok.dial_hz, Some(7_030_000.0));
        assert_eq!(ok.gain_db, Some(30.0));
        assert_eq!(ok.agc, Some(true));
        assert_eq!(parse_set(br#"{"dial_hz": 10}"#), Err("range"));
        assert_eq!(parse_set(br#"{"dial_hz": 99000000}"#), Err("range"));
        assert_eq!(parse_set(br#"{"dial_hz": "7030000"}"#), Err("range"));
        assert_eq!(parse_set(br#"{"gain_db": -1}"#), Err("range"));
        assert_eq!(parse_set(br#"{"gain_db": 500}"#), Err("range"));
        assert_eq!(parse_set(br#"{"agc": 1}"#), Err("body"));
        assert_eq!(parse_set(br#"{"antenna": "A"}"#), Err("field"));
        assert_eq!(parse_set(br#"{"bias_t": true}"#), Err("field"));
        assert_eq!(parse_set(b"{}"), Err("empty"));
        assert_eq!(parse_set(b"[1]"), Err("body"));
        assert_eq!(parse_set(b"nope"), Err("body"));
    }

    /// T44.38: a helper whose receiver another program has: the page gets the words of the driver, also after the tries that follow.
    #[cfg(unix)]
    #[test]
    fn why_the_receiver_did_not_open_stays_in_the_state() {
        use cw_sdr::proto::{encode_text, FrameKind};
        let dir = cw_testkit::temp_dir().join(format!("cw-bridge-refused-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, kind, text) in [
            (
                "hello",
                FrameKind::Hello,
                r#"{"proto":"CWIQ/1","helper":"stand-in"}"#,
            ),
            (
                "list",
                FrameKind::Reply,
                r#"{"re":"list","devices":[{"label":"a","name":"A"}]}"#,
            ),
            (
                "open",
                FrameKind::Reply,
                r#"{"re":"error","message":"the receiver is in use"}"#,
            ),
        ] {
            let mut b = Vec::new();
            encode_text(&mut b, kind, text);
            std::fs::write(dir.join(name), b).unwrap();
        }
        let script = dir.join("helper.sh");
        let text = r#"cd "$(dirname "$0")"; cat hello; read -r a; cat list; read -r a; cat open; cat > /dev/null"#;
        std::fs::write(&script, text).unwrap();
        let device = format!("helper:sh {}", script.display());
        let b = SdrBridge::start(&device, 7_030_000.0, 96_000, None, true).unwrap();
        let t0 = Instant::now();
        let mut tried_again = None;
        // (the second try comes after two seconds)
        while t0.elapsed() < Duration::from_secs(30) {
            let s = b.state_json();
            let error = s["error"].as_str().unwrap().to_string();
            if !error.is_empty() {
                assert!(error.contains("the receiver is in use"), "{error}");
                let since = *tried_again.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(3) {
                    break;
                }
            }
            assert_eq!(s["audio_end"], 0);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(tried_again.is_some());
        drop(b);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// T44.41: a stand-in helper that refuses, does not start the second time and refuses again (`tests/sdr.rs` has one that opens). Its log has a line when a helper
    /// starts and one when it ends.
    #[cfg(unix)]
    #[test]
    fn a_receiver_that_did_not_open_is_tried_once_when_asked_and_one_that_works_is_left_alone() {
        use cw_sdr::proto::{encode_text, FrameKind};
        let dir = cw_testkit::temp_dir().join(format!("cw-bridge-again-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        for (name, kind, text) in [
            (
                "hello",
                FrameKind::Hello,
                r#"{"proto":"CWIQ/1","helper":"stand-in"}"#,
            ),
            (
                "list",
                FrameKind::Reply,
                r#"{"re":"list","devices":[{"label":"a","name":"A"}]}"#,
            ),
            (
                "no",
                FrameKind::Reply,
                r#"{"re":"error","message":"the receiver is in use"}"#,
            ),
        ] {
            let mut b = Vec::new();
            encode_text(&mut b, kind, text);
            std::fs::write(dir.join(name), b).unwrap();
        }
        let script = dir.join("helper.sh");
        // (after the refusal it goes on until its client closes, and then takes a moment to end, as a driver does)
        let text = r#"cd "$(dirname "$0")"; echo start >> log; n=$(grep -c start log)
[ $n -eq 2 ] && { echo end >> log; exit 1; }
cat hello; read -r a; cat list; read -r a; cat no; cat > /dev/null; sleep 0.5; echo end >> log"#;
        std::fs::write(&script, text).unwrap();
        let device = format!("helper:sh {}", script.display());
        let log = || std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        let place = SdrPlace::start(&device, 7_030_000.0, 96_000, None, true).unwrap();
        let until = |what: &str| {
            let t0 = Instant::now();
            while !place.state_json()["error"]
                .as_str()
                .is_some_and(|e| e.contains(what))
            {
                assert!(
                    t0.elapsed() < Duration::from_secs(30),
                    "{what}: {}",
                    place.state_json()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        until("the receiver is in use");
        // nobody asks: no other helper starts
        std::thread::sleep(Duration::from_millis(2500));
        assert_eq!(log(), "start\nend\n");
        assert!(place.open_again());
        // one try at a time, and the old refusal is not the state of the new try
        assert!(!place.open_again());
        let s = place.state_json();
        assert_eq!(
            (&s["link"], &s["error"], &s["name"], &s["audio_end"]),
            (&"connecting".into(), &"".into(), &"SDR".into(), &0.into())
        );
        assert_eq!(place.audio(Some(5)).len(), 16);
        let tune = SetRequest {
            agc: Some(true),
            ..SetRequest::default()
        };
        assert!(matches!(place.apply(&tune), Err(SetFailure::Refused(_))));
        until("helper: ");
        assert_eq!(place.state_json()["ended"], true);
        assert_eq!(log(), "start\nend\nstart\nend\n");
        // a helper that did not start is no reason to give up: the next Start is a new try
        assert!(place.open_again());
        until("the receiver is in use");
        assert_eq!(log().matches("start").count(), 3);
        drop(place);
        assert!(cw_sdr::wait_for_ended_helpers(ENDED_WAIT));
        std::fs::remove_dir_all(&dir).ok();

        let works = SdrPlace::start("sim", 7_030_000.0, 96_000, None, true).unwrap();
        assert!(!works.open_again());
        let t0 = Instant::now();
        while works.state_json()["audio_end"] == 0 && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let end = works.state_json()["audio_end"].as_u64().unwrap();
        assert!(end > 0 && !works.open_again());
        assert!(works.state_json()["audio_end"].as_u64().unwrap() >= end);
    }

    #[test]
    fn a_change_the_receiver_refuses_is_an_error_and_the_dial_stays() {
        let b = SdrBridge::start("sim", 7_030_000.0, 96_000, None, true).unwrap();
        // the simulator receives up to 30 MHz
        let e = b.apply(&SetRequest {
            dial_hz: Some(50.0e6),
            ..SetRequest::default()
        });
        assert!(
            matches!(&e, Err(SetFailure::Refused(why)) if why.contains("out of range")),
            "{e:?}"
        );
        assert_eq!(b.state_json()["dial_hz"], 7_030_000.0);
        let now = b
            .apply(&SetRequest {
                dial_hz: Some(14_030_000.0),
                gain_db: Some(33.0),
                agc: Some(true),
            })
            .unwrap();
        assert_eq!((now.gain_db, now.agc), (Some(33.0), true));
        assert_eq!(now.center_hz, cw_sdr::rx::center_for(14_030_000.0));
        assert_eq!(b.state_json()["dial_hz"], 14_030_000.0);
    }

    #[test]
    fn the_audio_comes_in_chunks_that_do_not_cross_a_change_of_the_dial_and_the_page_can_follow() {
        assert!(SdrBridge::start("sim", 0.0, 96_000, None, true).is_err());
        assert!(SdrBridge::start("sim", 1e12, 96_000, None, true).is_err());
        assert!(SdrBridge::start("sim", f64::NAN, 96_000, None, true).is_err());
        assert!(SdrBridge::start("sim", 7e6, 96_000, Some(1000.0), true).is_err());
        let b = SdrBridge::start("sim", 7_030_000.0, 96_000, None, true).unwrap();
        let t0 = Instant::now();
        let mut got: Vec<(u64, f64, usize)> = Vec::new();
        let mut next = 0u64;
        let mut moved = false;
        while t0.elapsed() < Duration::from_secs(20) {
            let body = b.audio(Some(next));
            let start = u64::from_le_bytes(body[..8].try_into().unwrap());
            let dial = f64::from_le_bytes(body[8..16].try_into().unwrap());
            let n = (body.len() - 16) / 2;
            if n > 0 {
                assert!(start >= next, "{start} before {next}");
                got.push((start, dial, n));
                next = start + n as u64;
            } else {
                std::thread::sleep(Duration::from_millis(20));
            }
            if !moved && next > 8_000 {
                b.apply(&SetRequest {
                    dial_hz: Some(7_031_000.0),
                    ..SetRequest::default()
                })
                .unwrap();
                moved = true;
            }
            if moved && got.iter().any(|g| (g.1 - 7_031_000.0).abs() < 0.5) && next > 24_000 {
                break;
            }
        }
        assert!(moved);
        // the samples are contiguous apart from none (the page asked from where it was), every chunk is on one dial, and the new dial shows
        let mut at = got[0].0;
        for (start, dial, n) in &got {
            assert_eq!(*start, at);
            at += *n as u64;
            assert!(
                dial.is_nan()
                    || (dial - 7_030_000.0).abs() < 0.5
                    || (dial - 7_031_000.0).abs() < 0.5
            );
        }
        assert!(got.iter().any(|g| (g.1 - 7_031_000.0).abs() < 0.5));
        assert!(got.iter().all(|g| g.2 <= MAX_CHUNK));
        let s = b.state_json();
        assert_eq!(s["name"], "Demo");
        // a scene of the command line is not on the air either: the page makes spots of an "SDR" only
        let own = "sim:noise=0.01,cw=2700/0.3/20/CQ DE DL1ABC K";
        let own = SdrBridge::start(own, 7_030_000.0, 96_000, None, true).unwrap();
        assert_eq!(own.state_json()["name"], "Demo");
        assert_eq!(s["rate"], 96_000);
        assert!(s["audio_end"].as_u64().unwrap() >= at);
    }

    #[test]
    fn a_since_that_is_gone_starts_at_the_oldest_block_and_one_at_the_end_is_empty() {
        let b = SdrBridge::start("sim", 7_030_000.0, 96_000, None, true).unwrap();
        let t0 = Instant::now();
        while b.audio(Some(0)).len() <= 16 && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let first = b.audio(None);
        assert!(first.len() > 16);
        let end = b.state_json()["audio_end"].as_u64().unwrap();
        let none = b.audio(Some(end + 1_000_000));
        assert_eq!(none.len(), 16);
    }
}
