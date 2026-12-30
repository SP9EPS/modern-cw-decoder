#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! S8 (R3): does the events channel of the worker thread grow when nobody receives?
//!
//! The channel is `std::sync::mpsc::channel()` (unbounded). The GUI receives only inside
//! `CwApp::ui`, which eframe 0.37 does not call while the window is minimized or fully occluded
//! (security review item S8). This test runs a real [`Worker`] over a busy synthetic band with the
//! receiver held and never read, as a minimized window does, and counts what piles up. Run with
//! `cargo test -p cw-engine --test event_growth -- --nocapture` for the numbers.

use cw_engine::{AudioSource, ChannelInfo, DecoderKind, EngineConfig, EngineEvent, Mode, Worker};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::collections::BTreeMap;
use std::mem::size_of;
use std::time::{Duration, Instant};

const RATE: usize = 8000;

fn station(seed: u64, freq: f64, wpm: f64, text: &str) -> Vec<f32> {
    let sc = Scenario {
        seed,
        lead_in_s: 0.5,
        lead_out_s: 0.5,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 18.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc).0
}

/// Six stations sending without a break for `secs` seconds (a busy contest band).
fn busy_band(secs: usize) -> Vec<f32> {
    let n = secs * RATE;
    let mut mix = vec![0.0f32; n];
    for (i, (freq, wpm)) in [
        (500.0, 22.0),
        (640.0, 28.0),
        (780.0, 25.0),
        (910.0, 30.0),
        (1100.0, 20.0),
        (1250.0, 26.0),
    ]
    .into_iter()
    .enumerate()
    {
        let one = "CQ TEST DE SP9ABC SP9ABC K TU 5NN 14 ".repeat(8);
        let mut clip = Vec::new();
        while clip.len() < n {
            clip.extend(station(1 + i as u64, freq, wpm, &one));
        }
        for (m, c) in mix.iter_mut().zip(&clip) {
            *m += c / 6.0;
        }
    }
    mix
}

struct Source {
    data: Vec<f32>,
    pos: usize,
}

impl AudioSource for Source {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let n = buf.len().min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        n
    }
    fn is_finished(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

fn name(e: &EngineEvent) -> &'static str {
    match e {
        EngineEvent::Spectrum { .. } => "Spectrum",
        EngineEvent::ChannelOpened { .. } => "ChannelOpened",
        EngineEvent::WordCut { .. } => "WordCut",
        EngineEvent::ChannelClosed { .. } => "ChannelClosed",
        EngineEvent::Features { .. } => "Features",
        EngineEvent::Status { .. } => "Status",
        EngineEvent::RecordingStarted { .. } => "RecordingStarted",
        EngineEvent::RecordingStopped => "RecordingStopped",
        EngineEvent::Error(_) => "Error",
        EngineEvent::DecoderStopped(_) => "DecoderStopped",
        EngineEvent::Revision { .. } => "Revision",
        EngineEvent::Settled { .. } => "Settled",
        EngineEvent::FinalText { .. } => "FinalText",
        EngineEvent::ZoneWarnings { .. } => "ZoneWarnings",
        EngineEvent::CallCandidate(_) => "CallCandidate",
        EngineEvent::Char { .. } => "Char",
        EngineEvent::KeyRun { .. } => "KeyRun",
        EngineEvent::KeyDown { .. } => "KeyDown",
        EngineEvent::PileupWord(_) => "PileupWord",
        EngineEvent::PileupReset => "PileupReset",
        EngineEvent::DialTurned { .. } => "DialTurned",
    }
}

/// Bytes a queued event occupies: the slot of the queue plus what it owns on the heap.
fn bytes(e: &EngineEvent) -> usize {
    let heap = match e {
        EngineEvent::Spectrum { power, sound, .. } => {
            (power.capacity() + sound.capacity()) * size_of::<f32>()
        }
        EngineEvent::Status { channels, .. } => channels.capacity() * size_of::<ChannelInfo>(),
        EngineEvent::Error(s) | EngineEvent::DecoderStopped(s) => s.capacity(),
        EngineEvent::Revision {
            raw,
            ctx,
            alternatives,
            raw_tokens,
            ctx_tokens,
            ..
        } => {
            raw.capacity()
                + ctx.capacity()
                + alternatives.iter().map(String::capacity).sum::<usize>()
                + raw_tokens.capacity()
                + ctx_tokens.capacity()
        }
        EngineEvent::PileupWord(w) => w.word.text.capacity() + w.word.masked.capacity(),
        _ => 0,
    };
    size_of::<EngineEvent>() + heap
}

/// Runs a worker over `audio` with nobody receiving; returns the events once it has finished.
fn unread_run(audio: Vec<f32>) -> Vec<EngineEvent> {
    let cfg = EngineConfig {
        rtty: None,
        sample_rate: RATE as u32,
        mode: Mode::Multi { max_channels: 8 },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: true, // as the window does (`Settings::to_engine_config`)
        capture_features: false,
        context: None,
    };
    let (worker, rx) = Worker::spawn(
        cfg,
        Box::new(Source {
            data: audio,
            pos: 0,
        }),
    )
    .unwrap();
    let t0 = Instant::now();
    while !worker.is_finished() {
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "worker did not finish"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // the worker ended on its own with every event still queued: nothing was dropped or blocked
    let events: Vec<EngineEvent> = rx.try_iter().collect();
    worker.stop();
    events
}

fn tally(events: &[EngineEvent]) -> (BTreeMap<&'static str, (usize, usize)>, usize) {
    let mut by: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    for e in events {
        let s = by.entry(name(e)).or_default();
        s.0 += 1;
        s.1 += bytes(e);
    }
    let total = by.values().map(|v| v.1).sum();
    (by, total)
}

#[test]
fn an_unread_events_channel_grows_linearly_with_the_stream() {
    let (short, long) = (60, 120);
    let a = unread_run(busy_band(short));
    let b = unread_run(busy_band(long));
    let (ta, bytes_a) = tally(&a);
    let (tb, bytes_b) = tally(&b);
    for (label, t, secs, total) in [("60 s", &ta, short, bytes_a), ("120 s", &tb, long, bytes_b)] {
        eprintln!("--- {label} of a busy band, nobody receives ---");
        for (k, (n, by)) in t {
            eprintln!(
                "{k:>14}: {n:>7} events {:>9.1}/s  {:>6.0} B/event  {:>8.1} KiB/s",
                *n as f64 / secs as f64,
                *by as f64 / *n as f64,
                *by as f64 / secs as f64 / 1024.0
            );
        }
        let n: usize = t.values().map(|v| v.0).sum();
        eprintln!(
            "{:>14}: {n:>7} events {:>9.1}/s  {:>6.0} B/event  {:>8.1} KiB/s = {:.0} MiB per hour",
            "all",
            n as f64 / secs as f64,
            total as f64 / n as f64,
            total as f64 / secs as f64 / 1024.0,
            total as f64 / secs as f64 * 3600.0 / (1024.0 * 1024.0)
        );
    }
    // everything is still there, and twice the stream is about twice the memory
    assert!(ta.contains_key("Spectrum") && ta.contains_key("Status") && ta.contains_key("Char"));
    let ratio = bytes_b as f64 / bytes_a as f64;
    assert!(
        (1.7..2.3).contains(&ratio),
        "growth is not linear: x{ratio:.2}"
    );
    assert!(a.len() > 1000, "{}", a.len());
}
