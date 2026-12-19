#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The run filter of single-dash characters through the engine (T31.1): legitimate text with `T`
//! passes unchanged and a run of 40 `T` is cut, for the classic and the neural decoder.

use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_engine::run_filter::RUN_MAX_T;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;

fn scenario(text: &str, wpm: f64) -> Scenario {
    Scenario {
        seed: 1,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 25.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

fn decoder(neural: bool) -> DecoderKind {
    if neural {
        DecoderKind::Neural {
            model_dir: std::path::PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../models/cw-v1-s-v6"
            )),
        }
    } else {
        DecoderKind::Classic
    }
}

fn decode(text: &str, wpm: f64, neural: bool) -> String {
    let (audio, _) = render(&scenario(text, wpm));
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: decoder(neural),
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut ev = Vec::new();
    e.push_audio(&audio, &mut ev);
    e.finish(&mut ev);
    let chars: Vec<DecodedChar> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Char { ch, .. } => Some(ch.clone()),
            _ => None,
        })
        .collect();
    chars_to_string(&chars).trim().to_string()
}

const LEGIT: [&str; 6] = [
    "CQ TU TEST",
    "CQ TT2 DE SP9ABC",
    "CQ 5NN TTT1 K",
    "CQ ET TEST",
    "CQ TTTTT K",
    "CQ UR 5NN TU",
];

#[test]
fn legitimate_text_is_unchanged_classic() {
    for text in LEGIT {
        assert_eq!(decode(text, 20.0, false), text, "{text}");
    }
}

#[test]
fn legitimate_text_is_unchanged_neural() {
    // the model sometimes drops a word space of a clean clip (also without the filter, which
    // never touches a space outside a run of six `T`), so the comparison ignores spaces
    let squeeze = |s: &str| s.replace(' ', "");
    for text in LEGIT {
        assert_eq!(squeeze(&decode(text, 20.0, true)), squeeze(text), "{text}");
    }
}

#[test]
fn run_of_forty_t_is_cut_classic_and_neural() {
    let text = format!("CQ {} K", "T".repeat(40));
    for neural in [false, true] {
        let got = decode(&text, 20.0, neural);
        let longest = got
            .split(|c: char| c != 'T')
            .map(str::len)
            .max()
            .unwrap_or(0);
        assert!(
            longest < RUN_MAX_T,
            "neural={neural}: longest run {longest} in {got:?}"
        );
        assert!(got.starts_with("CQ "), "neural={neural}: {got:?}");
    }
}
