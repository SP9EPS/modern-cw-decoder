#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The context of the RTTY receiver in the engine (T69.2): revisions after the end of a transmission.

use cw_core::rng::Rng;
use cw_core::score::callsign_shaped;
use cw_core::token::decode;
use cw_engine::{
    rtty_context, ContextProfile, DecoderKind, Engine, EngineConfig, EngineEvent, ExchangeFormat,
    Mode,
};
use cw_rtty::RttyConfig;
use cw_sim::rtty::{render, RttyScenario};
use std::path::{Path, PathBuf};

const REVISED: &str = "CQ TEST DE SP9ABC SP9ABC K";

fn repo(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p)
}

fn engine(profile: Option<ContextProfile>, scp: Option<PathBuf>) -> Engine {
    Engine::new(EngineConfig {
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 2210.0 },
        decoder: DecoderKind::Classic,
        afc: false,
        emit_spectrum: false,
        capture_features: false,
        context: profile.map(|p| rtty_context(repo("models/lm-v1.json"), scp, p)),
        rtty: Some(RttyConfig::default()),
    })
    .unwrap()
}

fn book() -> PathBuf {
    repo("databases/MASTER.SCP")
}

fn contest() -> ContextProfile {
    ContextProfile::Contest {
        exchange: ExchangeFormat::RstZone,
    }
}

fn run(mut e: Engine, audio: &[f32]) -> Vec<EngineEvent> {
    let mut ev = Vec::new();
    for b in audio.chunks(800) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    ev
}

/// `n` transmissions with 4 s between them, in noise strong enough to spoil some characters.
fn noisy_overs(n: u64, seed: u64) -> Vec<f32> {
    let mut rng = Rng::from_seed(seed);
    let mut audio = vec![0.0f32; 4000];
    for k in 0..n {
        audio.extend(render(&RttyScenario::clean(REVISED, seed + k)).unwrap().0);
        audio.extend(vec![0.0f32; 32_000]);
    }
    let power = audio.iter().map(|x| f64::from(x * x)).sum::<f64>() / audio.len() as f64;
    // 10 dB above the signal (with its pauses) in 2.5 kHz
    let sigma = (power * 10.0 * 4000.0 / 2500.0).sqrt();
    for x in &mut audio {
        *x += (rng.normal() * sigma) as f32;
    }
    audio
}

type Rev = (f64, f64, String, String, Vec<u8>);

fn revisions(ev: &[EngineEvent]) -> Vec<Rev> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Revision {
                t_start,
                t_end,
                raw,
                ctx,
                raw_tokens,
                ..
            } => Some((
                *t_start,
                *t_end,
                raw.clone(),
                ctx.clone(),
                raw_tokens.clone(),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn the_context_revises_after_the_end_and_leaves_the_live_text_alone() {
    let mut revised = 0;
    for seed in 0..6 {
        let audio = noisy_overs(2, 700 + 2 * seed);
        let with = run(engine(Some(contest()), Some(book())), &audio);
        // the book without the language model: it marks the callsign candidates (T52.4) and revises nothing
        let mut cfg = engine(None, None).config().clone();
        cfg.context = Some(rtty_context(PathBuf::new(), Some(book()), contest()));
        let without = run(Engine::new(cfg).unwrap(), &audio);
        let live = |ev: &[EngineEvent]| -> Vec<String> {
            ev.iter()
                .filter(|e| !matches!(e, EngineEvent::Revision { .. }))
                .map(|e| format!("{e:?}"))
                .collect()
        };
        assert_eq!(
            live(&with),
            live(&without),
            "all but the revisions is as before"
        );
        assert!(revisions(&without).is_empty());
        let chars: Vec<(f64, u8)> = with
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Char { ch, .. } => Some((ch.time_s, ch.token)),
                _ => None,
            })
            .collect();
        for (t0, t1, raw, ctx, raw_tokens) in revisions(&with) {
            assert_ne!(raw, ctx);
            assert!(t1 - t0 < 6.0, "one transmission, not two");
            // the screens put the revision in place of exactly these characters
            let there: Vec<u8> = chars
                .iter()
                .filter(|(t, _)| *t >= t0 - 1e-9 && *t <= t1 + 1e-9)
                .map(|(_, k)| *k)
                .collect();
            assert_eq!(there, raw_tokens);
            assert_eq!(decode(&there), raw);
            revised += 1;
        }
    }
    assert!(revised >= 3, "only {revised} revisions");
}

