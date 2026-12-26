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

/// The dial of a radio turned by hand from [`DIAL_FROM_S`] on, by `total` Hz at `speed` Hz/s, and what the program knows of it: a reading of whole
/// hertz each 250 ms, `lag_s` late. The radio is in CW-R, so the tones go the same way.
struct Turn {
    total: f64,
    speed: f64,
    lag_s: f64,
    /// The same turn once more, begun so long after the first, s.
    again_s: Option<f64>,
}

const DIAL_FROM_S: f64 = 20.0;

impl Turn {
    fn at(&self, t: f64) -> f64 {
        let gone = |t: f64| (t.max(0.0) * self.speed).min(self.total.abs());
        let more = self.again_s.map_or(0.0, |s| gone(t - DIAL_FROM_S - s));
        (gone(t - DIAL_FROM_S) + more) * self.total.signum()
    }

    fn over_s(&self) -> f64 {
        DIAL_FROM_S + self.again_s.unwrap_or(0.0) + self.total.abs() / self.speed
    }

    /// Whether a reading comes with the audio block at `t`, and what [`cw_rig::DialWatch`] makes of it.
    fn read(&self, watch: &mut cw_rig::DialWatch, block: usize, t: f64) -> Option<f64> {
        let readings = |s: f64| (s / 0.25).floor();
        if block > 0 && readings(t) == readings(t - BLOCK_S) {
            return None;
        }
        let now = cw_rig::RigState {
            freq_hz: 7_030_000.0 + self.at(t - self.lag_s).round(),
            mode: cw_rig::RigMode::CwR,
            ptt: Some(false),
        };
        let conv = cw_rig::Convention {
            display: cw_rig::DisplayKind::Signal,
            pitch_hz: 600.0,
        };
        match watch.read(&now, t, None, &conv)? {
            cw_rig::Turned::By(hz) => Some(hz),
            other => panic!("a short turn, read all along: {other:?}"),
        }
    }
}

const BLOCK: usize = 800;
const BLOCK_S: f64 = BLOCK as f64 / 8000.0;

/// Four stations at `tones` when the turn begins, 20 dB in 2500 Hz each, until 25 s after it.
fn band_under(turn: &Turn, tones: [f64; 4]) -> Vec<f32> {
    let n = ((turn.over_s() + 25.0) * 8000.0) as usize;
    let mut rng = cw_core::rng::Rng::from_seed(7);
    let sigma = 0.02;
    let mut out: Vec<f32> = (0..n).map(|_| (sigma * rng.normal()) as f32).collect();
    // the noise has 4000 Hz: the power in 2500 Hz, 20 dB below a keyed tone
    let amp = (2.0 * sigma * sigma * (2500.0 / 4000.0) * 100.0f64).sqrt();
    let calls = ["SP9ABC", "DL1XYZ", "G4QRN", "OK2PAY"];
    for (i, (f, call)) in tones.iter().zip(calls).enumerate() {
        let text = vec![format!("CQ TEST {call} {call} TEST"); 12].join(" ");
        let tokens = cw_core::token::encode(&text).unwrap();
        let fist = Fist::machine(24.0 + 2.0 * i as f64);
        let key = cw_sim::keying::key_text(&tokens, &fist, &mut rng);
        let env = cw_sim::tx::envelope(&key, &TxParams::clean(*f), 0.3 * i as f64, n);
        let mut phase = 0.0f64;
        for (k, (o, e)) in out.iter_mut().zip(&env).enumerate() {
            phase += std::f64::consts::TAU * (f + turn.at(k as f64 / 8000.0)) / 8000.0;
            *o += (amp * f64::from(*e) * phase.sin()) as f32;
        }
    }
    out
}

/// Seconds that the channels opened before the turn spent, from its beginning on, at the tone of their own station and at the tone of another one;
/// how many stations have their own channel at the end.
#[derive(Debug, Default)]
struct Kept {
    own_s: f64,
    wrong_s: f64,
    at_the_end: usize,
}

