//! A scene of four stations at different tones, speeds and strengths for the screenshots of the "Stations" card of the Learn area (T49.8).
//! `cargo run --release -p cw-web --example stations_scene -- <out.wav> [seconds]` writes an 8 kHz 16-bit mono WAV (the program and the page
//! open it like any file). The stations: 600 Hz 12 WPM (strong), 750 Hz 20 WPM (a little weaker), 900 Hz 38 WPM (strong), 1100 Hz 15 WPM (weak).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::rng::Rng;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::textgen::gen_text_for_duration;
use cw_sim::tx::TxParams;
use std::path::Path;

fn station(rng: &mut Rng, tone: f64, wpm: f64, secs: f64) -> Station {
    let msg = gen_text_for_duration(&[1.0; 8], wpm, secs * 0.8, secs, rng);
    Station {
        text: msg.text,
        fist: Fist::machine(wpm),
        tx: TxParams::clean(tone),
        fading: Fading::None,
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = a.get(1).expect("usage: stations_scene <out.wav> [seconds]");
    let secs: f64 = a.get(2).map_or(45.0, |s| s.parse().unwrap());
    let mut rng = Rng::from_seed(4908);
    let primary = station(&mut rng, 600.0, 12.0, secs);
    let qrm = [
        (750.0, 20.0, -4.0),
        (900.0, 38.0, 0.0),
        (1100.0, 15.0, -13.0),
    ]
    .into_iter()
    .map(|(tone, wpm, rel_db)| QrmStation {
        station: station(&mut rng, tone, wpm, secs),
        rel_db,
        start_s: 0.5,
    })
    .collect();
    let sc = Scenario {
        seed: 4908,
        lead_in_s: 0.5,
        lead_out_s: 1.0,
        min_content_s: 0.0,
        primary,
        callsigns: Vec::new(),
        snr_db: 16.0,
        qrm,
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams {
            filter: None,
            agc: None,
            out_rms_dbfs: Some(-20.0),
        },
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let (samples, _) = render(&sc);
    let n = samples.len() as u32;
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + 2 * n).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(8000u32.to_le_bytes());
    b.extend(16_000u32.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((2 * n).to_le_bytes());
    for &x in &samples {
        b.extend(((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    std::fs::write(Path::new(out), b).unwrap();
    println!("{out}: {:.1} s", samples.len() as f64 / 8000.0);
}
