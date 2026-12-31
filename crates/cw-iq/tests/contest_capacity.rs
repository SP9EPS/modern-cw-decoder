#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Replays the same crowded CW or RTTY scene at several budgets.
//! Run in release mode with `--ignored --nocapture --test-threads=1`.
//! `CW_CAP_IQ_DIR` writes the scene as IQ files and its callsigns there.
//! `CW_CAP_REPLAY_SECONDS` repeats the scene for a memory run and samples RSS on Linux.
//! `CW_CAP_SECOND` = 0 leaves the second opinion out; any other value, or none, has it as in the program (no limit of readings at the
//! same time: they run on the threads of the band's pool). `CW_CAP_START_AT` = the Unix time at which a paced case begins; the scene and the model are ready before.
//! `RESULT`: `cpu` = seconds of processor time of the whole process per second of IQ after the first 10 s (`/proc/self/stat`, Linux only;
//! -1 elsewhere), `second` = texts that a second reading changed or confirmed (`Revision` with `second`).

use cw_core::rng::Rng;
use cw_core::{ita2, token};
use cw_engine::{ContextConfig, EngineEvent, SecondOpinion, DEFAULT_BEAM, DEFAULT_N_BEST};
use cw_iq::bandpool::{BandPool, BandStep};
use cw_iq::live::{Frame, LiveBand, LiveConfig, LiveEvent};
use cw_iq::rttyband::RTTY_ID_BASE;
use cw_iq::trackdec::{load_model, TrackContext, DEFAULT_MODEL_DIR};
use cw_lang::{exchange::ExchangeFormat, profile::ContextProfile};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_sim::textgen::gen_callsign;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn scene(rate: u32, seconds: u32, count: usize, rtty: bool) -> (Vec<Frame>, Vec<IqStation>) {
    let mut random = Rng::from_seed(4436);
    let mut signs = BTreeSet::new();
    let spacing = 0.88 * f64::from(rate) / count as f64;
    let stations: Vec<_> = (0..count)
        .map(|index| {
            let call = loop {
                let call = gen_callsign(&mut random);
                if signs.insert(call.clone()) {
                    break call;
                }
            };
            IqStation {
                text: format!("CQ TEST {call} {call}"),
                offset_hz: (index as f64 - (count - 1) as f64 / 2.0) * spacing,
                snr_db: random.range(9.0, 27.0),
                wpm: random.range(18.0, 36.0).round(),
                start_s: random.range(0.0, 5.0),
                repeat_gap_s: Some(random.range(1.0, 3.0)),
                carrier: false,
            }
        })
        .collect();

    let iq = IqScene {
        seed: 4436,
        sample_rate: rate,
        duration_s: f64::from(seconds),
        noise_dbfs: -56.0,
        stations: if rtty { Vec::new() } else { stations.clone() },
    };
    let mut frames = render_iq(&iq);
    if rtty {
        for station in &stations {
            add_rtty(station, rate, &mut frames);
        }
    }
    (frames, stations)
}

fn add_rtty(station: &IqStation, rate: u32, frames: &mut [Frame]) {
    let fs = f64::from(rate);
    let amplitude = (10_f64.powf((station.snr_db - 56.0) / 10.0) * 2500.0 / fs).sqrt();
    let tones =
        [station.offset_hz - 85.0, station.offset_hz + 85.0].map(|hz| (TAU * hz / fs).sin_cos());
    let codes = ita2::encode_lossy(&token::encode_lossy(&station.text), true);
    let mut runs = vec![(true, 10.0)];
    for code in codes {
        runs.push((false, 1.0));
        runs.extend((0..5).map(|bit| (code & (1 << bit) != 0, 1.0)));
        runs.push((true, 1.5));
    }
    let mut time = station.start_s;
    let (mut i, mut q) = (amplitude, 0.0);
    while time * fs < frames.len() as f64 {
        for &(mark, bits) in &runs {
            let from = (time * fs).round() as usize;
            time += bits / 45.45;
            let to = ((time * fs).round() as usize).min(frames.len());
            if from >= to {
                break;
            }
            let (sin, cos) = tones[usize::from(mark)];
            for frame in &mut frames[from..to] {
                frame.0 += i as f32;
                frame.1 += q as f32;
                (i, q) = (i * cos - q * sin, i * sin + q * cos);
            }
        }
        time += station.repeat_gap_s.unwrap_or_default();
    }
}

