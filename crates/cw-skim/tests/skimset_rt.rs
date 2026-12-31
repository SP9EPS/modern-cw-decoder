#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC1.2: cost, delay and memory of `SkimSet` with nine bands (thresholds K1, O1, P1 in `docs/QUESTIONS.md`, written before
//! the code). The bands have the sample rates and centres of `tools/recorder/radiod@cwrec.conf`; the stations are synthetic,
//! more of them than the 226 decoders. Measurements (ignored), one at a time:
//!   cargo test -p cw-skim --release --test skimset_rt -- --ignored --nocapture --test-threads=1
//! `SKIM_SECS` (seconds of the scene, default 60), `SKIM_LONG_SECS` (P1, default 3600) and `SKIM_WORKERS` (default 2) change a
//! run. CPU and memory are read from `/proc/self`, so Linux only.

use cw_iq::live::{Frame, LiveEvent};
use cw_iq::trackdec::load_model;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_skim::{BandConfig, SetEvent, SkimSet, SkimSetConfig, MAX_TRACKS};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Name, centre (Hz), rate and half width (Hz) of the channel of `radiod@cwrec.conf`.
const BANDS: [(&str, f64, u32, f64); 9] = [
    ("160", 1_825_000.0, 36_000, 15_300.0),
    ("80", 3_530_000.0, 72_000, 30_600.0),
    ("40", 7_020_000.0, 48_000, 20_400.0),
    ("30", 10_115_000.0, 36_000, 15_300.0),
    ("20", 14_030_000.0, 72_000, 30_600.0),
    ("17", 18_081_500.0, 32_000, 13_600.0),
    ("15", 21_030_000.0, 72_000, 30_600.0),
    ("12", 24_902_500.0, 32_000, 13_600.0),
    ("10", 28_030_000.0, 72_000, 30_600.0),
];
/// Stations per band: spread as on a busy day (320 in all).
const SPREAD: [usize; 9] = [30, 45, 40, 25, 50, 20, 45, 20, 45];
/// A contest on 20 m (324 in all).
const CONTEST: [usize; 9] = [8, 8, 8, 8, 260, 8, 8, 8, 8];
/// Noise power per complex sample, dB relative to full scale.
const NOISE_DBFS: f64 = -40.0;

