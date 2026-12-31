#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.36, threshold P6: the program's way (`BandRunner` over a source in real time) with a budget that is far too large for the machine.
//! `cargo test -p cw-sdr --release --test band_p6 -- --ignored --nocapture`
//! `P6_BUDGET` (512), `P6_SECONDS` (120), `P6_STATIONS` (512), `P6_RTTY` (0), `P6_START_AT` (Unix time, 0 = at once). The second opinion
//! reads as in the program (no limit of its own: on the threads of the band's pool).

mod common;

use common::{wait, CENTER};
use cw_engine::{ContextConfig, SecondOpinion, DEFAULT_BEAM, DEFAULT_N_BEST};
use cw_iq::live::{CloseReason, LiveConfig, LiveEvent};
use cw_iq::trackdec::{load_model, TrackContext};
use cw_lang::{exchange::ExchangeFormat, profile::ContextProfile};
use cw_sdr::band::BandRunner;
use cw_sdr::{
    Command, DeviceError, DeviceFactory, DeviceInfo, Frame, IqDevice, LinkState, Receiver,
    ReceiverConfig, Settings,
};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 96_000;

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A looping scene delivered in real time.
struct Paced {
    frames: Arc<Vec<Frame>>,
    delivered: usize,
    t0: Option<Instant>,
    settings: Settings,
}

impl IqDevice for Paced {
    fn describe(&self) -> DeviceInfo {
        DeviceInfo {
            name: "paced".into(),
            sample_rates: vec![RATE],
            center_range_hz: (0.0, 3e9),
        }
    }
    fn start(&mut self, s: &Settings) -> Result<Settings, DeviceError> {
        self.settings = s.clone();
        self.t0 = Some(Instant::now());
        Ok(s.clone())
    }
    fn read(&mut self, out: &mut [Frame]) -> Result<usize, DeviceError> {
        let n = out.len().min(4096);
        let due = Duration::from_secs_f64((self.delivered + n) as f64 / f64::from(RATE));
        let elapsed = self.t0.map_or(Duration::ZERO, |t| t.elapsed());
        std::thread::sleep(due.saturating_sub(elapsed));
        for (k, o) in out.iter_mut().take(n).enumerate() {
            *o = self.frames[(self.delivered + k) % self.frames.len()];
        }
        self.delivered += n;
        Ok(n)
    }
    fn apply(&mut self, _c: &Command) -> Result<Settings, DeviceError> {
        Ok(self.settings.clone())
    }
    fn stop(&mut self) {}
}

fn scene(stations: usize) -> Vec<Frame> {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let spacing = 0.88 * f64::from(RATE) / stations as f64;
    let stations = (0..stations)
        .map(|k| IqStation {
            text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
            wpm: 18.0 + (k % 7) as f64 * 3.0,
            offset_hz: (k as f64 - (stations - 1) as f64 / 2.0) * spacing,
            snr_db: 12.0 + (k % 5) as f64 * 3.0,
            start_s: 0.2 * (k % 25) as f64,
            repeat_gap_s: Some(1.0 + (k % 3) as f64),
            carrier: false,
        })
        .collect();
    render_iq(&IqScene {
        seed: 4436,
        sample_rate: RATE,
        duration_s: 40.0,
        noise_dbfs: -56.0,
        stations,
    })
}

