#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Speed report accuracy (T14.9): clean machine keying, fixed channel, known speeds.

use cw_classic::decoder::ClassicDecoder;
use cw_core::decoder::{ChannelDecoder, DecodedChar};
use cw_dsp::channel::Channel;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;

const TEXT: &str = "CQ TEST SP9ABC SP9ABC TEST CQ TEST SP9ABC K";

fn scenario(wpm: f64, snr_db: f64, seed: u64) -> Scenario {
    Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 1.0,
        min_content_s: 0.0,
        primary: Station {
            text: TEXT.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(700.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

fn final_wpm(sc: &Scenario) -> f64 {
    let (audio, _) = render(sc);
    let mut ch = Channel::new(700.0, false);
    let mut frames = Vec::new();
    ch.process(&audio, &mut frames);
    let mut dec = ClassicDecoder::new();
    let mut out: Vec<DecodedChar> = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        dec.push_frame(i as u64, f, &mut out);
    }
    dec.flush(&mut out);
    f64::from(dec.wpm().unwrap())
}

#[test]
fn clean_machine_keying_within_five_percent() {
    for wpm in [12.0, 20.0, 28.0, 36.0, 45.0] {
        for seed in 1..=3 {
            let est = final_wpm(&scenario(wpm, 15.0, seed));
            let ratio = est / wpm;
            assert!(
                (0.95..=1.05).contains(&ratio),
                "{wpm} WPM seed {seed}: estimated {est:.2} ({ratio:.3})"
            );
        }
    }
}