/// Many signals under a turning dial, the engine told of it or not. A turn by 400 Hz brings each station to the tone where another one was.
fn turn_the_dial(turn: &Turn, told: bool) -> Kept {
    let tones = [900.0, 1300.0, 1700.0, 2100.0];
    let mut e = Engine::new(cfg()).unwrap();
    let mut ev = Vec::new();
    // the station of each channel that was open when the turn began
    let mut whose: Vec<(u32, usize)> = Vec::new();
    let mut kept = Kept::default();
    let mut watch = cw_rig::DialWatch::default();
    for (i, block) in band_under(turn, tones).chunks(BLOCK).enumerate() {
        let t = i as f64 * BLOCK_S;
        if let (Some(hz), true) = (turn.read(&mut watch, i, t), told) {
            assert!(!e.turn_dial(hz, &mut ev), "no one signal to leave");
        }
        e.push_audio(block, &mut ev);
        let t = t + BLOCK_S;
        let near = |hz: f64| {
            tones
                .iter()
                .position(|f| (f + turn.at(t) - hz).abs() <= 20.0)
        };
        let now = e.channels().into_iter();
        let now = now.filter_map(|c| Some((c.channel, near(c.freq_hz)?)));
        if t <= DIAL_FROM_S {
            whose = now.collect();
            continue;
        }
        kept.at_the_end = 0;
        for (channel, station) in now {
            match whose.iter().find(|w| w.0 == channel) {
                Some(w) if w.1 == station => {
                    kept.own_s += BLOCK_S;
                    kept.at_the_end += 1;
                }
                Some(_) => kept.wrong_s += BLOCK_S,
                None => {}
            }
        }
    }
    assert_eq!(whose.len(), 4, "every station has its channel before it");
    kept
}

/// The rows of a table: one line for each case, worked out four at a time.
fn print_rows<C: Copy + Sync>(cases: &[C], row: impl Fn(C) -> String + Sync) {
    let part = cases.len().div_ceil(4);
    std::thread::scope(|s| {
        let parts = cases.chunks(part);
        let parts: Vec<_> = parts
            .map(|p| s.spawn(|| p.iter().map(|c| row(*c)).collect::<Vec<_>>()))
            .collect();
        for r in parts.into_iter().flat_map(|p| p.join().unwrap()) {
            println!("{r}");
        }
    });
}

#[test]
fn the_channels_go_with_a_dial_turned_by_hand() {
    // T39.36, the decision of 2026-12-23. The shifts are shorter than a bin of the detector is wide: what it rounds must not add up
    let lag_s = 0.3;
    for (total, speed) in [(400.0, 100.0), (-250.0, 30.0)] {
        let turn = Turn {
            total,
            speed,
            lag_s,
            again_s: None,
        };
        let k = turn_the_dial(&turn, true);
        assert_eq!(k.at_the_end, 4, "{total} Hz at {speed} Hz/s: {k:?}");
        assert!(k.wrong_s < 0.05, "{total} Hz at {speed} Hz/s: {k:?}");
    }
}

#[test]
fn the_channels_go_with_a_dial_that_is_turned_in_bursts() {
    // the code review of the fast turn: the second one began where the channels were before the first
    let cases: Vec<(f64, f64)> = [0.25, 0.75, 1.0, 1.5, 2.0, 4.0]
        .into_iter()
        .flat_map(|again| [0.1, 0.4].map(|lag| (again, lag)))
        .collect();
    print_rows(&cases, |(again, lag_s)| {
        let turn = Turn {
            total: 100.0,
            speed: 400.0,
            lag_s,
            again_s: Some(again),
        };
        let k = turn_the_dial(&turn, true);
        assert_eq!(
            k.at_the_end, 4,
            "again after {again} s, {lag_s} s late: {k:?}"
        );
        format!("{again} {lag_s} {k:?}")
    });
}

/// `cargo test -p cw-engine --release --test rig_shift under_the_dial -- --ignored --nocapture --test-threads 1`
#[test]
#[ignore = "measurement, prints the table"]
fn many_signals_under_the_dial() {
    println!("turn Hz | Hz/s | lag s | told | own s | wrong s | own at the end");
    let mut cases = Vec::new();
    for (total, speed) in [
        (400.0, 10.0),
        (400.0, 30.0),
        (400.0, 100.0),
        (400.0, 400.0),
        (400.0, 1e6),
        (-400.0, 100.0),
        (60.0, 20.0),
    ] {
        for lag_s in [0.0, 0.3] {
            cases.extend([false, true].map(|told| (total, speed, lag_s, told)));
        }
    }
    print_rows(&cases, |(total, speed, lag_s, told)| {
        let k = turn_the_dial(
            &Turn {
                total,
                speed,
                lag_s,
                again_s: None,
            },
            told,
        );
        format!(
            "{total:+} | {speed} | {lag_s} | {told} | {:.1} | {:.1} | {}",
            k.own_s, k.wrong_s, k.at_the_end
        )
    });
}

/// An engine that listens to one signal at 600 Hz.
fn the_one_signal() -> Engine {
    let mut c = cfg();
    c.mode = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    Engine::new(c).unwrap()
}

