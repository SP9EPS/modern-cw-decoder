#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The speed that the screens show against the true one (T67.33f). Two stations answer each other on one frequency with different speeds;
//! one JSON line per clip holds what was keyed and what the engine showed four times a second.
//!
//! `cargo run --release -p cw-engine --example shown_speed -- <first clip> <clips per cell> <threads> <none|second> [part of the cell's name]`
//! from the root of the repository; `docs/results/t6733f/score.py` makes the tables of it.
//!
//! The seed of a clip comes from [`SEED`], the numbers of its cell and its own number, so other clips are other sound.

use cw_core::rng::{mix, Rng};
use cw_engine::{
    rolling_context, ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig, EngineEvent,
    Mode, SecondOpinion,
};
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::FistKind;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::textgen::gen_text_for_duration;
use cw_sim::tx::TxParams;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const SEED: u64 = 20_261_227_336;
const WPMS: [f64; 7] = [8.0, 12.0, 18.0, 22.0, 28.0, 36.0, 45.0];
const SNRS: [f64; 7] = [-10.0, -8.0, -6.0, -3.0, 0.0, 5.0, 10.0];
const KEYS: [FistKind; 3] = [FistKind::Machine, FistKind::Bug, FistKind::Straight];
const CONDS: [&str; 3] = ["one", "neighbour", "fading"];
/// CQ, a caller, reports, endings, fills, conversation, no groups, callsigns.
const TEXTS: [f64; 8] = [1.0, 1.0, 2.0, 1.0, 0.5, 4.0, 0.0, 1.0];
/// Samples of the sound given to the engine at a time (0.05 s), and how many of these make one line of the record.
const BLOCK: usize = 400;
const EVERY: usize = 5;

struct Cell {
    key: usize,
    wpm: usize,
    snr: usize,
    cond: usize,
}

impl Cell {
    fn name(&self) -> String {
        format!(
            "{:?}-{}wpm{:+}-{}",
            KEYS[self.key], WPMS[self.wpm], SNRS[self.snr], CONDS[self.cond]
        )
    }
}

