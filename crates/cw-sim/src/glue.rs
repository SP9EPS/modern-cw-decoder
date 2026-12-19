//! The `glue-v1` suite (T14.19): are the word gaps around one-character words kept?
//!
//! One station, machine keying with the standard spacing (word gap 7 dits), a fixed tone, no
//! QRM, no fading. Each clip sends one transmission built from a template with a random callsign
//! from the callsign generator. The templates contain one-character words (`UP 2 ZL7DX`) except
//! the control `<CALL> DE <CALL2>`. The suite measures whether the decoder writes the space around
//! them. Own seed family ([`GLUE_SEED`]).
//! **FROZEN** (`crates/cw-sim/tests/frozen.rs`): a changed cell, seed rule or text rule means a
//! new suite with a new name.

use crate::fading::Fading;
use crate::keying::Fist;
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};

/// Seed base of the suite (own family; the others are `20_261_115` ... `_126` and `_130`).
pub const GLUE_SEED: u64 = 20_261_131;

/// Default number of clips per cell.
pub const GLUE_CLIPS: u32 = 50;

/// Keying speeds of the suite.
pub const GLUE_WPMS: [f64; 5] = [16.0, 20.0, 24.0, 28.0, 34.0];

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const GLUE_SNRS_DB: [f64; 3] = [20.0, 6.0, 0.0];

/// Noise after the text.
pub const GLUE_LEAD_OUT_S: f64 = 2.0;

/// The shape of the transmission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlueTemplate {
    /// `UP <d> <CALL>`, `<d>` a digit 1-9.
    UpDigit,
    /// `<CALL> <d>`, `<d>` a digit 1-9.
    CallDigit,
    /// `<CALL> 5NN <zone>`, zone 1-40 (one or two digits).
    CallZone,
    /// `R <CALL>`.
    RCall,
    /// `<CALL> K`.
    CallK,
    /// `<CALL> R 5NN`.
    CallR5nn,
    /// `<CALL> DE <CALL2>`: the control, only multi-character words.
    CallDeCall,
}

impl GlueTemplate {
    /// All templates in suite order.
    pub const ALL: [GlueTemplate; 7] = [
        GlueTemplate::UpDigit,
        GlueTemplate::CallDigit,
        GlueTemplate::CallZone,
        GlueTemplate::RCall,
        GlueTemplate::CallK,
        GlueTemplate::CallR5nn,
        GlueTemplate::CallDeCall,
    ];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            GlueTemplate::UpDigit => "up-d-call",
            GlueTemplate::CallDigit => "call-d",
            GlueTemplate::CallZone => "call-5nn-zone",
            GlueTemplate::RCall => "r-call",
            GlueTemplate::CallK => "call-k",
            GlueTemplate::CallR5nn => "call-r-5nn",
            GlueTemplate::CallDeCall => "call-de-call",
        }
    }
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct GlueCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `up-d-call-24wpm+6`.
    pub name: String,
    /// Shape of the transmission.
    pub template: GlueTemplate,
    /// Keying speed.
    pub wpm: f64,
    /// SNR in dB.
    pub snr_db: f64,
}