fn env(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// `n` stations of a band: spread over 0.9 of its width, SNR from 8 to 26 dB, speeds from 18 to 36 wpm, all repeating.
fn stations(n: usize, half: f64) -> Vec<IqStation> {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    (0..n)
        .map(|i| IqStation {
            text: format!("CQ TEST {0} {0}", calls[i % 8]),
            wpm: 18.0 + (i % 7) as f64 * 3.0,
            offset_hz: -0.9 * half + (i as f64 + 0.5) * 1.8 * half / n as f64,
            snr_db: 8.0 + 18.0 * ((i * 37) % n) as f64 / n as f64,
            start_s: 0.2 * (i % 5) as f64,
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect()
}

/// The scene of all bands, `secs` long.
fn scene(counts: &[usize; 9], secs: f64) -> Vec<Vec<Frame>> {
    std::thread::scope(|s| {
        let made: Vec<_> = BANDS
            .iter()
            .zip(counts)
            .enumerate()
            .map(|(k, (b, &n))| {
                s.spawn(move || {
                    render_iq(&IqScene {
                        seed: 100 + k as u64,
                        sample_rate: b.2,
                        duration_s: secs,
                        noise_dbfs: NOISE_DBFS,
                        stations: stations(n, b.3),
                    })
                })
            })
            .collect();
        made.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

fn skim_set() -> SkimSet {
    let bands = BANDS
        .iter()
        .map(|b| BandConfig::new(b.0, b.1, b.2))
        .collect();
    let mut cfg = SkimSetConfig::new(bands);
    cfg.workers = env("SKIM_WORKERS", 2);
    assert_eq!(cfg.max_tracks, MAX_TRACKS);
    let model = load_model(Path::new("../../models/cw-v1-s-v7")).unwrap();
    SkimSet::new(cfg, model).unwrap()
}

/// CPU seconds of this process so far (`/proc/self/stat`, 10 ms ticks).
fn cpu_s() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let rest = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}

fn rss_mb(field: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

fn scene_mb(x: &[Vec<Frame>]) -> f64 {
    x.iter()
        .map(|v| std::mem::size_of_val(&v[..]))
        .sum::<usize>() as f64
        / 1024.0
        / 1024.0
}

fn count(events: &[SetEvent], f: impl Fn(&LiveEvent) -> bool) -> usize {
    events.iter().filter(|e| f(&e.event)).count()
}

/// K1 and O1: the scene arrives in real time, block by block, and `step_live` is called as a receiver would do it.
fn real_time(tag: &str, counts: &[usize; 9]) {
    let secs = env("SKIM_SECS", 60);
    let x = scene(counts, secs as f64);
    let rates = BANDS.map(|band| band.2);
    measure(tag, secs, &x, &rates, skim_set);
}

fn measure(
    tag: &str,
    secs: usize,
    x: &[Vec<Frame>],
    rates: &[u32],
    make_set: impl FnOnce() -> SkimSet,
) {
    let blocks = secs * 10;
    let before = rss_mb("VmRSS:") - scene_mb(x);
    let mut set = make_set();
    let mut events = Vec::new();
    let mut sent = 0usize;
    let mut done = vec![0usize; x.len()];
    let mut late: Vec<(f64, f64)> = Vec::with_capacity(x.len() * blocks);
    let mut decoders: Vec<(f64, usize)> = Vec::new();
    let mut lowest_budget = set.status().budget;
    let (cpu0, start) = (cpu_s(), Instant::now());
    while done.iter().any(|&d| d < blocks) {
        let now = start.elapsed().as_secs_f64();
        while sent < blocks && (sent + 1) as f64 * 0.1 <= now {
            for (k, v) in x.iter().enumerate() {
                let n = rates[k] as usize / 10;
                set.push(k, &v[sent * n..(sent + 1) * n]).unwrap();
            }
            sent += 1;
        }
        if !set.step_live(now, &mut events).unwrap() {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let at = start.elapsed().as_secs_f64();
        let status = set.status();
        lowest_budget = lowest_budget.min(status.budget);
        let used = status.bands.iter().map(|b| b.decoded).sum();
        assert!(used <= status.budget);
        decoders.push((at, used));
        for (k, b) in status.bands.iter().enumerate() {
            let now_done = sent - (b.queued_s * 10.0).round() as usize;
            for i in done[k]..now_done {
                let came = (i + 1) as f64 * 0.1;
                late.push((came, at - came));
            }
            done[k] = now_done;
        }
    }
    let wall = start.elapsed().as_secs_f64();
    let cpu = cpu_s() - cpu0;
    let worst = |from: f64| {
        late.iter()
            .filter(|l| l.0 >= from)
            .map(|l| l.1)
            .fold(0.0, f64::max)
    };
    let mean = |from: f64| {
        let v: Vec<usize> = decoders
            .iter()
            .filter(|d| d.0 >= from)
            .map(|d| d.1)
            .collect();
        v.iter().sum::<usize>() as f64 / v.len().max(1) as f64
    };
    let status = set.status();
    println!(
        "SKIM {tag}: {secs} s of band in {wall:.1} s; CPU {cpu:.1} s = {:.2} cores per second of band; worst delay from 20 s {:.3} s (all {:.3} s); decoders on average {:.1} (from 20 s {:.1}), at the end {}; found {}; lowest budget {lowest_budget}; opened {}, closed {}, skipped {}; memory without scene {:.0} MB (process before the set {:.0} MB)",
        cpu / secs as f64,
        worst(20.0),
        worst(0.0),
        mean(0.0),
        mean(20.0),
        status.bands.iter().map(|b| b.decoded).sum::<usize>(),
        status.bands.iter().map(|b| b.found).sum::<usize>(),
        count(&events, |e| matches!(e, LiveEvent::Opened { .. })),
        count(&events, |e| matches!(e, LiveEvent::Closed { .. })),
        count(&events, |e| matches!(e, LiveEvent::Skipped { .. })),
        rss_mb("VmRSS:") - scene_mb(x),
        before,
    );
}

#[test]
#[ignore = "measurement"]
fn k1_o1_stations_spread_over_nine_bands() {
    real_time("spread", &SPREAD);
}

#[test]
#[ignore = "measurement"]
fn k1_o1_a_contest_on_one_band() {
    real_time("contest", &CONTEST);
}

/// Uses the three recordings written by the exclusive RTTY capacity benchmark.
#[test]
#[ignore = "measurement; set SKIM_RTTY_IQ_DIR to the three-band fixture directory"]
fn rtty_contest_on_three_bands() {
    use cw_iq::iqfile::IqReader;
    use cw_skim::SkimFile;
    use std::fmt::Write as _;

    let dir = std::env::var("SKIM_RTTY_IQ_DIR").unwrap();
    let secs = env("SKIM_SECS", 27);
    let mut file = String::from("mode = \"rtty\"\nmax_tracks = 1536\n");
    let mut rates = Vec::new();
    let mut samples = Vec::new();
    for center in [7_030_000, 14_100_000, 21_100_000] {
        let path = Path::new(&dir).join(format!("rtty-{center}.wav"));
        let mut reader = IqReader::open(&path).unwrap();
        let rate = reader.meta().sample_rate;
        let mut frames = Vec::new();
        let wanted = secs * rate as usize;
        assert_eq!(reader.read(&mut frames, wanted).unwrap(), wanted);
        samples.push(frames);
        rates.push(rate);
        writeln!(
            file,
            "\n[[band]]\nname = \"b{center}\"\ncenter_hz = {center}\nsample_rate = {rate}"
        )
        .unwrap();
    }
    let cfg = SkimFile::parse(&file).unwrap().set_config();
    assert!(cfg.rtty);
    measure("rtty", secs, &samples, &rates, move || {
        SkimSet::new_rtty(cfg).unwrap()
    });
}

/// P1: an hour of band time, the scene of 60 s again and again, as fast as the machine can.
#[test]
#[ignore = "measurement"]
fn p1_memory_over_an_hour() {
    let secs = env("SKIM_SECS", 60);
    let total = env("SKIM_LONG_SECS", 3600);
    let x = scene(&SPREAD, secs as f64);
    let scene = scene_mb(&x);
    let mut set = skim_set();
    // the memory is watched from a thread of its own, so a peak inside a step counts too
    let band_ds = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let watch = {
        let (band_ds, stop) = (band_ds.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut samples: Vec<(u64, f64)> = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                samples.push((band_ds.load(Ordering::Relaxed), rss_mb("VmRSS:")));
                std::thread::sleep(Duration::from_millis(100));
            }
            samples
        })
    };
    let (mut events, mut opened) = (Vec::new(), 0usize);
    let (mut sum, mut steps) = (0usize, 0usize);
    let (cpu0, start) = (cpu_s(), Instant::now());
    let per_scene = secs * 10;
    for i in 0..total * 10 {
        let at = i % per_scene;
        for (k, v) in x.iter().enumerate() {
            let n = BANDS[k].2 as usize / 10;
            set.push(k, &v[at * n..(at + 1) * n]).unwrap();
        }
        while set.step(&mut events).unwrap() {}
        band_ds.store(i as u64 + 1, Ordering::Relaxed);
        opened += count(&events, |e| matches!(e, LiveEvent::Opened { .. }));
        events.clear();
        if i % 100 == 99 {
            let s = set.status();
            sum += s.bands.iter().map(|b| b.decoded).sum::<usize>();
            steps += 1;
            if i % 3000 == 2999 {
                println!(
                    "SKIM p1 {} s of band, {:.0} s of wall: RSS {:.0} MB (without scene {:.0}), decoders {}",
                    (i + 1) / 10,
                    start.elapsed().as_secs_f64(),
                    rss_mb("VmRSS:"),
                    rss_mb("VmRSS:") - scene,
                    s.bands.iter().map(|b| b.decoded).sum::<usize>(),
                );
            }
        }
    }
    let (wall, cpu) = (start.elapsed().as_secs_f64(), cpu_s() - cpu0);
    stop.store(true, Ordering::Relaxed);
    let samples = watch.join().unwrap();
    let half = total as u64 * 5;
    let most = |second: bool| {
        samples
            .iter()
            .filter(|s| (s.0 >= half) == second)
            .map(|s| s.1 - scene)
            .fold(0.0, f64::max)
    };
    let (first, second) = (most(false), most(true));
    println!(
        "SKIM p1: {total} s of band in {wall:.0} s, CPU {cpu:.0} s = {:.2} cores per second of band; decoders on average {:.1}; opened {opened}; scene {scene:.0} MB; most without scene: first half {first:.0} MB, second half {second:.0} MB ({:+.1} %)",
        cpu / total as f64,
        sum as f64 / steps.max(1) as f64,
        100.0 * (second / first - 1.0),
    );
}
