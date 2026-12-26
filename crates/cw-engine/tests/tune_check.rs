#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC2.8: the check after a tuning on scenes of the simulator, through the engine. The radio was sent to DL1ABC at the start of the audio.

use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_lang::tunecheck::{TuneCheck, Verdict};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;

const RATE: u32 = 8000;

/// The verdicts in their order, each with the time it was first given, for `text` sent `quiet_s` after the tuning.
fn verdicts(seed: u64, text: &str, quiet_s: f64) -> Vec<(f64, Verdict)> {
    verdicts_at(seed, text, quiet_s, 26.0)
}

/// [`verdicts`] at any speed.
fn verdicts_at(seed: u64, text: &str, quiet_s: f64, wpm: f64) -> Vec<(f64, Verdict)> {
    let sc = Scenario {
        seed,
        lead_in_s: quiet_s,
        lead_out_s: 5.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(620.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 15.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let audio = render(&sc).0;
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: RATE,
        mode: Mode::Multi { max_channels: 4 },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut check = TuneCheck::new("DL1ABC", 0.0);
    let mut freq = std::collections::BTreeMap::new();
    let mut out: Vec<(f64, Verdict)> = Vec::new();
    let mut ev = Vec::new();
    for (i, blk) in audio.chunks(800).enumerate() {
        e.push_audio(blk, &mut ev);
        for x in ev.drain(..) {
            match x {
                EngineEvent::ChannelOpened {
                    channel, freq_hz, ..
                } => {
                    freq.insert(channel, freq_hz);
                }
                EngineEvent::Char { channel, ch } => {
                    let off = freq.get(&channel).map_or(f64::NAN, |f| f - 600.0);
                    check.on_char(channel, off, &ch);
                }
                _ => {}
            }
        }
        let now = (i + 1) as f64 * 0.1;
        check.tick(now, false);
        let v = check.verdict();
        if out.last().is_none_or(|l| l.1 != v) {
            out.push((now, v));
        }
    }
    out
}

#[test]
fn the_right_station_is_confirmed_soon() {
    for seed in 1..=5 {
        let v = verdicts(seed, "CQ TEST DL1ABC DL1ABC TEST", 1.5);
        let (t, last) = v.last().unwrap();
        assert_eq!(*last, Verdict::Target, "{seed}: {v:?}");
        assert!(*t < 12.0, "{seed}: {v:?}");
        // `Unknown` may come first: ten seconds are over while the callsign is still being sent
        assert!(
            v.iter()
                .all(|x| !matches!(x.1, Verdict::Other(_) | Verdict::Silence)),
            "{seed}: {v:?}"
        );
    }
}

#[test]
fn a_station_with_a_similar_callsign_is_another_one() {
    for seed in 1..=5 {
        let v = verdicts(
            seed,
            "CQ TEST DL1ABD DL1ABD TEST CQ TEST DL1ABD DL1ABD TEST",
            1.5,
        );
        assert!(v.iter().all(|x| x.1 != Verdict::Target), "{seed}: {v:?}");
        assert_eq!(
            v.last().unwrap().1,
            Verdict::Other("DL1ABD".into()),
            "{seed}: {v:?}"
        );
    }
}

#[test]
fn nobody_on_the_frequency_is_silence() {
    for seed in 1..=5 {
        let mut v = verdicts(seed, "E", 14.0);
        v.retain(|x| x.0 < 14.0);
        assert_eq!(v.last().unwrap().1, Verdict::Silence, "{seed}: {v:?}");
        assert!((v.last().unwrap().0 - 10.0).abs() < 0.2, "{seed}: {v:?}");
    }
}

#[test]
fn a_station_that_starts_later_is_confirmed_then() {
    for (seed, quiet) in [(1, 6.0), (2, 8.0), (3, 13.0), (4, 20.0)] {
        let v = verdicts(seed, "CQ TEST DL1ABC DL1ABC TEST", quiet);
        assert_eq!(v.last().unwrap().1, Verdict::Target, "{seed}: {v:?}");
        assert_eq!(
            v.iter().any(|x| x.1 == Verdict::Silence),
            quiet > 11.0,
            "{seed}: {v:?}"
        );
    }
}

#[test]
fn a_slow_station_is_confirmed_and_one_that_is_answered_is_not() {
    for (seed, wpm) in [(1, 12.0), (2, 14.0), (3, 16.0), (4, 18.0), (5, 35.0)] {
        let v = verdicts_at(seed, "CQ CQ DE DL1ABC DL1ABC K", 1.5, wpm);
        assert_eq!(v.last().unwrap().1, Verdict::Target, "{wpm}: {v:?}");
        for text in [
            "DL1ABC DE S52X S52X K",
            "DL1ABC UR 599 599 K",
            "DL1ABC 5NN 15",
            "TU DL1ABC TEST S52X",
        ] {
            let v = verdicts_at(seed, text, 3.0, wpm);
            assert!(
                v.iter().all(|x| x.1 != Verdict::Target),
                "{wpm} {text}: {v:?}"
            );
        }
    }
}