/// All cells in suite order: each template at each speed at each SNR.
pub fn glue_cells() -> Vec<GlueCell> {
    let mut v = Vec::new();
    for (ti, &template) in GlueTemplate::ALL.iter().enumerate() {
        for (wi, &wpm) in GLUE_WPMS.iter().enumerate() {
            for (si, &snr_db) in GLUE_SNRS_DB.iter().enumerate() {
                v.push(GlueCell {
                    id: (ti as u64 + 1) * 1000 + (wi as u64 + 1) * 100 + (si as u64 + 1) * 10,
                    name: format!("{}-{:.0}wpm{:+.0}", template.name(), wpm, snr_db),
                    template,
                    wpm,
                    snr_db,
                });
            }
        }
    }
    v
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `GLUE_SEED`, the cell's
/// `id` and the clip index only. `callsigns` lists the callsigns of the text in order.
pub fn glue_scenario(cell: &GlueCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(GLUE_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1131);
    let freq = rng.range(400.0, 900.0);
    let lead_in_s = rng.range(3.0, 6.0);
    let call = gen_callsign(&mut rng);
    let mut calls = vec![call.clone()];
    let text = match cell.template {
        GlueTemplate::UpDigit => format!("UP {} {call}", rng.int_range(1, 10)),
        GlueTemplate::CallDigit => format!("{call} {}", rng.int_range(1, 10)),
        GlueTemplate::CallZone => format!("{call} 5NN {}", rng.int_range(1, 41)),
        GlueTemplate::RCall => format!("R {call}"),
        GlueTemplate::CallK => format!("{call} K"),
        GlueTemplate::CallR5nn => format!("{call} R 5NN"),
        GlueTemplate::CallDeCall => {
            let mut second = gen_callsign(&mut rng);
            for _ in 0..20 {
                if second != call {
                    break;
                }
                second = gen_callsign(&mut rng);
            }
            calls.push(second.clone());
            format!("{call} DE {second}")
        }
    };
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s: GLUE_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text,
            fist: Fist::machine(cell.wpm),
            tx: TxParams::clean(freq),
            fading: Fading::None,
        },
        callsigns: calls,
        snr_db: cell.snr_db,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

/// Renders a clip (a convenience for the benchmark and the tests).
pub fn glue_clip(cell: &GlueCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = glue_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = glue_cells();
        assert_eq!(cells.len(), 7 * 5 * 3);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (105, 105));
        assert!(names.contains("up-d-call-24wpm+6") && names.contains("call-de-call-34wpm+0"));
    }

    #[test]
    fn texts_follow_the_templates() {
        for c in glue_cells() {
            for clip in 0..4 {
                let s = glue_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!((400.0..=900.0).contains(&s.primary.tx.freq_hz));
                assert!(s.qrm.is_empty() && s.qrn.is_empty() && s.carriers.is_empty());
                let t = &s.primary.text;
                let w: Vec<&str> = t.split(' ').collect();
                let call = &s.callsigns[0];
                match c.template {
                    GlueTemplate::UpDigit => {
                        assert!(w.len() == 3 && w[0] == "UP" && w[2] == call);
                        assert!(w[1].len() == 1 && ("1"..="9").contains(&w[1]), "{t}");
                    }
                    GlueTemplate::CallDigit => {
                        assert!(w.len() == 2 && w[0] == call);
                        assert!(w[1].len() == 1 && ("1"..="9").contains(&w[1]), "{t}");
                    }
                    GlueTemplate::CallZone => {
                        assert!(w.len() == 3 && w[0] == call && w[1] == "5NN");
                        let z: u32 = w[2].parse().unwrap_or(0);
                        assert!((1..=40).contains(&z), "{t}");
                    }
                    GlueTemplate::RCall => assert_eq!(t, &format!("R {call}")),
                    GlueTemplate::CallK => assert_eq!(t, &format!("{call} K")),
                    GlueTemplate::CallR5nn => assert_eq!(t, &format!("{call} R 5NN")),
                    GlueTemplate::CallDeCall => {
                        assert_eq!(s.callsigns.len(), 2);
                        assert_ne!(s.callsigns[0], s.callsigns[1]);
                        assert_eq!(t, &format!("{call} DE {}", s.callsigns[1]));
                    }
                }
            }
        }
    }

    #[test]
    fn the_word_gap_is_seven_dits_and_render_is_deterministic() {
        let c = glue_cells()
            .into_iter()
            .find(|c| c.name == "call-k-20wpm+20")
            .unwrap();
        let (s, a, l) = glue_clip(&c, 2);
        let n = s.callsigns[0].chars().count();
        let gap = l.chars[n].t_start - l.chars[n - 1].t_end;
        assert!((gap - 7.0 * 1.2 / 20.0).abs() < 1e-9, "{gap}");
        let (b, _) = render(&glue_scenario(&c, 2));
        assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert_ne!(glue_scenario(&c, 2), glue_scenario(&c, 3));
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in glue_cells() {
            for clip in 0..GLUE_CLIPS {
                assert!(seen.insert(glue_scenario(&c, clip).seed), "{}", c.name);
            }
        }
    }
}