#[test]
fn a_revision_comes_while_the_receiver_goes_on() {
    let mut audio = noisy_overs(8, 700);
    audio.extend(vec![0.0f32; 40_000]);
    let mut e = engine(Some(ContextProfile::General), Some(book()));
    let mut before_the_end = 0;
    let mut ev = Vec::new();
    for b in audio.chunks(800) {
        e.push_audio(b, &mut ev);
        std::thread::sleep(std::time::Duration::from_millis(1));
        before_the_end = revisions(&ev).len();
    }
    e.finish(&mut ev);
    assert!(before_the_end > 0);
    assert_eq!(before_the_end, revisions(&ev).len());
}

#[test]
fn without_a_model_the_book_alone_revises_nothing_and_a_missing_model_is_an_error() {
    let mut cfg = engine(None, None).config().clone();
    cfg.context = Some(rtty_context(
        PathBuf::new(),
        Some(book()),
        ContextProfile::General,
    ));
    let ev = run(Engine::new(cfg.clone()).unwrap(), &noisy_overs(8, 700));
    assert!(revisions(&ev).is_empty());
    cfg.context = Some(rtty_context(
        "no-such-file.json".into(),
        None,
        ContextProfile::General,
    ));
    assert!(Engine::new(cfg).is_err());
}

/// Callsign-shaped words that the context wrote and the live text of the same characters had not, in `pieces` minutes of noise.
fn new_calls_in_noise(pieces: u64, profile: &ContextProfile) -> (Vec<String>, usize) {
    let next = std::sync::atomic::AtomicU64::new(0);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let parts: Vec<(Vec<String>, usize)> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let (mut new, mut seen) = (Vec::new(), 0);
                    loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if k >= pieces {
                            return (new, seen);
                        }
                        let mut rng = Rng::from_seed(6_920_000 + k);
                        let audio: Vec<f32> =
                            (0..480_000).map(|_| (rng.normal() * 0.1) as f32).collect();
                        let ev = run(engine(Some(profile.clone()), Some(book())), &audio);
                        seen += ev
                            .iter()
                            .filter(|e| matches!(e, EngineEvent::Char { .. }))
                            .count();
                        for (_, _, raw, ctx, _) in revisions(&ev) {
                            let had: Vec<&str> = raw.split(' ').collect();
                            new.extend(
                                ctx.split(' ')
                                    .filter(|w| callsign_shaped(w) && !had.contains(w))
                                    .map(|w| format!("{k}: {raw:?} -> {w}")),
                            );
                        }
                    }
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let seen = parts.iter().map(|p| p.1).sum();
    (parts.into_iter().flat_map(|p| p.0).collect(), seen)
}

#[test]
fn noise_gives_no_new_callsign() {
    let (new, _) = new_calls_in_noise(10, &contest());
    assert!(new.is_empty(), "{new:?}");
}

/// The threshold of T69.2: 10 hours, both profiles (`cargo test --release -p cw-engine --test rtty_context -- --ignored --nocapture`).
#[test]
#[ignore = "10 hours of noise, twice"]
fn ten_hours_of_noise_give_no_new_callsign() {
    for profile in [ContextProfile::General, contest()] {
        let (new, seen) = new_calls_in_noise(600, &profile);
        println!(
            "{}: {seen} characters, new callsigns: {new:?}",
            profile.label()
        );
        assert!(new.is_empty());
    }
}