fn context(root: &Path, second: bool) -> ContextConfig {
    ContextConfig {
        lm_path: root.join("models/lm-v1.json"),
        scp_path: Some(root.join("databases/MASTER.SCP")),
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::Contest {
            exchange: ExchangeFormat::RstZone,
        },
        cty_path: Some(root.join("databases/cty.dat")),
        active_path: None,
        length_bonus: 0.0,
        beam: DEFAULT_BEAM,
        n_best: DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: second.then(|| SecondOpinion {
            lm_path: root.join("models/lm-v1.json"),
            at_once: 0,
            talk: false,
            in_parts: false,
            later_sound: false,
            one_station: false,
            foreign: None,
        }),
    }
}

/// Processor time of the process so far, seconds (Linux; the clock of `/proc` counts 100 per second).
fn cpu_s() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // the fields after the name of the program, which may hold spaces
    let rest = stat.rsplit_once(')')?.1;
    let mut fields = rest.split_whitespace().skip(11);
    let user: f64 = fields.next()?.parse().ok()?;
    let system: f64 = fields.next()?.parse().ok()?;
    Some((user + system) / 100.0)
}

/// Waits until the Unix time `at_s` (nothing for 0).
fn wait_until(at_s: u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    std::thread::sleep(Duration::from_secs(at_s).saturating_sub(now));
}

