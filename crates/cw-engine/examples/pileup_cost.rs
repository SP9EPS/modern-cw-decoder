#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What reading the callers next to a DX station costs (FUNC3.3): percent of a core for the DX station alone and with the reader, on a
//! scene of 5 and of 40 callers. `cargo run --release -p cw-engine --example pileup_cost`; with a
//! folder as the argument it also writes the scenes there (`pileup-5.wav`, `pileup-40.wav`), for a measurement of the page.

use cw_engine::{DecoderKind, Engine, EngineConfig, Mode, PileupReader};
use cw_sim::dxpile::{dxpile_render, dxpile_scene};
use std::time::Instant;

fn main() {
    for callers in [5, 40] {
        let scene = dxpile_scene(callers, 1001);
        let audio = dxpile_render(&scene);
        let audio = &audio[..audio.len().min(60 * 8000)];
        if let Some(dir) = std::env::args().nth(1) {
            let path = std::path::Path::new(&dir).join(format!("pileup-{callers}.wav"));
            let mut r = cw_engine::Recorder::create_8k(&path, 8000).unwrap();
            r.write(audio).unwrap();
            r.finish().unwrap();
            println!("{}: DX {:.0} Hz", path.display(), scene.dx.freq_hz);
        }
        for on in [false, true] {
            let mut e = Engine::new(EngineConfig {
                rtty: None,
                sample_rate: 8000,
                mode: Mode::Fixed {
                    freq_hz: scene.dx.freq_hz,
                },
                decoder: DecoderKind::Neural {
                    model_dir: "models/cw-v1-s-v7".into(),
                },
                afc: true,
                emit_spectrum: true,
                capture_features: false,
                context: None,
            })
            .unwrap();
            let mut reader = None;
            PileupReader::sync(&mut reader, on, &e, 0.0).unwrap();
            let (mut events, mut words, mut open) = (Vec::new(), Vec::new(), 0);
            let t = Instant::now();
            for b in audio.chunks(800) {
                events.clear();
                e.push_audio(b, &mut events);
                if let Some(r) = &mut reader {
                    r.push_audio(b, &e, &mut words);
                    open = open.max(r.open_channels());
                }
            }
            let percent = 100.0 * t.elapsed().as_secs_f64() / (audio.len() as f64 / 8000.0);
            println!("{callers} callers, reader {on}: {percent:.1} % of a core, {open} channels, {} words", words.len());
        }
    }
}
