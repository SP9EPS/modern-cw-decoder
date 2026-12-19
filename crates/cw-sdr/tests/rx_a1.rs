#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.5, measurement A1: the cost of the whole chain (converter + AGC + engine in `Fixed` mode) in percent of one core
//! at 96 kHz, and the delay the conversion adds. `cargo test -p cw-sdr --release --test rx_a1 -- --ignored --nocapture`.

use cw_engine::{DecoderKind, Engine, EngineConfig, Mode};
use cw_sdr::rx::SsbConverter;
use std::time::Instant;

#[test]
#[ignore]
fn measure() {
    for rate in [96_000u32, 192_000, 2_400_000] {
        let n = rate as usize * 20;
        let x: Vec<(f32, f32)> = (0..n)
            .map(|k| {
                let p = std::f64::consts::TAU * (400.0 * k as f64 / f64::from(rate)).fract();
                let on = (k / (rate as usize / 10)).is_multiple_of(2);
                let a = if on { 0.3 } else { 0.0 };
                (
                    (a * p.cos()) as f32 + 1e-3 * (((k * 7919) % 1000) as f32 / 1000.0 - 0.5),
                    (a * p.sin()) as f32,
                )
            })
            .collect();
        let mut c = SsbConverter::new(rate, 7_010_000.0, 7_009_700.0, true, 1.0).unwrap();
        let mut e = Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: Mode::Fixed { freq_hz: 700.0 },
            decoder: DecoderKind::Classic,
            afc: true,
            emit_spectrum: false,
            capture_features: false,
            context: None,
        })
        .unwrap();
        let (mut audio, mut ev) = (Vec::new(), Vec::new());
        let t0 = Instant::now();
        for b in x.chunks(8192) {
            c.process(b, &mut audio);
        }
        let t_conv = t0.elapsed().as_secs_f64();
        let t1 = Instant::now();
        for b in audio.chunks(4096) {
            e.push_audio(b, &mut ev);
        }
        let t_eng = t1.elapsed().as_secs_f64();
        println!(
            "A1 rate {rate}: converter {:.2} % of a core, engine {:.2} %, whole chain {:.2} %; conversion delay {:.1} ms",
            t_conv / 20.0 * 100.0,
            t_eng / 20.0 * 100.0,
            (t_conv + t_eng) / 20.0 * 100.0,
            c.delay_frames() / f64::from(rate) * 1000.0
        );
    }
}