/// One side of the clip: three seconds of noise, 15 to 25 s of keying.
fn side(cell: &Cell, seed: u64, wpm: f64, tone: f64) -> Scenario {
    let mut rng = Rng::from_seed(seed).fork(6733);
    let mut text = |wpm: f64| gen_text_for_duration(&TEXTS, wpm, 15.0, 25.0, &mut rng);
    let own = text(wpm);
    let beside = text(24.0);
    let fist = sample_fist(KEYS[cell.key], wpm, &mut rng);
    let other = sample_fist(FistKind::Machine, rng.range(18.0, 32.0), &mut rng);
    let away = rng.range(90.0, 180.0) * if rng.bool(0.5) { 1.0 } else { -1.0 };
    let doppler_hz = rng.range(0.1, 0.4);
    let station = |text: String, fist, hz, fading| Station {
        text,
        fist,
        tx: TxParams::clean(hz),
        fading,
    };
    Scenario {
        seed,
        lead_in_s: 3.0,
        lead_out_s: 0.0,
        min_content_s: 0.0,
        primary: station(
            own.text,
            fist,
            tone,
            if cell.cond == 2 {
                Fading::Rician {
                    k_db: 3.0,
                    doppler_hz,
                }
            } else {
                Fading::None
            },
        ),
        callsigns: Vec::new(),
        snr_db: SNRS[cell.snr],
        qrm: if cell.cond == 1 {
            vec![QrmStation {
                station: station(beside.text, other, tone + away, Fading::None),
                rel_db: 20.0,
                start_s: 0.5,
            }]
        } else {
            Vec::new()
        },
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams {
            filter: None,
            agc: None,
            out_rms_dbfs: None,
        },
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

fn clip(cell: &Cell, n: u64, model: &DecoderKind, second: bool) -> serde_json::Value {
    let id = (cell.key * 1000 + cell.wpm * 100 + cell.snr * 10 + cell.cond) as u64;
    let seed = mix(mix(SEED ^ id) ^ n);
    let mut rng = Rng::from_seed(seed);
    let tone = rng.range(500.0, 800.0);
    // the other station is at least a quarter faster or slower
    let other = loop {
        let w = WPMS[rng.int_range(0, WPMS.len() as i64) as usize];
        if (w / WPMS[cell.wpm]).ln().abs() > 0.22 {
            break w;
        }
    };
    let (mut audio, mut stations) = (Vec::<f32>::new(), Vec::new());
    for (k, wpm) in [WPMS[cell.wpm], other].into_iter().enumerate() {
        let sc = side(cell, mix(seed ^ (k as u64 + 1)), wpm, tone);
        let (sound, labels) = render(&sc);
        let t0 = audio.len() as f64 / 8000.0;
        audio.extend(sound);
        let chars: Vec<_> = labels
            .chars
            .iter()
            .map(|c| json!([c.token, t0 + c.t_start, t0 + c.t_end]))
            .collect();
        stations.push(json!({"wpm": wpm, "text": labels.text, "chars": chars}));
    }
    // two seconds of noise after the last one, all at a level as from a receiver
    let mut rest = side(cell, mix(seed ^ 9), 20.0, tone);
    rest.primary.text = String::new();
    rest.qrm.clear();
    rest.lead_in_s = 2.0;
    audio.extend(render(&rest).0);
    let rms =
        (audio.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / audio.len() as f64).sqrt();
    let gain = (0.1 / rms) as f32;
    audio.iter_mut().for_each(|x| *x *= gain);

    // as in the programs for a conversation, with every second reading waited for
    let context = second.then(|| {
        let base = ContextConfig {
            lm_path: "models/lm-v1.json".into(),
            scp_path: Some("databases/MASTER.SCP".into()),
            active_path: None,
            lm_weight: 0.0,
            call_bonus: 0.0,
            profile: ContextProfile::General,
            cty_path: None,
            length_bonus: 0.0,
            beam: 16,
            n_best: 3,
            lm_mode: false,
            memory: false,
            rolling: true,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: Some(SecondOpinion {
                lm_path: "models/lm-v1.json".into(),
                at_once: 0,
                talk: true,
                in_parts: true,
                later_sound: false,
                foreign: None,
                one_station: false,
            }),
        };
        rolling_context(
            base,
            "models/lm-ragchew-open-v2.json".into(),
            Some("databases/scowl-60.txt".into()),
            Some("databases/cw-abbrev.txt".into()),
        )
    });
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: tone },
        decoder: model.clone(),
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context,
    })
    .unwrap();
    e.set_key_runs(true);
    let (mut events, mut shown, mut chars, mut runs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, b) in audio.chunks(BLOCK).enumerate() {
        events.clear();
        e.push_audio(b, &mut events);
        if second {
            e.settle_context(&mut events);
        }
        let t = e.stream_time_s();
        for ev in &events {
            match ev {
                EngineEvent::Char { ch, .. } => {
                    chars.push(json!([t, ch.token, ch.time_s, ch.confidence]));
                }
                EngineEvent::KeyRun { t_start, t_end, .. } => {
                    runs.push(json!([t, t_start, t_end]));
                }
                _ => {}
            }
        }
        if (i + 1) % EVERY == 0 {
            let inside = e.channels().first().and_then(|c| c.wpm);
            let wpm = e.channels_shown().first().and_then(|c| c.wpm);
            shown.push(json!([t, wpm, inside]));
        }
    }
    json!({"cell": cell.name(), "key": format!("{:?}", KEYS[cell.key]), "wpm": WPMS[cell.wpm], "snr": SNRS[cell.snr],
        "cond": CONDS[cell.cond], "clip": n, "stations": stations, "shown": shown, "chars": chars, "runs": runs})
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let num = |i: usize| args[i].parse::<u64>().expect("a number");
    let (first, per, threads, second) = (num(1), num(2), num(3), args[4] == "second");
    let only = args.get(5).cloned().unwrap_or_default();
    let model = DecoderKind::Neural {
        model_dir: "models/cw-v1-s-v7".into(),
    };
    let mut work = Vec::new();
    for key in 0..KEYS.len() {
        for wpm in 0..WPMS.len() {
            for snr in 0..SNRS.len() {
                for cond in 0..CONDS.len() {
                    for n in first..first + per {
                        let c = Cell {
                            key,
                            wpm,
                            snr,
                            cond,
                        };
                        if c.name().contains(&only) {
                            work.push((c, n));
                        }
                    }
                }
            }
        }
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some((c, n)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                    println!("{}", clip(c, *n, &model, second));
                }
            });
        }
    });
}