/// What the events say of the channels: `+` and the tone where one was opened, `-` for one that was closed, `>` and the way of the dial.
fn told(ev: &[EngineEvent]) -> Vec<String> {
    let one = |e: &EngineEvent| match e {
        EngineEvent::ChannelOpened { freq_hz, .. } => Some(format!("+{freq_hz:.0}")),
        EngineEvent::ChannelClosed { .. } => Some("-".into()),
        EngineEvent::DialTurned {
            delta_hz, tone_hz, ..
        } => Some(match tone_hz {
            Some(tone) => format!(">{delta_hz:.0} at {tone:.0}"),
            None => format!(">{delta_hz:.0}"),
        }),
        _ => None,
    };
    ev.iter().filter_map(one).collect()
}

/// The band of [`band_under`] while the dial rests, 8 s of it, and the engine that heard it.
fn heard(mut e: Engine, tones: [f64; 4]) -> (Engine, Vec<f32>) {
    let rest = Turn {
        total: 0.0,
        speed: 1.0,
        lag_s: 0.0,
        again_s: None,
    };
    let mut audio = band_under(&rest, tones);
    let later = audio.split_off(8 * RATE as usize);
    let mut ev = Vec::new();
    for block in audio.chunks(BLOCK) {
        e.push_audio(block, &mut ev);
    }
    (e, later)
}

#[test]
fn the_one_signal_goes_with_its_station_until_that_is_beyond_the_capture() {
    // T39.36, the second review of 2026-12-23
    let (mut e, _) = heard(the_one_signal(), [600.0, 1300.0, 1700.0, 2100.0]);
    let before = e.channels();
    let mut ev = Vec::new();
    let mut turn = |hz: f64| {
        ev.clear();
        let left = e.turn_dial(hz, &mut ev);
        (left, told(&ev), e.channels())
    };
    let (left, events, open) = turn(-60.0);
    assert!(!left && events == [">-60 at 600"], "{events:?}");
    assert!(open.len() == 1 && open[0].channel == before[0].channel);
    assert!((open[0].freq_hz - before[0].freq_hz + 60.0).abs() < 0.1);
    // further: it is closed, once, and the tone waits for the dial to rest
    let (left, events, open) = turn(-60.0);
    assert!(left && events == [">-60 at 600", "-"], "{events:?}");
    assert!(open.is_empty());
    let (left, events, open) = turn(-60.0);
    assert!(!left && events == [">-60 at 600"] && open.is_empty());
    let mut opened = Vec::new();
    for i in 0..8 {
        ev.clear();
        e.push_audio(&[0.0; BLOCK], &mut ev);
        opened.extend(told(&ev).into_iter().map(|x| (i, x)));
    }
    assert_eq!(opened, [(5, "+600".to_string())], "half a second later");
    // a signal that comes within the capture is taken at once, at its own tone
    let (mut e, later) = heard(the_one_signal(), [600.0, 1300.0, 1700.0, 2100.0]);
    ev.clear();
    assert!(e.turn_dial(-660.0, &mut ev));
    ev.clear();
    for block in later.chunks(BLOCK).take(3) {
        e.push_audio(block, &mut ev);
    }
    assert_eq!(told(&ev).len(), 1);
    assert!((e.channels()[0].freq_hz - 640.0).abs() < 3.0);
}

#[test]
fn a_channel_that_heard_nobody_and_the_fixed_tone_stay_where_they_are() {
    let open = |e: &Engine| -> Vec<(u32, String)> {
        let list = e.channels().into_iter();
        list.map(|c| (c.channel, format!("{:.3}", c.freq_hz)))
            .collect()
    };
    let mut ev = Vec::new();
    let mut e = the_one_signal();
    e.push_audio(&[0.0; 4000], &mut ev);
    let before = open(&e);
    ev.clear();
    assert!(!e.turn_dial(-300.0, &mut ev));
    assert_eq!(told(&ev), [">-300 at 600"]);
    assert_eq!(open(&e), before);
    let mut c = cfg();
    c.mode = Mode::Fixed { freq_hz: 1300.0 };
    let (mut e, _) = heard(Engine::new(c).unwrap(), [600.0, 1300.0, 1700.0, 2100.0]);
    let before = open(&e);
    ev.clear();
    assert!(!e.turn_dial(-300.0, &mut ev));
    assert_eq!(told(&ev), [">-300 at 1300"]);
    assert_eq!(open(&e), before);
}

