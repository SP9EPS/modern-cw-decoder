//! Writes the synthetic scenes of the web tests to `testdata/web/` (8 kHz, 16 bit, mono WAV).
//!
//!   cargo run -p cw-web --example web_clips -- testdata/web
//!
//! The scenes are the demo scenes of the desktop program (`crates/cw-app/src/demo.rs`: same texts,
//! speeds, gaps and seeds, so the web page shows what the window shows). They come from the
//! simulator, not from the band.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::Path;

const DEMO_SEED: u64 = 20_261_130;
const DEMO_FREQ_HZ: f64 = 600.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene {
    Ragchew,
    Contest,
    Weak,
    Dx,
    /// S&P as SP9XYZ: the CQ station's callsign is not read; it answers the operator (T38.11).
    SnpNoCall,
    /// As `SnpNoCall`, and the operator answers with `TU 5NN 15` in the same over (T38.11, the field stays 14).
    SnpNoCallTu,
    /// The pile-up's `CQ UP` with no DX callsign in it, a pause, then the caller (T38.12): the caller is not the run station.
    DxUp,
}

/// One transmission of a scene.
struct Segment {
    text: &'static str,
    wpm: f64,
    snr_db: f64,
    /// Silence after the transmission, seconds.
    gap_s: f64,
}

const fn seg(text: &'static str, wpm: f64, gap_s: f64) -> Segment {
    Segment {
        text,
        wpm,
        snr_db: 14.0,
        gap_s,
    }
}

fn segments(name: Scene) -> Vec<Segment> {
    match name {
        Scene::SnpNoCall => vec![
            seg("CQ TEST", 25.0, 1.8),
            seg("SP9XYZ", 25.0, 0.8),
            seg("SP9XYZ 5NN 14", 25.0, 4.0),
        ],
        Scene::DxUp => vec![
            seg("CQ UP", 25.0, 1.6),
            seg("DL1ABC 5NN 14", 25.0, 1.6),
            seg("TU 5NN 15", 25.0, 3.0),
        ],
        Scene::SnpNoCallTu => vec![
            seg("CQ TEST", 25.0, 1.8),
            seg("SP9XYZ", 25.0, 0.8),
            seg("SP9XYZ 5NN 14", 25.0, 1.0),
            seg("TU 5NN 15", 25.0, 4.0),
        ],
        Scene::Ragchew => vec![
            seg("CQ CQ DE DL1ABC DL1ABC K", 20.0, 5.0),
            seg("DL1ABC DE G3XYZ G3XYZ KN", 20.0, 4.5),
            seg(
                "G3XYZ DE DL1ABC GM OM TKS FER CALL UR RST 579 579 NAME HANS HANS QTH BERLIN HW CPY BK",
                20.0,
                5.5,
            ),
            seg(
                "DL1ABC DE G3XYZ R HANS TKS FB RST 599 599 NAME TOM TOM QTH LONDON BK",
                20.0,
                4.5,
            ),
            seg("R TOM FB UR RIG IS ICOM 7300 PWR 100W ANT DIPOLE WX SUNNY BK", 20.0, 5.0),
            seg("DL1ABC DE G3XYZ 73 ES CU AGN SK", 20.0, 4.0),
        ],
        Scene::Contest | Scene::Weak => vec![
            // CQ WW: DL and EA are CQ zone 14, OK and S5 zone 15. The one wrong zone of the scene is deliberate: DL1ABC sends 15 to
            // S52AB, so that the demo shows the zone warning
            seg("CQ TEST DL1ABC TEST", 30.0, 3.5),
            seg("OK1ABC", 30.0, 3.2),
            seg("OK1ABC 5NN 14", 30.0, 3.4),
            seg("R 5NN 15 TU", 30.0, 3.3),
            seg("CQ TEST DL1ABC TEST", 30.0, 3.5),
            seg("S52AB", 30.0, 3.2),
            seg("S52AB 5NN 15", 30.0, 3.4),
            seg("TU 5NN 15", 30.0, 3.3),
            seg("CQ TEST DL1ABC TEST", 30.0, 3.5),
            seg("EA3XYZ", 30.0, 3.2),
            seg("EA3XYZ 5NN 14", 30.0, 3.4),
            seg("R 5NN 14 TU", 30.0, 3.3),
        ],
        Scene::Dx => vec![
            seg("CQ DX CQ DX DE ZL7DX ZL7DX K", 24.0, 4.6),
            seg("UP 2 ZL7DX", 24.0, 4.6),
            seg("JA1ABC 5NN TU", 24.0, 4.6),
            seg("K3ABC 5NN", 24.0, 4.6),
            seg("DL5XX 5NN TU", 24.0, 4.6),
            seg("UP 2 ZL7DX", 24.0, 4.6),
            seg("SP9? ", 24.0, 4.6),
            seg("SP9XYZ 5NN", 24.0, 4.6),
            seg("TU", 24.0, 4.6),
        ],
    }
}

/// Renders a scene to 8 kHz mono samples; deterministic (fixed seeds). A noise-only lead-in of
/// five seconds comes first, each transmission is followed by its gap.
fn scene_audio(name: Scene) -> Vec<f32> {
    let mut out = Vec::new();
    // noise only first: the decoder needs a few seconds to lock on, and the first call must not
    // be cut off
    let mut texts: Vec<Option<&Segment>> = vec![None];
    let segs = segments(name);
    texts.extend(segs.iter().map(Some));
    for (i, seg) in texts.iter().enumerate() {
        let snr_shift = if name == Scene::Weak { -23.0 } else { 0.0 };
        let (text, wpm, snr_db, gap_s, min_s) = match seg {
            Some(s) => (s.text, s.wpm, s.snr_db + snr_shift, s.gap_s, 0.0),
            None => ("", 20.0, 14.0, 0.0, 5.0),
        };
        let sc = Scenario {
            seed: DEMO_SEED + i as u64,
            lead_in_s: 0.0,
            lead_out_s: gap_s,
            min_content_s: min_s,
            primary: Station {
                text: text.to_string(),
                fist: Fist::machine(wpm),
                tx: TxParams::clean(DEMO_FREQ_HZ),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db,
            qrm: Vec::new(),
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
        out.extend(samples);
    }
    out
}

fn write_wav(path: &Path, samples: &[f32]) {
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
    for &x in samples {
        b.extend(((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "testdata/web".into());
    // the tests need the first part of each scene only (keeps the files small)
    for (name, scene, limit_s) in [
        ("scene-ragchew-8k.wav", Scene::Ragchew, 90.0),
        ("scene-contest-8k.wav", Scene::Contest, 70.0),
        ("scene-dx-8k.wav", Scene::Dx, 100.0),
        ("scene-weak-8k.wav", Scene::Weak, 70.0),
        ("scene-snp-nocall-8k.wav", Scene::SnpNoCall, 30.0),
        ("scene-snp-nocall-tu-8k.wav", Scene::SnpNoCallTu, 30.0),
        ("scene-dxup-8k.wav", Scene::DxUp, 30.0),
    ] {
        let mut audio = scene_audio(scene);
        audio.truncate((limit_s * 8000.0) as usize);
        write_wav(&Path::new(&dir).join(name), &audio);
        println!("{name}: {:.1} s", audio.len() as f64 / 8000.0);
    }
}
