//! Generates clips like `cw-cli gen --text` but with a chosen length of silence after the text
//! (T21.15, latency of the word feed; the lead in grows by 0.05 s per clip, so the clips cover
//! every phase of the 0.5 s tick grid): `cargo run --release -p cw-web --example gen_tail --
//! <out dir> <text> <wpm> <snr> <first seed> <count> <lead out s>`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_sim::wav::write_wav_i16;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (out, text) = (Path::new(&a[1]), &a[2]);
    let (wpm, snr) = (a[3].parse::<f64>().unwrap(), a[4].parse::<f64>().unwrap());
    let (seed0, count) = (a[5].parse::<u64>().unwrap(), a[6].parse::<u64>().unwrap());
    let tail = a[7].parse::<f64>().unwrap();
    std::fs::create_dir_all(out).unwrap();
    for i in 0..count {
        let seed = seed0 + i;
        let sc = Scenario {
            seed,
            lead_in_s: 1.0 + 0.05 * i as f64,
            lead_out_s: tail,
            min_content_s: 0.0,
            primary: Station {
                text: text.clone(),
                fist: Fist::machine(wpm),
                tx: TxParams::clean(600.0),
                fading: Fading::None,
            },
            callsigns: vec![],
            snr_db: snr,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        sc.validate().unwrap();
        let (audio, _) = render(&sc);
        write_wav_i16(&out.join(format!("clip-{seed:06}.wav")), &audio, 8000).unwrap();
    }
}
