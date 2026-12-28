#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T49.6: the key-down stretches of the key mask as events (`Engine::set_key_runs`): off by default, they change no other event, and
//! on a synthetic clip they follow the true marks of the keying.

use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Labels, Scenario, Station};
use cw_sim::tx::TxParams;

const TEXT: &str = "CQ CQ DE SP9ABC K TEST 5NN 599 QRZ";

fn model() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/cw-v1-s-v6"
    ))
}

fn clip(wpm: f64, snr_db: f64, seed: u64) -> (Vec<f32>, Labels) {
    render(&Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: TEXT.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    })
}

fn run(audio: &[f32], key_runs: bool) -> Vec<EngineEvent> {
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural { model_dir: model() },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    e.set_key_runs(key_runs);
    let mut ev = Vec::new();
    for b in audio.chunks(1000) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    ev
}

fn runs(ev: &[EngineEvent]) -> Vec<(f64, f64)> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::KeyRun { t_start, t_end, .. } => Some((*t_start, *t_end)),
            _ => None,
        })
        .collect()
}

fn chars(ev: &[EngineEvent]) -> Vec<(u8, f64, f32)> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Char { ch, .. } => Some((ch.token, ch.time_s, ch.confidence)),
            _ => None,
        })
        .collect()
}

/// Matches every true mark to the run that overlaps it most; returns the errors of the starts and ends (seconds) of the matched
/// marks and how many marks found no run.
fn compare(found: &[(f64, f64)], labels: &Labels) -> (Vec<f64>, Vec<f64>, usize) {
    let (mut ds, mut de, mut missed) = (Vec::new(), Vec::new(), 0);
    for m in &labels.marks {
        let best = found
            .iter()
            .map(|&(a, b)| (a, b, (b.min(m.t_off) - a.max(m.t_on)).max(0.0)))
            .filter(|x| x.2 > 0.5 * (m.t_off - m.t_on))
            .max_by(|x, y| x.2.total_cmp(&y.2));
        match best {
            Some((a, b, _)) => {
                ds.push(a - m.t_on);
                de.push(b - m.t_off);
            }
            None => missed += 1,
        }
    }
    (ds, de, missed)
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
fn key_runs_are_off_by_default_and_change_no_other_event() {
    let (audio, _) = clip(22.0, 12.0, 5);
    let off = run(&audio, false);
    let on = run(&audio, true);
    assert!(runs(&off).is_empty());
    assert!(!runs(&on).is_empty());
    // the text, its times and confidences: identical to the last bit
    assert_eq!(chars(&off), chars(&on));
    let downs = |ev: &[EngineEvent]| {
        let is_down = |e: &&EngineEvent| matches!(e, EngineEvent::KeyDown { .. });
        ev.iter().filter(is_down).count()
    };
    assert_eq!(downs(&off), 0);
    assert_eq!(off.len() + runs(&on).len() + downs(&on), on.len());
}

/// T67.46d: that the station begins again after a rest is told while the first dot or dash still sounds, and only then.
#[test]
fn a_key_down_after_a_rest_is_told_at_once() {
    let (audio, labels) = clip(20.0, 12.0, 11);
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural { model_dir: model() },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    e.set_key_runs(true);
    let mut told = Vec::new();
    for b in audio.chunks(80) {
        let mut ev = Vec::new();
        e.push_audio(b, &mut ev);
        let now = e.stream_time_s();
        told.extend(ev.iter().filter_map(|x| match x {
            EngineEvent::KeyDown { t, .. } => Some((*t, now)),
            _ => None,
        }));
    }
    let pairs = labels.marks.windows(2);
    let after = pairs.filter(|w| w[1].t_on - w[0].t_off > 0.35);
    let begins: Vec<f64> = after.map(|w| w[1].t_on).collect();
    // (the first of the channel may be told or not: nothing was at rest before it)
    told.retain(|(t, _)| *t > labels.marks[0].t_off);
    assert_eq!(told.len(), begins.len(), "{told:?} {begins:?}");
    for ((t, now), on) in told.iter().zip(&begins) {
        assert!((t - on).abs() < 0.05 && now - on < 0.12, "{t} {now} {on}");
    }
}

#[test]
fn key_runs_follow_the_true_marks_of_the_keying() {
    for (wpm, snr) in [(15.0, 20.0), (25.0, 15.0), (35.0, 15.0)] {
        let (audio, labels) = clip(wpm, snr, 7);
        let found = runs(&run(&audio, true));
        let (mut ds, mut de, missed) = compare(&found, &labels);
        let n = labels.marks.len();
        eprintln!(
            "{wpm} WPM {snr} dB: {n} marks, {} runs, {missed} missed, start median {:.1} ms, end median {:.1} ms",
            found.len(),
            1e3 * median(&mut ds),
            1e3 * median(&mut de),
        );
        assert!(missed * 20 <= n, "{missed} of {n} marks have no run");
        assert!(median(&mut ds).abs() < 0.015 && median(&mut de).abs() < 0.015);
        // no more than a few extra runs
        assert!(
            found.len() <= n + n / 10 + 2,
            "{} runs for {n} marks",
            found.len()
        );
        // sorted and disjoint
        assert!(found.windows(2).all(|w| w[0].1 <= w[1].0));
    }
}

/// How long after its end a stretch is reported (the latency of the channel filter and the model, about a third of a second), and how much earlier than the character it belongs to (audio in blocks of 10 ms,
/// the stream time of the engine when the event came out).
#[test]
fn a_stretch_comes_out_a_few_frames_after_its_end_and_before_its_character() {
    let (audio, _) = clip(20.0, 20.0, 9);
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural { model_dir: model() },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    e.set_key_runs(true);
    let mut late_run = Vec::new();
    let mut late_char = Vec::new();
    let mut last_run_end = 0.0;
    for b in audio.chunks(80) {
        let mut ev = Vec::new();
        e.push_audio(b, &mut ev);
        let now = e.stream_time_s();
        for x in &ev {
            match x {
                EngineEvent::KeyRun { t_end, .. } => {
                    late_run.push(now - t_end);
                    last_run_end = *t_end;
                }
                EngineEvent::Char { ch, .. } if ch.token != cw_core::token::SPACE => {
                    late_char.push(now - last_run_end);
                }
                _ => {}
            }
        }
    }
    let mut run = late_run.clone();
    let mut chr = late_char.clone();
    let (mr, mc) = (median(&mut run), median(&mut chr));
    eprintln!(
        "run reported {:.0} ms after its end (median), a character {:.0} ms after the end of the run before it (median)",
        1e3 * mr,
        1e3 * mc
    );
    assert!(mr < 0.5, "{mr}");
    assert!(
        mc > mr,
        "the stretch must come before the character: {mr} vs {mc}"
    );
}

#[test]
#[ignore = "timing, run by hand"]
fn cost_of_the_key_runs() {
    let (audio, _) = clip(22.0, 12.0, 5);
    let long: Vec<f32> = (0..8).flat_map(|_| audio.iter().copied()).collect();
    for on in [false, true, false, true] {
        let t = std::time::Instant::now();
        let ev = run(&long, on);
        eprintln!(
            "key runs {on}: {:.3} s for {:.0} s of audio, {} events",
            t.elapsed().as_secs_f64(),
            long.len() as f64 / 8000.0,
            ev.len()
        );
    }
}

#[test]
#[ignore = "weak-signal figures for the note, run by hand"]
fn weak_signals() {
    for (wpm, snr) in [(20.0, 6.0), (20.0, 3.0), (20.0, 0.0), (20.0, -3.0)] {
        let (audio, labels) = clip(wpm, snr, 11);
        let found = runs(&run(&audio, true));
        let (mut ds, mut de, missed) = compare(&found, &labels);
        eprintln!(
            "weak {wpm} WPM {snr} dB: {} marks, {} runs, {missed} missed, start median {:.1} ms, end median {:.1} ms",
            labels.marks.len(),
            found.len(),
            1e3 * median(&mut ds),
            1e3 * median(&mut de)
        );
    }
    // noise only: a clip of the same length without a keyed text is not at hand, so a silent-keyed one at -30 dB
    let (audio, _) = clip(20.0, -30.0, 12);
    eprintln!("noise (-30 dB): {} runs", runs(&run(&audio, true)).len());
}