fn setting(name: &str, default: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn resident_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[test]
#[ignore = "contest workload measurement"]
fn contest_capacity() {
    let rate = setting("CW_CAP_RATE", 96_000);
    let scene_seconds = setting("CW_CAP_SECONDS", 30);
    let replay_seconds = setting("CW_CAP_REPLAY_SECONDS", 0);
    let seconds = replay_seconds.max(scene_seconds);
    let count = setting("CW_CAP_STATIONS", 160) as usize;
    let emission = std::env::var("CW_CAP_MODE").unwrap_or_else(|_| "rtty".into());
    let rtty = emission == "rtty";
    let paced = setting("CW_CAP_PACED", 0) != 0;
    let second = setting("CW_CAP_SECOND", 1) != 0;
    let start_at = std::env::var("CW_CAP_START_AT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0_u64);
    let cases = std::env::var("CW_CAP_CASES").unwrap_or_else(|_| "32:0,64:0,128:1,256:1".into());
    let (frames, stations) = scene(rate, scene_seconds, count, rtty);
    if let Some(dir) = std::env::var_os("CW_CAP_IQ_DIR") {
        use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        // the callsigns of the scene, the list for `cw-sdr`'s test `band_p9`
        let calls: String = stations
            .iter()
            .filter_map(|s| s.text.split_whitespace().nth(2))
            .flat_map(|call| [call, "\n"])
            .collect();
        std::fs::write(dir.join(format!("{emission}-calls.txt")), calls).unwrap();
        for center in [7_030_000, 14_100_000, 21_100_000] {
            let path = dir.join(format!("{emission}-{center}.wav"));
            let hdr = IqHeader {
                sample_rate: rate,
                format: SampleFormat::F32,
                center_hz: Some(f64::from(center)),
                start_unix: None,
            };
            let mut writer = IqWriter::create(&path, &hdr, BTreeMap::new()).unwrap();
            writer.write(&frames).unwrap();
            writer.finish().unwrap();
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let model = (!rtty).then(|| load_model(&root.join(DEFAULT_MODEL_DIR)).unwrap());
    println!(
        "SCENE mode={emission} sample_rate={rate} seconds={seconds} scene_seconds={scene_seconds} stations={count} paced={paced}"
    );
    for case in cases.split(',') {
        let (limit, workers) = case.split_once(':').unwrap();
        let limit: usize = limit.parse().unwrap();
        let workers: usize = workers.parse().unwrap();
        let mut cfg = LiveConfig::new(rate, Some(14_100_000.0));
        cfg.max_tracks = limit;
        cfg.hits_kept = Some(cw_iq::live::CONTINUOUS_HITS_KEPT);
        cfg.rtty_only = rtty;
        if !rtty {
            cfg.context = Some(Arc::new(
                TrackContext::load(context(&root, second)).unwrap(),
            ));
        }
        cfg.row_hz = 10.0;
        cfg.mean_s = cw_lang::cqplace::ROW_S;
        let mut band = match &model {
            Some(model) => LiveBand::new(cfg, model.clone()),
            None => LiveBand::new_rtty(cfg),
        }
        .unwrap();
        let mut pool = BandPool::new(workers);
        let mut events = Vec::new();
        let mut pooled = Vec::new();
        if paced {
            wait_until(start_at);
        }
        let clock = Instant::now();
        let (mut cpu_at_10, mut second_texts) = (None, 0_u64);
        let mut finish_at = 0.0_f64;
        let (mut start_lag, mut steady_lag, mut steady_work) = (0.0_f64, 0.0_f64, 0.0_f64);
        let (mut peak_decoders, mut peak_tracks) = (0, 0);
        let mut opened = BTreeMap::new();
        let mut text = BTreeMap::<u32, String>::new();
        let mut rss_peaks = [0; 2];
        let mut sample = |event: LiveEvent| match event {
            LiveEvent::Engine(t)
                if matches!(t.event, EngineEvent::Revision { second: true, .. }) =>
            {
                second_texts += 1;
            }
            LiveEvent::Opened { track, bb_hz, .. } => {
                assert_eq!(track >= RTTY_ID_BASE, rtty);
                if replay_seconds == 0 {
                    opened.insert(track, bb_hz);
                }
            }
            LiveEvent::Engine(track) if replay_seconds == 0 => {
                if let EngineEvent::Char { ch, .. } = track.event {
                    text.entry(track.track)
                        .or_default()
                        .push_str(token::token_str(ch.token).unwrap_or(""));
                }
            }
            _ => {}
        };
        for (index, block) in frames
            .chunks_exact(rate as usize / 10)
            .cycle()
            .take(seconds as usize * 10)
            .enumerate()
        {
            let arrives = (index + 1) as f64 / 10.0;
            if paced {
                std::thread::sleep(
                    Duration::from_secs_f64(arrives).saturating_sub(clock.elapsed()),
                );
            }
            if index == 100 {
                cpu_at_10 = cpu_s();
            }
            let begin = Instant::now();
            // the one way of the program (`BandRunner`), also with no worker
            pool.step(
                vec![BandStep {
                    band: &mut band,
                    frames: block,
                    max_tracks: limit,
                }],
                &mut pooled,
            )
            .unwrap();
            drop(band.take_rows());
            drop(band.take_means());
            let work = begin.elapsed().as_secs_f64();
            finish_at = if paced {
                clock.elapsed().as_secs_f64()
            } else {
                finish_at.max(arrives) + work
            };
            let lag = finish_at - arrives;
            if arrives <= 10.0 {
                start_lag = start_lag.max(lag);
            } else {
                steady_lag = steady_lag.max(lag);
                steady_work += work;
            }
            assert!(band.active_tracks() <= limit);
            peak_decoders = peak_decoders.max(band.active_tracks());
            if index % 10 == 9 {
                peak_tracks = peak_tracks.max(band.signals().len());
                if replay_seconds != 0 {
                    let half = usize::from(index >= seconds as usize * 5);
                    let rss = resident_kib().unwrap_or_default();
                    rss_peaks[half] = rss_peaks[half].max(rss);
                    if (index + 1).is_multiple_of(100) {
                        println!(
                            "REPLAY mode={emission} iq_s={} wall_s={:.1} active={} rss_kib={rss}",
                            (index + 1) / 10,
                            clock.elapsed().as_secs_f64(),
                            band.active_tracks(),
                        );
                    }
                }
            }
            events
                .drain(..)
                .chain(pooled.drain(..).map(|(_, e)| e))
                .for_each(&mut sample);
        }
        let cpu = match (cpu_at_10, cpu_s()) {
            (Some(a), Some(b)) => (b - a) / f64::from(seconds.saturating_sub(10).max(1)),
            _ => -1.0,
        };
        band.finish(&mut events).unwrap();
        events.drain(..).for_each(sample);
        let recognized: BTreeSet<_> = text
            .iter()
            .filter_map(|(id, decoded)| {
                let hz = *opened.get(id)?;
                let (index, station) = stations
                    .iter()
                    .enumerate()
                    .find(|(_, s)| (s.offset_hz - hz).abs() <= 65.0)?;
                let call = station.text.split_whitespace().nth(2)?;
                decoded
                    .split_whitespace()
                    .any(|word| word == call)
                    .then_some(index)
            })
            .collect();
        let steady = steady_work / f64::from(seconds.saturating_sub(10).max(1));
        let recognized = if replay_seconds == 0 {
            recognized.len().to_string()
        } else {
            "not_measured".to_owned()
        };
        println!(
            "RESULT mode={emission} limit={limit} workers={workers} tracks={peak_tracks} active={peak_decoders} recognized={recognized} steady={steady:.3} start_lag={start_lag:.3} steady_lag={steady_lag:.3} end_lag={:.3} cpu={cpu:.3} second={second_texts}",
            finish_at - f64::from(seconds)
        );
        if replay_seconds != 0 && rss_peaks[0] != 0 {
            let [first, second] = rss_peaks;
            println!(
                "RSS mode={emission} limit={limit} seconds={seconds} first_kib={first} second_kib={second} growth_pct={:+.2}",
                (second as f64 / first as f64 - 1.0) * 100.0
            );
        }
        assert!(peak_decoders > 0);
    }
}
