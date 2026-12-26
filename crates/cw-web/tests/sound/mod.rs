//! What the measurements of the waterfall's letters (`letters_sound`) and of its words (`lines_sound`) have in common: stations of the simulator and
//! the times of what they keyed.

use cw_core::rng::Rng;
use cw_core::token::{encode, token_str};
use cw_sim::fading::Fading;
use cw_sim::keying::{key_text, Fist};
use cw_sim::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::{Path, PathBuf};

/// The repository.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One transmission of a station.
pub struct Over {
    pub hz: f64,
    pub wpm: f64,
    pub snr_db: f64,
    pub at_s: f64,
    pub text: String,
}

/// A letter that was keyed.
pub struct Sent {
    pub hz: f64,
    #[allow(dead_code)] // only the measurement of the letters asks for it
    pub wpm: f64,
    pub text: &'static str,
    pub start: f64,
    pub end: f64,
}

/// The sound of `seconds` with these transmissions, and the letters in it. The hand is `fist` at the speed of the station.
pub fn render(seed: u64, seconds: f64, overs: &[Over], fist: &Fist) -> (Vec<f32>, Vec<Sent>) {
    let fist = |o: &Over| Fist {
        wpm: o.wpm,
        ..fist.clone()
    };
    let station = |o: &Over| Station {
        text: o.text.clone(),
        fist: fist(o),
        tx: TxParams::clean(o.hz),
        fading: Fading::None,
    };
    let silent = Over {
        hz: 600.0,
        wpm: 20.0,
        snr_db: 0.0,
        at_s: 0.0,
        text: String::new(),
    };
    let scenario = Scenario {
        seed,
        lead_in_s: 0.0,
        lead_out_s: 0.0,
        min_content_s: seconds,
        primary: station(&silent),
        callsigns: Vec::new(),
        snr_db: 0.0, // the level of a station is given against this one
        qrm: overs
            .iter()
            .map(|o| QrmStation {
                station: station(o),
                rel_db: o.snr_db,
                start_s: o.at_s,
            })
            .collect(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let mut sent = Vec::new();
    for (i, o) in overs.iter().enumerate() {
        let tokens = encode(&o.text).unwrap();
        // the draws of the station number `i` in `render`
        let mut draws = Rng::from_seed(seed).fork(100 + i as u64).fork(1);
        let keying = key_text(&tokens, &fist(o), &mut draws);
        sent.extend(keying.chars.iter().map(|c| Sent {
            hz: o.hz,
            wpm: o.wpm,
            text: token_str(c.token).unwrap(),
            start: o.at_s + c.t_start,
            end: o.at_s + c.t_end,
        }));
    }
    (render::render(&scenario).0, sent)
}
