#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.6, measurements B1 and B2 of mode "Band" (thresholds in `docs/QUESTIONS.md`, 2026-12-10).
//! `cargo test -p cw-sdr --release --test band_b b1 -- --ignored --nocapture`
//! `SECS=1800 cargo test -p cw-sdr --release --test band_b b2 -- --ignored --nocapture`

use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::trackdec::load_model;
use cw_sdr::band::BandRunner;
use cw_sdr::{
    Command, DeviceError, DeviceFactory, DeviceInfo, Frame, IqDevice, Receiver, ReceiverConfig,
    Settings,
};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::path::Path;
use std::time::{Duration, Instant};

fn scene(rate: u32, n: usize, secs: f64) -> IqScene {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let stations = (0..n)
        .map(|k| IqStation {
            text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
            wpm: 18.0 + (k % 7) as f64 * 3.0,
            offset_hz: -30_000.0 + k as f64 * (60_000.0 / n as f64) + 137.0,
            snr_db: 14.0,
            start_s: 0.2 * (k % 5) as f64,
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect();
    IqScene {
        seed: 7,
        sample_rate: rate,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations,
    }
}

fn model() -> std::sync::Arc<cw_decode::Model> {
    load_model(Path::new("../../models/cw-v1-s-v6")).unwrap()
}

fn rss_mb() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

#[test]
#[ignore]
fn b1() {
    let secs = 20.0;
    for rate in [96_000u32, 192_000, 384_000] {
        let iq = render_iq(&scene(rate, 32, secs));
        let mut band = LiveBand::new(LiveConfig::new(rate, Some(7_010_000.0)), model()).unwrap();
        let mut ev = Vec::new();
        let t0 = Instant::now();
        for b in iq.chunks(4096) {
            band.push(b, &mut ev).unwrap();
        }
        let mid = band.active_tracks();
        band.finish(&mut ev).unwrap();
        let t = t0.elapsed().as_secs_f64();
        let opened = ev
            .iter()
            .filter(|e| matches!(e, LiveEvent::Opened { .. }))
            .count();
        println!("B1 rate {rate}: {:.1} % of a core (whole run incl. finish), {mid} decoded at the end of the input, {opened} opened, found {}", t / secs * 100.0, band.found_tracks());
    }
}

/// A looping scene delivered in real time.
struct LoopDevice {
    frames: Vec<Frame>,
    pos: usize,
    delivered: u64,
    t0: Option<Instant>,
    s: Option<Settings>,
}

impl IqDevice for LoopDevice {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: "loop".into(),
            sample_rates: vec![96_000],
            center_range_hz: (0.0, 3e9),
        }
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        self.s = Some(s.clone());
        self.t0 = Some(Instant::now());
        Ok(s.clone())
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let rate = f64::from(self.s.as_ref().unwrap().sample_rate);
        let n = out.len().min(4096);
        // real time: wait until the frames are due
        let due = Duration::from_secs_f64((self.delivered + n as u64) as f64 / rate);
        let el = self.t0.unwrap().elapsed();
        if due > el {
            std::thread::sleep(due - el);
        }
        for o in out.iter_mut().take(n) {
            *o = self.frames[self.pos];
            self.pos = (self.pos + 1) % self.frames.len();
        }
        self.delivered += n as u64;
        Ok(n)
    }
    fn apply(&mut self, _c: &Command) -> Result<Settings, DeviceError> {
        Ok(self.s.clone().unwrap())
    }
    fn stop(&mut self) {}
}