#[test]
#[ignore = "measurement in real time"]
fn p6() {
    let budget = setting("P6_BUDGET", 512) as usize;
    let seconds = setting("P6_SECONDS", 120) as f64;
    let stations = setting("P6_STATIONS", 512) as usize;
    let rtty = setting("P6_RTTY", 0) != 0;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let cores = cw_iq::capacity::local_cores();
    let workers = cw_iq::capacity::band_workers(cores);
    let frames = Arc::new(scene(stations));
    let mut cfg = LiveConfig::new(RATE, Some(CENTER));
    cfg.max_tracks = budget;
    cfg.hits_kept = Some(cw_iq::live::CONTINUOUS_HITS_KEPT);
    cfg.rtty_only = rtty;
    let model = (!rtty).then(|| {
        let context = ContextConfig {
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
            second: Some(SecondOpinion {
                lm_path: root.join("models/lm-v1.json"),
                at_once: 0,
                talk: false,
                in_parts: false,
                later_sound: false,
                one_station: false,
                foreign: None,
            }),
        };
        cfg.context = Some(Arc::new(TrackContext::load(context).unwrap()));
        load_model(&root.join("models/cw-v1-s-v7")).unwrap()
    });
    wait(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(true, |d| d.as_secs() >= setting("P6_START_AT", 0))
    });
    let settings = Settings {
        center_hz: CENTER,
        sample_rate: RATE,
        gain_db: None,
        agc: false,
        antenna: None,
    };
    let device_settings = settings.clone();
    let factory: DeviceFactory = Box::new(move || {
        Ok(Box::new(Paced {
            frames: frames.clone(),
            delivered: 0,
            t0: None,
            settings: device_settings.clone(),
        }) as Box<dyn IqDevice>)
    });
    let receiver_cfg = ReceiverConfig {
        ring_frames: (4 * RATE as usize).next_power_of_two().max(1 << 19),
        ..ReceiverConfig::default()
    };
    let rx = Receiver::spawn(factory, settings, receiver_cfg).unwrap();
    let mut r = BandRunner::with_workers(rx, cfg, model, workers).unwrap();
    println!(
        "P6 threads={threads} cores={cores} workers={workers} budget={budget} stations={stations} rtty={rtty} seconds={seconds}"
    );
    let t0 = Instant::now();
    let mut events = Vec::new();
    let (mut last_budget, mut last_change) = (budget, 0.0_f64);
    let (mut last_print, mut lags) = (0.0_f64, Vec::new());
    let (mut shed, mut lost_log) = (0_u64, Vec::new());
    let mut lost_before = 0;
    while t0.elapsed().as_secs_f64() < seconds && r.receiver().link_state() != LinkState::Ended {
        let n = r.pump(32_768, &mut events);
        let now = t0.elapsed().as_secs_f64();
        r.regulate(now);
        let lag = r.receiver().waiting_frames() as f64 / f64::from(RATE);
        lags.push((now, lag));
        shed += events
            .drain(..)
            .filter(|e| {
                matches!(
                    e,
                    LiveEvent::Closed {
                        reason: CloseReason::Shed,
                        ..
                    }
                )
            })
            .count() as u64;
        let c = r.receiver().counters().snapshot();
        let lost = c.lost_frames + c.ring_drops;
        if lost != lost_before {
            lost_before = lost;
            lost_log.push((now, lost));
        }
        if r.budget() != last_budget {
            println!(
                "BUDGET t={now:.1} {last_budget} -> {} lag={lag:.2}",
                r.budget()
            );
            (last_budget, last_change) = (r.budget(), now);
        }
        if now - last_print >= 10.0 {
            last_print = now;
            println!(
                "AT t={now:.0} budget={} active={} lag={lag:.2} lost={lost}",
                r.budget(),
                r.band().active_tracks()
            );
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let max_lag = |from: f64| {
        lags.iter()
            .filter(|(t, _)| *t >= from)
            .fold(0.0_f64, |m, (_, l)| m.max(*l))
    };
    let lost_to = |until: f64| {
        lost_log
            .iter()
            .take_while(|(t, _)| *t <= until)
            .last()
            .map_or(0, |(_, l)| *l)
    };
    let total = lost_before;
    println!(
        "RESULT last_change_s={last_change:.1} final_budget={} max_lag_all={:.2} max_lag_after_last_change={:.2} max_lag_after_60={:.2} lost_until_last_change={} lost_after={} shed={shed}",
        r.budget(),
        max_lag(0.0),
        max_lag(last_change + 5.0),
        max_lag(60.0),
        lost_to(last_change),
        total - lost_to(last_change),
    );
}
