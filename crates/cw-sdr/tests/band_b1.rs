#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.6, measurement B1 (baseline): the cost per second of stream of the parts of mode "Band" (the wide spectrum and the
//! detector, and a per-track converter + decoder) on synthetic scenes of 32 busy stations at 96, 192 and 384 kS/s, one thread.
//! `cargo test -p cw-sdr --release --test band_b1 -- --ignored --nocapture`.

use cw_iq::ddc::Ddc;
use cw_iq::detect::WideDetector;
use cw_iq::spectrum::{WideSpectrum, USABLE_FRACTION};
use cw_iq::trackdec::{load_model, TrackDecoder, TRACK_PITCH_HZ, TRACK_WIDTH_HZ};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::path::Path;
use std::time::Instant;

fn scene(rate: u32, n: usize, secs: f64) -> IqScene {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let stations = (0..n)
        .map(|k| IqStation {
            text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
            wpm: 18.0 + (k % 7) as f64 * 3.0,
            offset_hz: -30_000.0 + k as f64 * (60_000.0 / n as f64) + 137.0,
            snr_db: 14.0,
            start_s: 0.2 * (k % 5) as f64,
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect();
    IqScene {
        seed: 7,
        sample_rate: rate,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations,
    }
}

#[test]
#[ignore]
fn measure() {
    let model = load_model(Path::new("../../models/cw-v1-s-v6")).unwrap();
    let secs = 20.0;
    for rate in [96_000u32, 192_000, 384_000] {
        let sc = scene(rate, 32, secs);
        let iq = render_iq(&sc);
        // (1) spectrum + detector
        let mut spec = WideSpectrum::new(rate).unwrap();
        let fs = f64::from(rate);
        let mut det = WideDetector::new(fs, spec.n, spec.hop, USABLE_FRACTION * fs);
        spec.restart(0);
        let t0 = Instant::now();
        for b in iq.chunks(1 << 17) {
            spec.process(b, &mut |start, row| det.push_row(start, row));
        }
        let t_scan = t0.elapsed().as_secs_f64();
        let live = det.live_confirmed();
        let found = det.finish().len() + live;
        // (2) one converter + decoder per station
        let (mut t_ddc, mut t_dec, mut chars) = (0.0, 0.0, 0usize);
        for st in &sc.stations {
            let mut ddc =
                Ddc::new(rate, st.offset_hz, TRACK_PITCH_HZ, TRACK_WIDTH_HZ, 30.0).unwrap();
            let mut dec = TrackDecoder::new(model.clone()).unwrap();
            let mut audio = Vec::new();
            for b in iq.chunks(1 << 15) {
                audio.clear();
                let t = Instant::now();
                ddc.process(b, &mut audio);
                t_ddc += t.elapsed().as_secs_f64();
                let t = Instant::now();
                dec.push(&audio);
                t_dec += t.elapsed().as_secs_f64();
            }
            dec.finish();
            chars += dec.n_chars();
        }
        println!(
            "B1 rate {rate}: scan {:.1} % of a core; 32 x (converter {:.1} %, decoder {:.1} %); total {:.1} %; tracks found {found}, chars {chars}; memory iq {} MB",
            t_scan / secs * 100.0,
            t_ddc / secs * 100.0,
            t_dec / secs * 100.0,
            (t_scan + t_ddc + t_dec) / secs * 100.0,
            iq.len() * 8 / 1_000_000
        );
    }
}
