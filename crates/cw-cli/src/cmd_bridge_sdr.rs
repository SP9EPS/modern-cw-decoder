//! The SDR part of `cw-cli bridge --sdr` (M44, T44.12): the page cannot open a USB device or a pipe, so the bridge runs the receiver (the
//! same `cw_sdr` code as the program's mode "Receiver") and gives the page the audio of the dial frequency to poll:
//!
//!   GET  /api/sdr/state            -> {name, rate, link, center_hz, dial_hz, gain_db, agc, overload, peak_dbfs, lost_frames, audio_end, error}
//!   GET  /api/sdr/audio?since=N    -> 16 bytes (u64 first sample, f64 dial of the axis, little endian) and up to 2 s of 8 kHz mono `i16`
//!   GET  /api/sdr/key              -> {key}   (a session key for the settings, as the spots key)
//!   POST /api/sdr/set (X-CW-Sdr)   -> {"dial_hz": N, "gain_db": N, "agc": bool}, each optional
//!
//! A chunk of audio never crosses a change of the axis (the dial moved or the SDR was retuned): its dial is the one the samples are on,
//! and a chunk that straddles a change is tagged `NaN` and the page does not draw it (the rule of the program, threshold U1b). The
//! bridge only receives: nothing here sends to the device but the frequency, the gain and the AGC.

use cw_engine::AudioSource;
use cw_sdr::rx::{SdrAudioSource, SdrHandle, SdrStatus, AUDIO_RATE};
use cw_sdr::spec::open_source;
use cw_sdr::{Command, Receiver, ReceiverConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Seconds of audio kept for the page to catch up on.
const KEEP_S: usize = 8;
/// The most samples one answer carries (2 s).
pub const MAX_CHUNK: usize = 2 * AUDIO_RATE as usize;
/// The pump reads this many samples at a time (64 ms): the unit of the axis tags.
const BLOCK: usize = 512;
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

impl SdrBridge {
    /// Opens `device` (`sim`, `file:`, `helper:`; plain `sim` has keyed tones above the dial) and starts reading its audio.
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
        let up = cw_sdr::rx::CENTER_BELOW_DIAL_HZ;
        let spec = if device == "sim" {
            format!(
                "sim:noise=0.02,seed=7,tone={}/0.30/180/120+{}/0.22/90/110+{}/0.26/300/200",
                up + 700.0,
                up + 1200.0,
                up + 1900.0
            )
        } else {
            device.to_string()
        };
        let center = cw_sdr::rx::center_for(dial_hz);
        let s =
            open_source(&spec, center, rate, gain, realtime, None).map_err(|e| e.to_string())?;
        let settings = s.settings.clone();
        let cfg = ReceiverConfig {
            ring_frames: 1 << 19,
            lossless: s.lossless,
            ..ReceiverConfig::default()
        };
        let rx = Receiver::spawn(s.factory, s.settings, cfg).map_err(|e| e.to_string())?;
        let src = SdrAudioSource::new(rx, dial_hz, true).map_err(|e| e.to_string())?;
        let handle = src.handle();
        let shared = Arc::new(Mutex::new(State {
            blocks: VecDeque::new(),
            end: 0,
            status: None,
            ended: false,
        }));
        let quit = Arc::new(AtomicBool::new(false));
        let (sh, q, h) = (Arc::clone(&shared), Arc::clone(&quit), handle.clone());
        let thread = std::thread::Builder::new()
            .name("bridge-sdr".into())
            .spawn(move || pump(src, h, sh, q))
            .map_err(|e| e.to_string())?;
        Ok(SdrBridge {
            shared,
            handle,
            quit,
            thread: Some(thread),
            // never the device text of the command line (it may hold local paths): the page shows this name
            name: if device == "sim" {
                "Demo".into()
            } else {
                "SDR".into()
            },
            rate: settings.sample_rate,
        })
    }

    /// The state for `GET /api/sdr/state`.
    pub fn state_json(&self) -> serde_json::Value {
        let Ok(st) = self.shared.lock() else {
            return serde_json::json!({"error": "internal"});
        };
        let link = st.status.as_ref().map_or("connecting", |s| match s.link {
            cw_sdr::LinkState::Connecting => "connecting",
            cw_sdr::LinkState::Running => "running",
            cw_sdr::LinkState::NotResponding => "not-responding",
            cw_sdr::LinkState::Reconnecting => "reconnecting",
            cw_sdr::LinkState::Ended => "ended",
        });
        let (center, gain, agc, overload, peak, lost, dial, error) = match &st.status {
            Some(s) => (
                s.settings.center_hz,
                s.settings.gain_db,
                s.settings.agc,
                s.overload,
                s.peak_dbfs,
                s.counters.lost_frames.saturating_add(s.counters.ring_drops),
                self.handle.dial_hz(),
                s.error
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect::<String>(),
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
            "audio_end": st.end,
            "ended": st.ended,
            "error": error,
        })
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
    pub fn apply(&self, r: &SetRequest) {
        if let Some(d) = r.dial_hz {
            self.handle.move_dial(d, self.rate);
        }
        if let Some(g) = r.gain_db {
            self.handle.command(Command::Gain(g));
        }
        if let Some(a) = r.agc {
            self.handle.command(Command::Agc(a));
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

fn pump(
    mut src: SdrAudioSource,
    handle: SdrHandle,
    shared: Arc<Mutex<State>>,
    quit: Arc<AtomicBool>,
) {
    let mut buf = vec![0.0f32; BLOCK];
    let mut total: u64 = 0;
    let mut last = Instant::now() - STATUS_EVERY;
    while !quit.load(Ordering::Relaxed) {
        let n = src.read(&mut buf);
        let now = Instant::now();
        if now.duration_since(last) >= STATUS_EVERY {
            last = now;
            let st = handle.status(now);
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
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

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
                });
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
