//! Mode "Band" on a synthetic scene (FUNC2.6): writes every event as text, so that the code before and after a change can be compared, and
//! measures what the ears of the Chaser cost next to the decoding (300 spots, steps of 0,1 s).
//!
//! `cargo run --release -p cw-iq --example ears_eval -- <seed> <max_tracks> <file>`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_iq::ears::BandEars;
use cw_iq::live::{LiveBand, LiveConfig};
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use cw_lang::chase::{ChaseBoard, Worth};
use cw_lang::reception::Spot;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::io::Write;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|x| x.parse().ok()).unwrap_or(1);
    let max_tracks: usize = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(32);
    let stations = (0..24u32)
        .map(|k| IqStation {
            text: format!(
                "CQ TEST DL{}A{} DL{}A{}",
                k % 10,
                (b'A' + k as u8) as char,
                k % 10,
                (b'A' + k as u8) as char
            ),
            wpm: 20.0 + f64::from(k % 8) * 2.0,
            offset_hz: -36_000.0 + f64::from(k) * 3_000.0,
            snr_db: 12.0 + f64::from((k * 7) % 16),
            start_s: 0.5 + f64::from(k) * 0.3,
            repeat_gap_s: Some(2.5),
            carrier: false,
        })
        .collect();
    let frames = render_iq(&IqScene {
        seed,
        sample_rate: 96_000,
        duration_s: 40.0,
        noise_dbfs: -50.0,
        stations,
    });
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let model = load_model(&root.join(DEFAULT_MODEL_DIR)).unwrap();
    let mut cfg = LiveConfig::new(96_000, Some(14_040_000.0));
    cfg.max_tracks = max_tracks;
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut events = Vec::new();
    let spots: Vec<Spot> = (0..300u32)
        .map(|k| Spot {
            call: format!("N{k}"),
            freq_khz: 14_000.0 + f64::from(k) * 0.3,
            t_s: 0.0,
            worth: Worth::Mult,
            by_others: true,
        })
        .collect();
    let mut ears = BandEars::new(Some(14_040_000.0));
    let mut chaser = ChaseBoard::new();
    let (mut decode_s, mut ears_s, mut choice_s) = (0.0, 0.0, 0.0);
    for b in frames.chunks(9_600) {
        let (t, from) = (Instant::now(), events.len());
        band.push(b, &mut events).unwrap();
        decode_s += t.elapsed().as_secs_f64();
        let t = Instant::now();
        events[from..].iter().for_each(|e| ears.apply(e));
        let looked = ears.observe(&band, false, &spots);
        let now = band.time_s();
        let stations = if looked {
            ears.stations(now, &spots, |_| true)
        } else {
            Vec::new()
        };
        ears_s += t.elapsed().as_secs_f64();
        if looked {
            let t = Instant::now();
            chaser.update(now, 0, &stations);
            choice_s += t.elapsed().as_secs_f64();
        }
    }
    let t = Instant::now();
    band.finish(&mut events).unwrap();
    decode_s += t.elapsed().as_secs_f64();
    if let Some(p) = a.get(3) {
        let mut f = std::io::BufWriter::new(std::fs::File::create(p).unwrap());
        for e in &events {
            writeln!(f, "{e:?}").unwrap();
        }
    }
    println!(
        "{} events, decoding {decode_s:.2} s, ears {ears_s:.3} s = {:.2} %, choice {choice_s:.3} s = {:.2} %",
        events.len(),
        100.0 * ears_s / decode_s,
        100.0 * choice_s / decode_s
    );
}
