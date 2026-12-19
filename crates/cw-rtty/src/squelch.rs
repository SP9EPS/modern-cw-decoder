//! Squelch of the RTTY decoder (T36.20, SPEC §17.13): open while the energy of the two tones
//! stands out against a noise reference at the pair centre.

use crate::demod::DemodSample;

/// Squelch parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct SquelchConfig {
    /// Time constant of the energy averages, seconds. *(tuned)*
    pub tau_s: f64,
    /// Opens when the tone-to-reference ratio rises above this, dB. *(tuned)*
    pub open_db: f64,
    /// Closes when it falls below this, dB (hysteresis). *(tuned)*
    pub close_db: f64,
    /// A character is released only after the squelch stayed open this long past it; a closing
    /// within that time drops it (the garbage decoded while the squelch is still closing). *(tuned)*
    pub hold_s: f64,
}

impl Default for SquelchConfig {
    fn default() -> Self {
        SquelchConfig {
            tau_s: 0.15,
            open_db: 4.0,
            close_db: 2.0,
            hold_s: 0.5,
        }
    }
}

/// Squelch state.
#[derive(Clone, Debug)]
pub struct Squelch {
    cfg: SquelchConfig,
    alpha: f64,
    e_tones: f64,
    e_ref: f64,
    n: u64,
    open: bool,
}

impl Squelch {
    /// A closed squelch for demodulator samples at `fs_bb`.
    pub fn new(cfg: SquelchConfig, fs_bb: f64) -> Self {
        let alpha = 1.0 / (cfg.tau_s * fs_bb).max(1.0);
        Squelch {
            cfg,
            alpha,
            e_tones: 0.0,
            e_ref: 0.0,
            n: 0,
            open: false,
        }
    }

    /// Tone-to-reference ratio, dB: `10 log10(E[a_m² + a_s²] / (2 E[a_ref²]))`; about 0 dB in noise.
    pub fn ratio_db(&self) -> f64 {
        10.0 * (self.e_tones / (2.0 * self.e_ref).max(1e-30))
            .max(1e-30)
            .log10()
    }

    /// True while open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Consumes one sample; returns whether the squelch is open after it.
    pub fn update(&mut self, s: &DemodSample) -> bool {
        let t = f64::from(s.a[0]).powi(2) + f64::from(s.a[1]).powi(2);
        let r = f64::from(s.a_ref).powi(2);
        self.n += 1;
        // running mean at the start, then exponential
        let step = self.alpha.max(1.0 / self.n as f64);
        self.e_tones += step * (t - self.e_tones);
        self.e_ref += step * (r - self.e_ref);
        let db = self.ratio_db();
        if self.open {
            if db < self.cfg.close_db {
                self.open = false;
            }
        } else if db > self.cfg.open_db {
            self.open = true;
        }
        self.open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RttyConfig;
    use crate::demod::{Decision, Demod, Front};
    use cw_sim::rtty::{render, RttyScenario};

    fn opens(audio: &[f32]) -> Vec<bool> {
        let mut dm = Demod::new(&RttyConfig::default(), Front::Spec7, Decision::Plain).unwrap();
        let mut sq = Squelch::new(SquelchConfig::default(), dm.fs_bb());
        let mut out = Vec::new();
        dm.process_with(audio, |s, _| out.push(sq.update(s)));
        out
    }

    #[test]
    fn closed_on_noise_open_on_signal() {
        let mut rng = cw_core::rng::Rng::from_seed(3);
        let sigma = cw_sim::noise::awgn_sigma(0.1, -6.0);
        let noise: Vec<f32> = (0..80_000).map(|_| (sigma * rng.normal()) as f32).collect();
        let o = opens(&noise);
        let open_share = o.iter().filter(|&&x| x).count() as f64 / o.len() as f64;
        assert!(open_share < 0.02, "{open_share}");
        let mut sc = RttyScenario::clean(&"CQ TEST SP9ABC 599 15 ".repeat(6), 4);
        sc.snr_db = Some(-6.0);
        let (audio, _) = render(&sc).unwrap();
        let o = opens(&audio);
        let late = &o[o.len() / 5..];
        let open_share = late.iter().filter(|&&x| x).count() as f64 / late.len() as f64;
        assert!(open_share > 0.95, "{open_share}");
    }

    #[test]
    fn hysteresis() {
        let mut sq = Squelch::new(SquelchConfig::default(), 500.0);
        let s = |a: f32, r: f32| DemodSample {
            t_s: 0.0,
            a: [a, a],
            a_ref: r,
            llr: 0.0,
        };
        for _ in 0..2000 {
            sq.update(&s(1.0, 1.0));
        }
        assert!(!sq.is_open() && sq.ratio_db().abs() < 0.1);
        for _ in 0..2000 {
            sq.update(&s(2.0, 1.0));
        }
        assert!(sq.is_open());
        // 2 dB: below open, above close: stays open
        for _ in 0..2000 {
            sq.update(&s(1.26, 1.0));
        }
        assert!(sq.is_open());
        for _ in 0..2000 {
            sq.update(&s(1.0, 1.0));
        }
        assert!(!sq.is_open());
    }
}
