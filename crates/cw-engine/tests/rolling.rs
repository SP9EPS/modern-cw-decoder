#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The rolling option of the context (T48.3): the engine revises while a long transmission goes
//! on, reports `Settled`, and keeps the hard limit of `ROLLING_HORIZON_S`.

use cw_engine::{
    ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig, EngineEvent, ExchangeFormat,
    Mode, ROLLING_HORIZON_S,
};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;

/// Plain conversation, long enough for more than 70 s at 24 WPM.
const TEXT: &str = "GE DAVE = I AM VERY HAPPY TO WORK U TONIGHT = MY KEYER IS A SIMPLE PADDLE ES A SMALL BOX = I HAD A BAD CONTACT IN THE PLUG = I LIKE CONTESTS BUT TODAY I RELAX = I HAVE A SMALL SOLAR PANEL ON THE ROOF = THE LOG IS PAPER = I LIKE TO WRITE BY HAND = WHAT KEY DO U USE? = PADDLE OR BUG? = I USE A LINEAR ON THE LOW BANDS ONLY = I HAD A COLD LAST WEEK BUT NOW I FEEL BETTER = SO LONG DAVE ES GOD BLESS = QSL VIA BURO = PSE SEND UR CARD = IT WAS A PLEASURE TO TALK WID U = GE DAVE = I AM VERY HAPPY TO WORK U TONIGHT = MY KEYER IS A SIMPLE PADDLE ES A SMALL BOX = I HAD A BAD CONTACT IN THE PLUG = I LIKE CONTESTS BUT TODAY I RELAX";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// About 70 s of continuous text, without a pause of 1.5 s.
fn long_audio(snr_db: f64, wpm: f64) -> Vec<f32> {
    let s = Scenario {
        seed: 7,
        lead_in_s: 1.0,
        lead_out_s: 2.0,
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
    };
    render(&s).0
}

fn config(profile: ContextProfile, rolling: bool) -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural {
            model_dir: root().join("models/cw-v1-s-v6"),
        },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: Some(ContextConfig {
            lm_path: root().join("models/lm-v1.json"),
            scp_path: None,
            active_path: None,
            lm_weight: 0.3,
            call_bonus: 2.0,
            profile,
            cty_path: None,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        }),
    }
}

/// Runs the audio in blocks of a quarter of a second, taking the revisions after each block
/// (`settle_context`), so the events do not depend on the threads. Returns the events with the
/// stream time at the end of the call that brought each one, and the engine.
fn run(cfg: EngineConfig, audio: &[f32]) -> (Vec<(f64, EngineEvent)>, Engine) {
    let mut e = Engine::new(cfg).unwrap();
    let mut out = Vec::new();
    let mut ev = Vec::new();
    for block in audio.chunks(2000) {
        e.push_audio(block, &mut ev);
        e.settle_context(&mut ev);
        let now = e.stream_time_s();
        out.extend(ev.drain(..).map(|x| (now, x)));
    }
    e.finish(&mut ev);
    e.settle_context(&mut ev);
    let now = e.stream_time_s();
    out.extend(ev.drain(..).map(|x| (now, x)));
    (out, e)
}

fn debug_of(events: &[(f64, EngineEvent)]) -> Vec<String> {
    events.iter().map(|(_, e)| format!("{e:?}")).collect()
}

#[test]
fn the_contest_and_dx_profiles_ignore_the_option() {
    let audio = long_audio(10.0, 24.0);
    assert!(audio.len() > 70 * 8000, "{} s", audio.len() / 8000);
    let profiles = [
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstSerial,
        },
        ContextProfile::Dx { dx_call: None },
    ];
    let check = |p: ContextProfile| {
        let (off, _) = run(config(p.clone(), false), &audio);
        let (on, e) = run(config(p, true), &audio);
        assert_eq!(debug_of(&off), debug_of(&on));
        assert!(
            on.iter()
                .all(|(_, x)| !matches!(x, EngineEvent::Settled { .. })),
            "no Settled outside the general profile"
        );
        assert!(on
            .iter()
            .any(|(_, x)| matches!(x, EngineEvent::Char { .. })));
        assert_eq!(e.rolling_late(), 0);
    };
    std::thread::scope(|s| {
        for p in profiles {
            let check = &check;
            s.spawn(move || check(p));
        }
    });
}

