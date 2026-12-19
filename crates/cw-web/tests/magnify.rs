#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! "Magic selection" on the page (M50, T50.7): the sound of a selection is the code of the program (`cw_stretch::magnify`, pinned here by a hash that the
//! page test `test-magnify.mjs` takes from the wasm too), and the re-reading by a session of its own reads the selection as the program's engine does
//! while the main session's output is the same bit for bit with or without it.

use cw_core::score::CerAccum;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};

fn station(text: &str, hz: f64) -> Station {
    Station {
        text: text.into(),
        fist: Fist::machine(18.0),
        tx: TxParams::clean(hz),
        fading: Fading::None,
    }
}

fn clip(seed: u64, text: &str) -> Vec<f32> {
    let sc = Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 1.0,
        min_content_s: 0.0,
        primary: station(text, 700.0),
        callsigns: vec![],
        snr_db: 15.0,
        qrm: vec![QrmStation {
            station: station("CQ TEST DE W1AW W1AW K CQ TEST", 820.0),
            rel_db: 0.0,
            start_s: 0.0,
        }],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc).0
}

/// What the worker of the page does: a session of its own at 8 kHz, in `fixed` mode at the middle of the band, fed in slices of one second; the
/// characters inside the selection.
fn reread(audio: &[f32], lead: usize, len: usize, centre: f64) -> (String, Vec<String>) {
    let cfg = format!(
        r#"{{"sample_rate":8000,"decoder":"classic","mode":"fixed","freq_hz":{centre},"tnc":false}}"#
    );
    let mut s = Session::new(&parse_config(&cfg).unwrap(), &Assets::default()).unwrap();
    let mut text = String::new();
    let mut all = Vec::new();
    let (a, b) = (
        lead as f64 / 8000.0 - 0.05,
        (lead + len) as f64 / 8000.0 + 0.05,
    );
    let mut take = |json: String| {
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        for e in v.as_array().unwrap() {
            if e["type"] == "char" {
                let t = e["time_s"].as_f64().unwrap();
                all.push(e["text"].as_str().unwrap().to_string());
                if (a..=b).contains(&t) {
                    text.push_str(e["text"].as_str().unwrap());
                }
            }
        }
    };
    for block in audio.chunks(8000) {
        take(s.push_audio(block));
    }
    take(s.finish());
    (text.split_whitespace().collect::<Vec<_>>().join(" "), all)
}

/// G5 (the page's way): the re-reading of a selection with a neighbour 120 Hz away is close to the text, CER at most 0.15 over 12 clips.
#[test]
fn g5_the_page_reads_a_selection_again() {
    let texts = [
        "CQ CQ DE DL1ABC DL1ABC K",
        "DL1ABC DE W7XYZ 599 14 K",
        "TEST DE JA1ZZZ JA1ZZZ",
        "W7XYZ 5NN 03 TU",
    ];
    let mut cer = CerAccum::default();
    for i in 0..12u64 {
        let text = texts[(i % 4) as usize];
        let audio = clip(100 + i, text);
        let lead = 8000;
        let len = audio.len() - lead - 4000;
        let (got, _) = reread(&audio, lead, len, 700.0);
        cer.add(text, &got);
    }
    assert!(cer.cer() <= 0.15, "CER {}", cer.cer());
}

/// G4: a second session reading the selection does not change what the first one gives (they share nothing).
#[test]
fn g4_the_main_reading_is_the_same_with_or_without_a_second_session() {
    let audio = clip(7, "CQ TEST DE DL1ABC K");
    let main = |with_second: bool| {
        let cfg =
            r#"{"sample_rate":8000,"decoder":"classic","mode":"fixed","freq_hz":700,"tnc":false}"#;
        let mut s = Session::new(&parse_config(cfg).unwrap(), &Assets::default()).unwrap();
        let mut out = Vec::new();
        for (i, b) in audio.chunks(2000).enumerate() {
            out.push(s.push_audio(b));
            if with_second && i == 4 {
                let _ = reread(&audio, 8000, 24000, 700.0);
            }
        }
        out.push(s.finish());
        out
    };
    assert_eq!(main(false), main(true));
}

/// The bits of the sound of a selection, from an input that needs no `sin` (an integer generator, so that the page and this test see the same samples);
/// the page test takes the same hash from the wasm.
#[test]
fn g1_the_sound_of_a_selection_is_pinned() {
    let x: Vec<f32> = (0..8000 * 3)
        .map(|i: u64| {
            let v = (i.wrapping_mul(1_103_515_245).wrapping_add(12_345)) % 2_147_483_648;
            (v as f64 / 2_147_483_648.0 - 0.5) as f32
        })
        .collect();
    let play = cw_stretch::magnify::render(&x, 2400, 8000 * 2, 650.0, 750.0, Some(600.0), 0.5).play;
    let mut h: u32 = 2_166_136_261;
    for v in &play {
        h = (h ^ v.to_bits()).wrapping_mul(16_777_619);
    }
    println!("RENDER_HASH {h} LEN {}", play.len());
    assert_eq!(play.len(), 32000);
    assert_eq!(h, PINNED);
}

const PINNED: u32 = 2_272_093_734;
