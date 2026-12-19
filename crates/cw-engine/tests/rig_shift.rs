#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T40.6 measurement: what `Multi` mode does when the whole audio spectrum shifts by a known step (the radio was retuned).
//! `cargo test -p cw-engine --release --test rig_shift -- --ignored --nocapture` prints the table of `docs/results/t406-przesuniecie-torow.md`.

use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;

const RATE: u32 = 8000;

fn station(text: &str, wpm: f64, freq: f64) -> Station {
    Station {
        text: text.into(),
        fist: Fist::machine(wpm),
        tx: TxParams::clean(freq),
        fading: Fading::None,
    }
}

fn long_text(t: &str, n: usize) -> String {
    vec![t; n].join(" ")
}

/// Two stations at `fa` and `fb` (the second starts half a second later); about `reps` repeats of the texts.
fn segment(seed: u64, fa: f64, fb: f64, reps: usize) -> Vec<f32> {
    let sc = Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 0.0,
        min_content_s: 0.0,
        primary: station(&long_text("CQ CQ DE SP9ABC SP9ABC K", reps), 22.0, fa),
        callsigns: vec![],
        snr_db: 20.0,
        qrm: vec![QrmStation {
            station: station(&long_text("TEST DL1XYZ 5NN 23 DL1XYZ", reps), 18.0, fb),
            rel_db: 0.0,
            start_s: 0.5,
        }],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc).0
}

fn cfg() -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: RATE,
        mode: Mode::Multi { max_channels: 4 },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    }
}

/// The result of one run with a step of `delta` Hz after `jump_s` seconds.
struct Row {
    delta: f64,
    closed_after: usize,
    opened_after: usize,
    gap_a: Option<f64>,
    gap_b: Option<f64>,
    old_channels_talking: usize,
}

fn measure(delta: f64, shift: bool) -> Row {
    let (fa, fb) = (600.0, 900.0);
    let first = segment(1, fa, fb, 3);
    let jump_s = first.len() as f64 / RATE as f64;
    let second = segment(2, fa + delta, fb + delta, 3);
    let mut e = Engine::new(cfg()).unwrap();
    let mut ev = Vec::new();
    for blk in first.chunks(800) {
        e.push_audio(blk, &mut ev);
    }
    // the time of an opened channel is the start of the audio it was given (the look-back), so before and after the step are told
    // apart by the events of the pushes, not by that time
    let n_before = ev.len();
    if shift {
        e.shift_tracks(delta);
    }
    for blk in second.chunks(800) {
        e.push_audio(blk, &mut ev);
    }
    let n_pushed = ev.len();
    e.finish(&mut ev);
    let mut freq_of = std::collections::HashMap::new();
    let mut opened_before = std::collections::HashSet::new();
    let (mut closed_after, mut opened_after) = (0, 0);
    for (i, x) in ev.iter().enumerate() {
        match x {
            EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } => {
                freq_of.insert(*channel, *freq_hz);
                if i < n_before {
                    opened_before.insert(*channel);
                } else {
                    opened_after += 1;
                }
            }
            // the closes of `finish` are not a reaction to the step
            EngineEvent::ChannelClosed { .. } if (n_before..n_pushed).contains(&i) => {
                closed_after += 1
            }
            _ => {}
        }
    }
    let gap = |f: f64| {
        ev.iter()
            .filter_map(|x| match x {
                EngineEvent::Char { channel, ch }
                    if ch.time_s >= jump_s
                        && ch.token != cw_core::token::SPACE
                        && freq_of.get(channel).is_some_and(|q| {
                            // a channel opened before the step has been moved by it when the command was given
                            let moved = if shift && opened_before.contains(channel) {
                                delta
                            } else {
                                0.0
                            };
                            (q + moved - (f + delta)).abs() <= 20.0
                        }) =>
                {
                    Some(ch.time_s - jump_s)
                }
                _ => None,
            })
            .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |a| a.min(t))))
    };
    let talking: std::collections::HashSet<u32> = ev
        .iter()
        .filter_map(|x| match x {
            EngineEvent::Char { channel, ch }
                if ch.time_s >= jump_s && opened_before.contains(channel) =>
            {
                Some(*channel)
            }
            _ => None,
        })
        .collect();
    Row {
        delta,
        closed_after,
        opened_after,
        gap_a: gap(fa),
        gap_b: gap(fb),
        old_channels_talking: talking.len(),
    }
}