#[test]
fn the_general_profile_without_the_option_never_settles() {
    let audio = long_audio(10.0, 24.0);
    let (ev, e) = run(config(ContextProfile::General, false), &audio);
    assert!(ev
        .iter()
        .all(|(_, x)| !matches!(x, EngineEvent::Settled { .. })));
    assert_eq!(e.rolling_late(), 0);
}

#[test]
fn the_general_profile_revises_in_segments_and_settles_in_order() {
    // a weak signal, so that the context has something to correct
    let audio = long_audio(0.0, 24.0);
    assert!(audio.len() > 60 * 8000, "{} s", audio.len() / 8000);
    let (ev, e) = run(config(ContextProfile::General, true), &audio);
    let revs: Vec<(f64, f64, f64)> = ev
        .iter()
        .filter_map(|(now, x)| match x {
            EngineEvent::Revision { t_start, t_end, .. } => Some((*now, *t_start, *t_end)),
            _ => None,
        })
        .collect();
    let settled: Vec<(f64, u32)> = ev
        .iter()
        .filter_map(|(_, x)| match x {
            EngineEvent::Settled { t, late, .. } => Some((*t, *late)),
            _ => None,
        })
        .collect();
    assert!(settled.len() >= 5, "{settled:?}");
    assert!(
        !revs.is_empty(),
        "the weak signal gives no revision to check"
    );
    for (now, t_start, t_end) in &revs {
        assert!(t_end - t_start <= 11.0, "{} s", t_end - t_start);
        assert!(
            now - t_start <= ROLLING_HORIZON_S,
            "a revision {} s behind",
            now - t_start
        );
    }
    for w in revs.windows(2) {
        assert!(w[1].1 > w[0].2, "revisions overlap: {w:?}");
    }
    assert!(settled.windows(2).all(|w| w[1].0 > w[0].0), "{settled:?}");
    assert!(settled.iter().all(|s| s.1 == 0));
    let last_rev_end = revs.iter().map(|r| r.2).fold(0.0, f64::max);
    assert!(settled.last().unwrap().0 >= last_rev_end);
    assert_eq!(e.rolling_late(), 0);
    // a Settled never comes before the revisions it covers
    let mut seen_t = f64::NEG_INFINITY;
    for (_, x) in &ev {
        match x {
            EngineEvent::Settled { t, .. } => seen_t = *t,
            EngineEvent::Revision { t_end, .. } => {
                assert!(
                    *t_end > seen_t,
                    "a revision after the Settled that covers it"
                )
            }
            _ => {}
        }
    }
    // the raw text is the one of the engine without the option
    let (plain, _) = run(config(ContextProfile::General, false), &audio);
    let chars = |v: &[(f64, EngineEvent)]| -> Vec<String> {
        v.iter()
            .filter(|(_, x)| matches!(x, EngineEvent::Char { .. }))
            .map(|(_, x)| format!("{x:?}"))
            .collect()
    };
    assert_eq!(chars(&plain), chars(&ev));
}

/// What the rolling events of one channel must satisfy: `Settled` grows, comes before the close of
/// the channel and never before a revision it covers, the last one covers every revision, and no
/// revision reaches further back than the hard limit nor before the channel opened.
fn check_channel(ev: &[(f64, EngineEvent)], ch: u32) -> usize {
    let opened = ev
        .iter()
        .find_map(|(_, x)| match x {
            EngineEvent::ChannelOpened {
                channel, time_s, ..
            } if *channel == ch => Some(*time_s),
            _ => None,
        })
        .expect("the channel opened");
    let (mut settled, mut last_rev_end, mut closed) = (Vec::new(), f64::NEG_INFINITY, false);
    for (now, x) in ev {
        match x {
            EngineEvent::Settled { channel, t, late } if *channel == ch => {
                assert!(!closed, "a Settled after the close of channel {ch}");
                assert_eq!(*late, 0);
                assert!(
                    *t > opened,
                    "channel {ch}: settled at {t} before the opening {opened}"
                );
                settled.push(*t);
            }
            EngineEvent::Revision {
                channel,
                t_start,
                t_end,
                ..
            } if *channel == ch => {
                assert!(!closed, "a revision after the close of channel {ch}");
                assert!(
                    *t_start >= opened - 1e-9,
                    "channel {ch}: {t_start} < {opened}"
                );
                assert!(
                    now - t_start <= ROLLING_HORIZON_S,
                    "{} s behind",
                    now - t_start
                );
                if let Some(s) = settled.last() {
                    assert!(*t_end > *s, "channel {ch}: a revision after its Settled");
                }
                last_rev_end = last_rev_end.max(*t_end);
            }
            EngineEvent::ChannelClosed { channel, .. } if *channel == ch => closed = true,
            _ => {}
        }
    }
    assert!(
        settled.windows(2).all(|w| w[1] > w[0]),
        "channel {ch}: {settled:?}"
    );
    if let Some(s) = settled.last() {
        assert!(*s >= last_rev_end, "channel {ch}: {s} < {last_rev_end}");
    }
    settled.len()
}

