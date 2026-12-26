#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The data of the trial films of FUNC5.3: three simulated contacts, read by the default model, as `OUT/<name>.json` and
//! `OUT/<name>.wav` (the sound of the film without its end card), and `OUT/<name>.html`, the file that the program writes (FUNC5.5). `tools/web/render-film.mjs` makes the films of them.
//!
//! `cargo run --release -p cw-engine --example film_scenes -- OUT`

#[path = "../tests/common/scene.rs"]
#[allow(dead_code)]
mod scene;

use cw_engine::replay::{film_file, FilmFacts, FilmSound};
use scene::{dx, films, scene, sound, Scene, Sent, DX_HZ, ME, WPM};

const DX: &str = "VK0QRV";

fn trials() -> Vec<(&'static str, Scene)> {
    let caller = |text, hz, db, wpm, t0| Sent {
        text,
        hz,
        db,
        wpm,
        t0,
    };
    let alone = Scene {
        filter: Some((DX_HZ, 500.0)),
        ..scene(
            "the DX alone, a narrow filter",
            vec![
                dx("TU VK0QRV UP", 7.0),
                dx("SP9QSO 5NN", 16.2),
                dx("TU VK0QRV UP", 23.6),
            ],
            vec![(13.0, 15.2), (21.6, 23.2)],
            38.0,
        )
    };
    let pile = Scene {
        multi: true,
        ..scene(
            "the DX and a pile-up",
            vec![
                dx("TU UP", 6.0),
                dx("SP9QSO 5NN", 16.0),
                dx("TU VK0QRV UP", 23.4),
                caller("K1QRZ K1QRZ", 900.0, -4.0, 28.0, 9.0),
                caller("DL5QSL", 1150.0, -1.0, 25.0, 9.6),
                caller("OK1QRV OK1QRV", 1400.0, -6.0, 32.0, 8.6),
                caller("F6QTH F6QTH", 1650.0, -2.0, 30.0, 10.0),
                caller("G4QRN G4QRN", 1900.0, -5.0, 27.0, 8.8),
                caller("I2QSB I2QSB", 2150.0, 0.0, 33.0, 10.4),
                caller("EA4QSY", 2400.0, -3.0, 26.0, 9.2),
            ],
            vec![(21.4, 23.0)],
            38.0,
        )
    };
    let partial = scene(
        "a part of the callsign first",
        vec![
            dx("SP9?", 12.0),
            dx("SP9QSO 5NN", 18.8),
            dx("TU VK0QRV", 26.2),
        ],
        vec![(14.8, 17.6), (24.2, 25.8)],
        40.0,
    );
    vec![
        ("sam-dx", alone),
        ("pile-up", pile),
        ("najpierw-czesc", partial),
    ]
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("the output directory"));
    for (name, scene) in trials() {
        let mut made = films(&scene);
        assert_eq!(made.len(), 1, "{name}");
        let script = made.remove(0);
        let audio = sound(&scene);
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(out.join(format!("{name}.wav")), spec).unwrap();
        let mut kept = FilmSound::new(8000, 0.0);
        kept.restart(true);
        kept.push(&audio);
        let cut = kept.cut(&script).unwrap();
        cut.iter().for_each(|&x| wav.write_sample(x).unwrap());
        let facts = FilmFacts {
            partial: false,
            lang: "pl".into(),
            me: ME.into(),
            dx: DX.into(),
            band: "20 m".into(),
            when: "2026-12-23 17:42 UTC".into(),
        };
        let html = film_file(&facts, &script, &cut, None);
        std::fs::write(out.join(format!("{name}.html")), html).unwrap();
        wav.finalize().unwrap();
        let film = serde_json::json!({
            "v": 1, "me": ME, "dx": DX, "band": "20 m", "wpm": WPM, "when": "2026-12-23 17:42 UTC",
            "cuts": script.cuts(), "script": script,
        });
        std::fs::write(out.join(format!("{name}.json")), film.to_string()).unwrap();
        println!("{name}: {:.1} s", script.film_s);
    }
}