#[test]
#[ignore = "measurement, prints the table"]
fn baseline_without_the_shift_command() {
    println!("delta_hz | closed_after | opened_after | gap_A_s | gap_B_s | old_channels_talking");
    for d in [-400.0, -200.0, -50.0, 50.0, 200.0, 400.0] {
        let r = measure(d, false);
        let g = |x: Option<f64>| x.map_or("inf".to_string(), |v| format!("{v:.2}"));
        println!(
            "{:+} | {} | {} | {} | {} | {}",
            r.delta,
            r.closed_after,
            r.opened_after,
            g(r.gap_a),
            g(r.gap_b),
            r.old_channels_talking
        );
    }
}

#[test]
#[ignore = "debug listing"]
fn debug_listing() {
    let delta = 200.0;
    let first = segment(1, 600.0, 900.0, 3);
    let jump_s = first.len() as f64 / RATE as f64;
    let second = segment(2, 600.0 + delta, 900.0 + delta, 3);
    let mut e = Engine::new(cfg()).unwrap();
    let mut ev = Vec::new();
    for blk in first.chunks(800) {
        e.push_audio(blk, &mut ev);
    }
    if std::env::var("SHIFT").is_ok() {
        e.shift_tracks(delta);
    }
    for (i, blk) in second.chunks(800).enumerate() {
        e.push_audio(blk, &mut ev);
        if i < 40 && i % 4 == 0 {
            let t: Vec<_> = e
                .tracks()
                .iter()
                .map(|t| (t.id, t.freq_hz.round()))
                .collect();
            let c: Vec<_> = e
                .channels()
                .iter()
                .map(|c| (c.channel, c.freq_hz.round()))
                .collect();
            println!("blk {i}: tracks {t:?} channels {c:?}");
        }
    }
    let before_finish = ev.len();
    e.finish(&mut ev);
    println!(
        "jump at {jump_s:.2} s, {} + {} events",
        before_finish,
        ev.len() - before_finish
    );
    let mut n: std::collections::BTreeMap<u32, (usize, usize)> = Default::default();
    for (i, x) in ev.iter().enumerate() {
        match x {
            EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s,
                ..
            } => println!("open {channel} {freq_hz:.1} Hz at {time_s:.2}"),
            EngineEvent::ChannelClosed {
                channel, time_s, ..
            } => println!(
                "close {channel} at {time_s:.2} (after finish: {})",
                i >= before_finish
            ),
            EngineEvent::Char { channel, ch } => {
                let c = n.entry(*channel).or_default();
                if ch.time_s < jump_s {
                    c.0 += 1
                } else {
                    c.1 += 1
                }
            }
            _ => {}
        }
    }
    println!("chars before/after the jump per channel: {n:?}");
}

/// T40.6 acceptance (thresholds in `docs/QUESTIONS.md`, written before the run): with the shift command nothing closes or opens at the
/// step, every station is read within 1.0 s of its start, and the channels that talked before talk after it.
#[test]
fn with_the_shift_command_the_channels_follow_the_step() {
    for d in [-400.0, -200.0, -50.0, 50.0, 200.0, 400.0] {
        let r = measure(d, true);
        assert_eq!(r.closed_after, 0, "delta {d}: closed");
        assert_eq!(r.opened_after, 0, "delta {d}: opened");
        assert!(
            r.gap_a.is_some_and(|g| g <= 1.0 + 1e-9),
            "delta {d}: A {:?}",
            r.gap_a
        );
        assert!(
            r.gap_b.is_some_and(|g| g <= 0.5 + 1e-9 + 0.5),
            "delta {d}: B {:?}",
            r.gap_b
        );
        assert_eq!(r.old_channels_talking, 2, "delta {d}");
    }
}

/// A shift of 0 (or none at all) changes nothing: the events are the same ones, bit for bit.
#[test]
fn a_zero_shift_changes_nothing() {
    let first = segment(1, 600.0, 900.0, 1);
    let run = |call: bool| {
        let mut e = Engine::new(cfg()).unwrap();
        let mut ev = Vec::new();
        for (i, blk) in first.chunks(800).enumerate() {
            if call && i == 20 {
                e.shift_tracks(0.0);
                e.shift_tracks(f64::NAN);
            }
            e.push_audio(blk, &mut ev);
        }
        e.finish(&mut ev);
        format!("{ev:?}")
    };
    assert_eq!(run(false), run(true));
}