#[test]
fn every_channel_of_multi_settles_its_own_text_in_stream_time() {
    // two stations that overlap in time on 600 and 1000 Hz; the second one starts later, so its
    // channel has another start time
    let mut s = Scenario {
        seed: 11,
        lead_in_s: 1.0,
        lead_out_s: 2.0,
        min_content_s: 0.0,
        primary: Station {
            text: TEXT[..400].into(),
            fist: Fist::machine(26.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 6.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    s.qrm.push(cw_sim::scenario::QrmStation {
        station: Station {
            text: TEXT[150..].into(),
            fist: Fist::machine(22.0),
            tx: TxParams::clean(1000.0),
            fading: Fading::None,
        },
        rel_db: 0.0,
        start_s: 9.0,
    });
    let audio = render(&s).0;
    let multi = |rolling| EngineConfig {
        mode: Mode::Multi { max_channels: 4 },
        ..config(ContextProfile::General, rolling)
    };
    let (ev, e) = run(multi(true), &audio);
    let ids: Vec<u32> = ev
        .iter()
        .filter_map(|(_, x)| match x {
            EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
            _ => None,
        })
        .collect();
    let settling: Vec<u32> = ids
        .iter()
        .copied()
        .filter(|&id| check_channel(&ev, id) >= 2)
        .collect();
    assert!(
        settling.len() >= 2,
        "channels {ids:?}, settling {settling:?}"
    );
    assert_eq!(e.rolling_late(), 0);
    // the raw text is the one of the engine without the option
    let (plain, _) = run(multi(false), &audio);
    let chars = |v: &[(f64, EngineEvent)]| -> Vec<String> {
        v.iter()
            .filter(|(_, x)| matches!(x, EngineEvent::Char { .. }))
            .map(|(_, x)| format!("{x:?}"))
            .collect()
    };
    assert_eq!(chars(&plain), chars(&ev));
}

#[test]
fn a_channel_closed_in_the_middle_of_a_transmission_settles_before_its_close() {
    let audio = long_audio(0.0, 24.0);
    let mut e = Engine::new(config(ContextProfile::General, true)).unwrap();
    let (mut out, mut ev) = (Vec::new(), Vec::new());
    for (i, block) in audio.chunks(2000).enumerate() {
        if i == 120 {
            // 30 s in, the text goes on: the channel is closed and another one opens
            e.set_mode(Mode::Fixed { freq_hz: 600.0 }, &mut ev);
        }
        e.push_audio(block, &mut ev);
        e.settle_context(&mut ev);
        let now = e.stream_time_s();
        out.extend(ev.drain(..).map(|x| (now, x)));
    }
    e.finish(&mut ev);
    let now = e.stream_time_s();
    out.extend(ev.drain(..).map(|x| (now, x)));
    let closed_at = out
        .iter()
        .find_map(|(_, x)| match x {
            EngineEvent::ChannelClosed { channel: 0, time_s } => Some(*time_s),
            _ => None,
        })
        .unwrap();
    assert!((closed_at - 30.0).abs() < 0.5, "{closed_at}");
    assert!(check_channel(&out, 0) >= 2);
    assert!(check_channel(&out, 1) >= 2);
    // the first channel settles its open segment at the close
    let last0 = out
        .iter()
        .filter_map(|(_, x)| match x {
            EngineEvent::Settled { channel: 0, t, .. } => Some(*t),
            _ => None,
        })
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(last0 > closed_at - 1.0, "{last0} {closed_at}");
    assert_eq!(e.rolling_late(), 0);
}