#[test]
fn a_turn_by_nothing_changes_nothing() {
    for mode in [
        cfg().mode,
        Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        },
    ] {
        let run = |call: bool| {
            let mut c = cfg();
            c.mode = mode.clone();
            let (mut e, later) = heard(Engine::new(c).unwrap(), [600.0, 1300.0, 1700.0, 2100.0]);
            let mut ev = Vec::new();
            if call {
                assert!(!e.turn_dial(0.0, &mut ev) && !e.turn_dial(f64::NAN, &mut ev));
                assert!(ev.is_empty());
            }
            for block in later.chunks(BLOCK).take(50) {
                e.push_audio(block, &mut ev);
            }
            format!("{ev:?}")
        };
        assert_eq!(run(false), run(true));
    }
}

#[test]
fn another_band_closes_every_channel_and_leaves_no_signal() {
    let mode = Mode::Multi { max_channels: 4 };
    let (mut e, later) = heard(Engine::new(cfg()).unwrap(), [900.0, 1300.0, 1700.0, 2100.0]);
    assert!(e.channels().len() == 4 && e.tracks().len() == 4);
    let mut ev = Vec::new();
    e.leave_band(mode, &mut ev);
    assert_eq!(told(&ev), ["-"; 4]);
    assert!(e.channels().is_empty() && e.tracks().is_empty());
    // what is heard there has its channels in about a second
    for block in later.chunks(BLOCK).take(20) {
        e.push_audio(block, &mut ev);
    }
    assert_eq!(e.channels().len(), 4, "{:?}", told(&ev));
    // one signal: its tone is listened to at once
    let (mut e, _) = heard(the_one_signal(), [600.0, 1300.0, 1700.0, 2100.0]);
    ev.clear();
    e.leave_band(e.config().mode.clone(), &mut ev);
    assert_eq!(told(&ev), ["-", "+600"]);
    assert!(e.tracks().is_empty());
}

/// The one signal at 600 Hz while the dial brings the station from 900 Hz to `600 + off`, the engine told of it or not: the seconds after the turn
/// until a channel is within 10 Hz of the station for good and until the callsign was read, and how long the channel from before the turn was still
/// open.
fn one_signal(off: f64, speed: f64, told: bool) -> (f64, f64, f64) {
    let turn = Turn {
        total: off - 300.0,
        speed,
        lag_s: 0.2,
        again_s: None,
    };
    let mut e = the_one_signal();
    let mut ev = Vec::new();
    let mut watch = cw_rig::DialWatch::default();
    let audio = band_under(&turn, [600.0, 900.0, 1500.0, 2100.0]);
    let (mut before, mut old_s, mut away_until) = (0, 0.0, f64::INFINITY);
    let (mut text, mut read_at) = (String::new(), f64::INFINITY);
    for (i, block) in audio.chunks(BLOCK).enumerate() {
        let t = i as f64 * BLOCK_S;
        if let (Some(hz), true) = (turn.read(&mut watch, i, t), told) {
            e.turn_dial(hz, &mut ev);
        }
        let n = ev.len();
        e.push_audio(block, &mut ev);
        let (t, open) = (t + BLOCK_S, e.channels());
        if t <= DIAL_FROM_S {
            before = open[0].channel;
        }
        if t < turn.over_s() {
            continue;
        }
        let after = t - turn.over_s();
        if !open.iter().any(|c| (c.freq_hz - 600.0 - off).abs() <= 10.0) {
            away_until = f64::INFINITY;
        } else if away_until.is_infinite() {
            away_until = after;
        }
        if open.iter().any(|c| c.channel == before) {
            old_s += BLOCK_S;
        }
        for x in &ev[n..] {
            if let EngineEvent::Char { ch, .. } = x {
                text.push_str(cw_core::token::token_str(ch.token).unwrap_or("?"));
            }
        }
        if read_at.is_infinite() && text.contains("DL1XYZ") {
            read_at = after;
        }
    }
    (away_until, read_at, old_s)
}

#[test]
#[ignore = "measurement, prints the table"]
fn the_one_signal_under_the_dial() {
    println!("off Hz | Hz/s | told | at its tone after s | read after s | old channel s");
    let mut cases = Vec::new();
    for off in [0.0, 12.0, 25.0, 45.0, 70.0] {
        for speed in [10.0, 30.0, 100.0, 1e6] {
            cases.extend([false, true].map(|told| (off, speed, told)));
        }
    }
    print_rows(&cases, |(off, speed, told)| {
        let (at, read, old) = one_signal(off, speed, told);
        format!("{off:+} | {speed} | {told} | {at:.1} | {read:.1} | {old:.1}")
    });
}