#[test]
#[ignore]
fn b2() {
    let total_s: f64 = std::env::var("SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(120.0);
    let rate = 96_000u32;
    let frames = render_iq(&scene(rate, 32, 30.0));
    let mut slot = Some(LoopDevice {
        frames,
        pos: 0,
        delivered: 0,
        t0: None,
        s: None,
    });
    let f: DeviceFactory = Box::new(move || {
        slot.take()
            .map(|d| Box::new(d) as Box<dyn IqDevice>)
            .ok_or(DeviceError::Disconnected)
    });
    let s = Settings {
        center_hz: 7_010_000.0,
        sample_rate: rate,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let rx = Receiver::spawn(
        f,
        s,
        ReceiverConfig {
            ring_frames: 1 << 20,
            ..ReceiverConfig::default()
        },
    )
    .unwrap();
    let mut runner =
        BandRunner::new(rx, LiveConfig::new(rate, Some(7_010_000.0)), model()).unwrap();
    let t0 = Instant::now();
    let (mut ev, mut worst, mut busy, mut max_rss, mut tx_lines, mut next_print) =
        (Vec::new(), 0.0f64, 0.0f64, 0.0f64, 0usize, 60.0);
    let mut processed = 0u64;
    while t0.elapsed().as_secs_f64() < total_s {
        let t = Instant::now();
        let n = runner.pump(8192, &mut ev);
        if n == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        busy += t.elapsed().as_secs_f64();
        processed += n as u64;
        tx_lines += ev
            .iter()
            .filter(|e| matches!(e, LiveEvent::Closed { .. }))
            .count();
        ev.clear();
        // backlog: the stream time due now minus the stream time processed
        let backlog = t0.elapsed().as_secs_f64() - processed as f64 / f64::from(rate);
        worst = worst.max(backlog);
        max_rss = max_rss.max(rss_mb());
        if t0.elapsed().as_secs_f64() >= next_print {
            println!("B2 at {:.0} s: backlog now {backlog:.3} s, worst {worst:.3} s, rss {:.0} MB, busy {:.1} %", t0.elapsed().as_secs_f64(), rss_mb(), busy / t0.elapsed().as_secs_f64() * 100.0);
            next_print += 60.0;
        }
    }
    let c = runner.receiver().counters().snapshot();
    println!(
        "B2 {total_s:.0} s at 1x: lost_frames {}, ring_drops {}, overflows {}, worst backlog {worst:.3} s, max rss {max_rss:.0} MB, busy {:.1} % of a core, closed tracks {tx_lines}, decoded now {}",
        c.lost_frames, c.ring_drops, c.overflows, busy / total_s * 100.0, runner.band().active_tracks()
    );
}

#[test]
fn the_parallel_receiver_decodes_a_partial_block_at_end_of_file() {
    use cw_engine::EngineEvent;
    use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};
    use cw_sdr::{spec, LinkState};

    let rate = 96_000;
    let centre = 7_010_000.0;
    let frames = render_iq(&scene(rate, 3, 6.05));
    let dir = cw_testkit::temp_dir().join(format!("cw-band-parallel-tail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("band.wav");
    let header = IqHeader {
        sample_rate: rate,
        format: SampleFormat::F32,
        center_hz: Some(centre),
        start_unix: None,
    };
    let mut writer = IqWriter::create(&path, &header, Default::default()).unwrap();
    writer.write(&frames).unwrap();
    writer.finish().unwrap();
    let run = |workers| {
        let source = spec::open_source(
            &format!("file:{}", path.display()),
            centre,
            rate,
            None,
            false,
            None,
        )
        .unwrap();
        let receiver = Receiver::spawn(
            source.factory,
            source.settings,
            ReceiverConfig {
                lossless: source.lossless,
                ..ReceiverConfig::default()
            },
        )
        .unwrap();
        let cfg = LiveConfig::new(rate, Some(centre));
        let mut band = BandRunner::with_workers(receiver, cfg, Some(model()), workers).unwrap();
        let mut events = Vec::new();
        let cutoff = Instant::now() + Duration::from_secs(30);
        let mut received = 0;
        while received < frames.len() && Instant::now() < cutoff {
            let n = band.pump(4501, &mut events);
            received += n;
            if n == 0 {
                if band.receiver().link_state() == LinkState::Ended {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(received, frames.len(), "{:?}", band.error());
        band.finish(&mut events).unwrap();
        assert!((band.band().time_s() - frames.len() as f64 / f64::from(rate)).abs() < 1e-8);
        let mut text = std::collections::BTreeMap::<u32, Vec<u8>>::new();
        for event in events {
            if let LiveEvent::Engine(track) = event {
                if let EngineEvent::Char { ch, .. } = track.event {
                    text.entry(track.track).or_default().push(ch.token);
                }
            }
        }
        text
    };
    let ordinary = run(0);
    assert!(!ordinary.is_empty());
    assert_eq!(ordinary, run(2));
    std::fs::remove_dir_all(dir).ok();
}
