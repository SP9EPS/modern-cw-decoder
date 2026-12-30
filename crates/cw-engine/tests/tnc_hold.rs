#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.43b: a word that the sink holds for the logger goes out in one piece at any speed, also with the long digit of a callsign (`AsciiLineSink::set_speed`).

use cw_engine::text_sink::{finish_line, write_event, write_tick, AsciiLineSink};
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;

/// `0` is the longest digit: at 20 WPM it alone takes 1.14 s and is told only at its end.
const TEXTS: [&str; 2] = ["CQ CQ DE DL1ABC DL1ABC K", "CQ CQ DE DL0ABC DL0ABC K"];

/// What the port gets, one piece for each write, each with the stream time of the write; and the time of the last letter.
fn pieces(text: &str, wpm: f64, status_every: usize) -> (Vec<(f64, String)>, f64) {
    let (audio, _) = render(&Scenario {
        seed: 3,
        lead_in_s: 2.0,
        lead_out_s: 6.0,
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
    });
    let model_dir =
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("models/cw-v1-s-v7");
    let mut engine = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural { model_dir },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut sink = AsciiLineSink::new();
    sink.hold_words(true);
    let (mut out, mut ev, mut last_letter) = (Vec::new(), Vec::new(), 0.0);
    let mut put = |t: f64, bytes: Vec<u8>| {
        if !bytes.is_empty() {
            out.push((t, String::from_utf8(bytes).unwrap()));
        }
    };
    for (i, block) in audio.chunks(800).enumerate() {
        engine.push_audio(block, &mut ev);
        let t = engine.stream_time_s();
        for e in ev.drain(..) {
            if let EngineEvent::Char { ch, .. } = &e {
                last_letter = ch.time_s;
            }
            let mut bytes = Vec::new();
            write_event(&mut sink, &e, &mut bytes).unwrap();
            put(t, bytes);
        }
        // the page does this after each block of 0.1 s, the program with each `Status` of its thread, every 0.5 s
        if i % status_every == 0 {
            sink.set_speed(engine.channels_shown().iter().find_map(|c| c.wpm));
            let mut bytes = Vec::new();
            write_tick(&mut sink, t, &mut bytes).unwrap();
            put(t, bytes);
        }
    }
    let mut bytes = Vec::new();
    finish_line(&mut sink, &mut bytes).unwrap();
    put(engine.stream_time_s(), bytes);
    (out, last_letter)
}

#[test]
fn each_word_goes_out_in_one_piece_at_any_speed() {
    let mut split = Vec::new();
    for (text, wpm, every) in TEXTS.into_iter().flat_map(|t| {
        [12.0, 16.0, 20.0, 25.0, 35.0]
            .into_iter()
            .flat_map(move |w| [(t, w, 1), (t, w, 5)])
    }) {
        let (got, last_letter) = pieces(text, wpm, every);
        let all: String = got.iter().map(|p| p.1.as_str()).collect();
        assert_eq!(all.trim(), text, "{wpm} WPM");
        // a piece that goes on with a word of the piece before has no space at the seam
        let whole = got.windows(2).all(|w| {
            let (a, b) = (&w[0].1, &w[1].1);
            a.ends_with([' ', '\n']) || b.starts_with([' ', '\r'])
        });
        if !whole {
            split.push((text, wpm, every, got.clone()));
        }
        let (at, _) = got.iter().rev().find(|p| p.1.contains('K')).unwrap();
        if wpm == 20.0 {
            assert!(
                at - last_letter <= 2.5,
                "{every}: {:.2} s after the letter",
                at - last_letter
            );
        }
    }
    assert!(split.is_empty(), "{split:?}");
}
