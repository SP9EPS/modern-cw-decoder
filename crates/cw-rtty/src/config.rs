//! Decoder configuration and the decoded character (SPEC §17).

use crate::error::RttyError;
use cw_core::decoder::DecodedChar;
use cw_core::ita2::{is_line_break, N_CODES};
use cw_core::token::SPACE;

/// Default baud rate (SPEC §17.1).
pub const RTTY_BAUD: f64 = 45.45;
/// Default shift (SPEC §17.1).
pub const RTTY_SHIFT_HZ: f64 = 170.0;
/// Default centre of the tone pair (SPEC §17.1).
pub const RTTY_CENTER_HZ: f64 = 2210.0;

/// Lowest accepted centre of the tone pair, Hz (checked by [`RttyConfig::validate`]).
pub const RTTY_CENTER_MIN_HZ: f64 = 200.0;
/// Highest accepted centre of the tone pair, Hz.
pub const RTTY_CENTER_MAX_HZ: f64 = 3800.0;
/// Lowest accepted shift, Hz.
pub const RTTY_SHIFT_MIN_HZ: f64 = 50.0;
/// Highest accepted shift, Hz. Above [`crate::demod::NARROW_SHIFT_MAX_HZ`] (the channel of SPEC §7 passes
/// about ±94 Hz flat) the receiver uses the wide front end (425 and 850 Hz shifts, K3 of 2026-11-30).
pub const RTTY_SHIFT_MAX_HZ: f64 = 900.0;
/// Margin kept between the outer tone of a wide shift and 0 Hz or the Nyquist frequency, Hz.
pub const RTTY_TONE_MARGIN_HZ: f64 = 100.0;
/// Lowest accepted baud rate.
pub const RTTY_BAUD_MIN: f64 = 20.0;
/// Highest accepted baud rate.
pub const RTTY_BAUD_MAX: f64 = 100.0;

/// What the decoder listens to.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RttyConfig {
    /// Centre of the tone pair in the audio, Hz.
    pub center_hz: f64,
    /// Mark–space distance, Hz.
    pub shift_hz: f64,
    /// Baud rate.
    pub baud: f64,
    /// Mark is the upper tone (SPEC §17.5).
    pub reverse: bool,
    /// Unshift on space (SPEC §17.4).
    pub usos: bool,
}

impl Default for RttyConfig {
    fn default() -> Self {
        RttyConfig {
            center_hz: RTTY_CENTER_HZ,
            shift_hz: RTTY_SHIFT_HZ,
            baud: RTTY_BAUD,
            reverse: false,
            usos: true,
        }
    }
}

impl RttyConfig {
    /// Checks the ranges the decoder supports: centre 200–3800 Hz, shift 50–900 Hz (above 240 Hz both tones
    /// must also lie within 100–3900 Hz), baud 20–100.
    pub fn validate(&self) -> Result<(), RttyError> {
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && v >= lo && v <= hi;
        if !ok(self.center_hz, RTTY_CENTER_MIN_HZ, RTTY_CENTER_MAX_HZ) {
            return Err(RttyError::Config(format!("centre {} Hz", self.center_hz)));
        }
        if !ok(self.shift_hz, RTTY_SHIFT_MIN_HZ, RTTY_SHIFT_MAX_HZ) {
            return Err(RttyError::Config(format!("shift {} Hz", self.shift_hz)));
        }
        let half = self.shift_hz / 2.0;
        if self.shift_hz > crate::demod::NARROW_SHIFT_MAX_HZ
            && (self.center_hz - half < RTTY_TONE_MARGIN_HZ
                || self.center_hz + half > 4000.0 - RTTY_TONE_MARGIN_HZ)
        {
            return Err(RttyError::Config(format!(
                "tones {}..{} Hz",
                self.center_hz - half,
                self.center_hz + half
            )));
        }
        if !ok(self.baud, RTTY_BAUD_MIN, RTTY_BAUD_MAX) {
            return Err(RttyError::Config(format!("baud {}", self.baud)));
        }
        Ok(())
    }

    /// Moves the centre the least that keeps both tones within 100–3900 Hz and the centre within 200–3800 Hz, for
    /// every shift (the clamp of [`RttyConfig::repaired`]). Call after changing the shift or the centre.
    pub fn fit_center(&mut self) {
        let half = self.shift_hz / 2.0;
        let lo = (RTTY_TONE_MARGIN_HZ + half).max(RTTY_CENTER_MIN_HZ);
        let hi = (4000.0 - RTTY_TONE_MARGIN_HZ - half).min(RTTY_CENTER_MAX_HZ);
        if lo <= hi {
            self.center_hz = self.center_hz.clamp(lo, hi);
        }
    }

    /// Audio frequency of the mark tone, Hz: the lower tone for the normal polarity, the upper one when reversed.
    /// The programs show and tune by this tone (as MMTTY does); the centre stays the internal quantity (SPEC §17.1).
    pub fn mark_hz(&self) -> f64 {
        self.center_hz + self.mark_bb_hz()
    }

    /// Audio frequency of the space tone, Hz (the other tone of the pair).
    pub fn space_hz(&self) -> f64 {
        self.center_hz - self.mark_bb_hz()
    }

    /// True when both tones lie within 100–3900 Hz (`RTTY_TONE_MARGIN_HZ` from 0 and from 4000 Hz). The UI rejects
    /// every change for which this is false, for the narrow shifts too.
    pub fn tones_in_band(&self) -> bool {
        let lo = self.mark_hz().min(self.space_hz());
        let hi = self.mark_hz().max(self.space_hz());
        lo >= RTTY_TONE_MARGIN_HZ && hi <= 4000.0 - RTTY_TONE_MARGIN_HZ
    }

    /// True when [`RttyConfig::validate`] passes and both tones are in band: the condition of a tuning change
    /// that the UI accepts.
    pub fn tuning_ok(&self) -> bool {
        self.validate().is_ok() && self.tones_in_band()
    }

    /// The centre that puts the mark tone at `mark_hz` for this shift and polarity.
    pub fn center_for_mark(&self, mark_hz: f64) -> f64 {
        mark_hz - self.mark_bb_hz()
    }

    /// The configuration with the mark tone moved to `mark_hz` (shift and polarity kept), or `None` when
    /// that would put a tone outside 100–3900 Hz or the centre outside its range. Nothing is clamped.
    pub fn with_mark(&self, mark_hz: f64) -> Option<RttyConfig> {
        let next = RttyConfig {
            center_hz: self.center_for_mark(mark_hz),
            ..self.clone()
        };
        (mark_hz.is_finite() && next.tuning_ok()).then_some(next)
    }

    /// The configuration with both tones moved so that the centre is `center_hz`, or `None` when a tone would
    /// leave 100–3900 Hz (wheel and arrow keys step both tones together).
    pub fn with_center(&self, center_hz: f64) -> Option<RttyConfig> {
        let next = RttyConfig {
            center_hz,
            ..self.clone()
        };
        (center_hz.is_finite() && next.tuning_ok()).then_some(next)
    }

    /// The configuration with another shift and the mark tone where it was (the space tone moves: decision 3 of review
    /// loop 8, the station is tuned by its mark), or `None` when a tone would leave 100–3900 Hz.
    pub fn with_shift(&self, shift_hz: f64) -> Option<RttyConfig> {
        let mark = self.mark_hz();
        let mut next = RttyConfig {
            shift_hz,
            ..self.clone()
        };
        next.center_hz = next.center_for_mark(mark);
        (shift_hz.is_finite() && next.tuning_ok()).then_some(next)
    }

    /// Another shift with the mark tone kept where it can be: like [`RttyConfig::with_shift`], and when a tone of the new pair
    /// would leave the band the centre is fitted and the mark moves (the shift buttons do that and say so).
    pub fn with_shift_fitted(&self, shift_hz: f64) -> RttyConfig {
        let mark = self.mark_hz();
        let mut next = RttyConfig {
            shift_hz,
            ..self.clone()
        };
        next.center_hz = next.center_for_mark(mark);
        next.fit_center();
        next
    }

    /// Repairs a stored pair that does not pass [`RttyConfig::tuning_ok`] without touching shift, rate or
    /// polarity: the centre is fitted into the range (200–3800 Hz and both tones in band). A value that is not a
    /// number or is out of its range (shift, rate) falls back to the default of that one value only.
    pub fn repaired(&self) -> RttyConfig {
        let mut c = self.clone();
        if !c.center_hz.is_finite() {
            c.center_hz = RTTY_CENTER_HZ;
        }
        if !c.shift_hz.is_finite()
            || c.shift_hz < RTTY_SHIFT_MIN_HZ
            || c.shift_hz > RTTY_SHIFT_MAX_HZ
        {
            c.shift_hz = RTTY_SHIFT_HZ;
        }
        if !c.baud.is_finite() || c.baud < RTTY_BAUD_MIN || c.baud > RTTY_BAUD_MAX {
            c.baud = RTTY_BAUD;
        }
        let half = c.shift_hz / 2.0;
        let lo = (RTTY_TONE_MARGIN_HZ + half).max(RTTY_CENTER_MIN_HZ);
        let hi = (4000.0 - RTTY_TONE_MARGIN_HZ - half).min(RTTY_CENTER_MAX_HZ);
        c.center_hz = c.center_hz.clamp(lo, hi);
        c
    }

    /// Baseband frequency of the mark tone after mixing at the centre, Hz.
    pub fn mark_bb_hz(&self) -> f64 {
        if self.reverse {
            self.shift_hz / 2.0
        } else {
            -self.shift_hz / 2.0
        }
    }
}

/// One received 5-bit character.
#[derive(Clone, Debug, PartialEq)]
pub struct RttyChar {
    /// Stream time of the start bit's leading edge (audio time, delays removed), seconds.
    pub time_s: f64,
    /// Log-likelihood ratios of the data bits `b1..b5` (positive = mark).
    pub llr: [f32; 5],
    /// LLR of the start bit (should be negative) and of the stop bit (should be positive).
    pub frame_llr: (f32, f32),
    /// Natural-log probability of each of the 32 codes (independent bits).
    pub code_logp: [f32; N_CODES],
    /// The most probable code.
    pub code: u8,
    /// Token produced by the hard decoder, if any (shift codes, NUL and dropped characters give none).
    pub token: Option<u8>,
    /// Probability of the most probable code.
    pub confidence: f32,
}

impl RttyChar {
    /// The character as a [`DecodedChar`] (only when it produced a token). A carriage return or line
    /// feed (SPEC §17.4) gives the space token with `line_break` set.
    pub fn decoded(&self) -> Option<DecodedChar> {
        self.token.map(|t| {
            if is_line_break(self.code) && t == SPACE {
                DecodedChar::line_break(self.time_s, self.confidence)
            } else {
                DecodedChar::new(t, self.time_s, self.confidence)
            }
        })
    }
}

/// Natural-log probabilities of the 32 codes from five bit LLRs (bit `i` of the code = `b(i+1)`).
pub fn code_logp(llr: &[f32; 5]) -> [f32; N_CODES] {
    // log p(mark) = -ln(1 + e^-l), log p(space) = -ln(1 + e^l)
    let lp = |l: f32, mark: bool| -> f32 {
        let x = if mark { -l } else { l };
        -(x.max(0.0) + (-x.abs()).exp().ln_1p())
    };
    let mut out = [0.0f32; N_CODES];
    for (c, o) in out.iter_mut().enumerate() {
        *o = llr
            .iter()
            .enumerate()
            .map(|(i, &l)| lp(l, (c >> i) & 1 == 1))
            .sum();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_range_constants_are_the_edges_of_validate() {
        let at = |c: f64, sh: f64, b: f64| {
            RttyConfig {
                center_hz: c,
                shift_hz: sh,
                baud: b,
                ..RttyConfig::default()
            }
            .validate()
            .is_ok()
        };
        let (c, sh, b) = (RTTY_CENTER_MIN_HZ, RTTY_SHIFT_MIN_HZ, RTTY_BAUD_MIN);
        assert!(at(c, sh, b));
        assert!(!at(c - 1.0, sh, b) && !at(c, sh - 1.0, b) && !at(c, sh, b - 1.0));
        // the highest centre with a narrow shift, the widest shift at the default centre
        let (c, sh, b) = (RTTY_CENTER_MAX_HZ, RTTY_SHIFT_HZ, RTTY_BAUD_MAX);
        assert!(at(c, sh, b));
        assert!(!at(c + 1.0, sh, b) && !at(c, sh, b + 1.0));
        let (c, sh) = (RTTY_CENTER_HZ, RTTY_SHIFT_MAX_HZ);
        assert!(at(c, sh, b) && !at(c, sh + 1.0, b));
    }

    #[test]
    fn mark_is_the_lower_tone_for_nor_and_the_upper_one_for_rev() {
        let nor = RttyConfig::default();
        assert!((nor.mark_hz() - 2125.0).abs() < 1e-9 && (nor.space_hz() - 2295.0).abs() < 1e-9);
        let rev = RttyConfig {
            reverse: true,
            ..RttyConfig::default()
        };
        assert!((rev.mark_hz() - 2295.0).abs() < 1e-9 && (rev.space_hz() - 2125.0).abs() < 1e-9);
        // the mark at a click: the centre follows, for both polarities
        let c = nor.with_mark(1000.0).expect("in band");
        assert!((c.mark_hz() - 1000.0).abs() < 1e-9 && (c.center_hz - 1085.0).abs() < 1e-9);
        let c = rev.with_mark(1000.0).expect("in band");
        assert!((c.mark_hz() - 1000.0).abs() < 1e-9 && (c.center_hz - 915.0).abs() < 1e-9);
    }

    #[test]
    fn a_change_that_puts_a_tone_out_of_band_is_rejected_not_clamped() {
        let wide = RttyConfig {
            shift_hz: 850.0,
            ..RttyConfig::default()
        };
        // an 850 Hz click at 3700 Hz: the space tone would be at 4550 Hz
        assert!(wide.with_mark(3700.0).is_none());
        assert!(wide.with_mark(3050.0).is_some() && wide.with_mark(3051.0).is_none());
        assert!(wide.with_mark(99.0).is_none() && wide.with_mark(100.0).is_some());
        assert!(wide.with_center(3476.0).is_none() && wide.with_center(3475.0).is_some());
        assert!(wide.with_center(f64::NAN).is_none() && wide.with_mark(f64::NAN).is_none());
        // a wider shift at an edge centre
        let edge = RttyConfig {
            center_hz: 3800.0,
            ..RttyConfig::default()
        };
        assert!(edge.with_shift(850.0).is_none() && edge.with_shift(150.0).is_some());
        // a change of shift keeps the mark tone: the space tone moves
        let base = RttyConfig::default();
        for shift in [85.0, 170.0, 425.0, 850.0] {
            let next = base.with_shift(shift).expect("fits");
            assert!((next.mark_hz() - base.mark_hz()).abs() < 1e-9, "{shift}");
            assert!(
                (next.space_hz() - base.mark_hz()).abs() > shift - 1e-9,
                "{shift}"
            );
            assert!(((next.space_hz() - next.mark_hz()).abs() - shift).abs() < 1e-9);
        }
        let rev = RttyConfig {
            reverse: true,
            ..RttyConfig::default()
        };
        let next = rev.with_shift(425.0).expect("fits");
        assert!(
            (next.mark_hz() - rev.mark_hz()).abs() < 1e-9,
            "reversed too"
        );
        // the fitted form moves the mark only when the pair would not fit
        let fitted = edge.with_shift_fitted(850.0);
        assert!(fitted.tuning_ok() && (fitted.mark_hz() - edge.mark_hz()).abs() > 1.0);
        let free = base.with_shift_fitted(425.0);
        assert!((free.mark_hz() - base.mark_hz()).abs() < 1e-9);
        // a narrow shift is bound by the tones too
        let narrow = RttyConfig {
            shift_hz: 240.0,
            center_hz: 200.0,
            ..RttyConfig::default()
        };
        assert!(!narrow.tones_in_band() && !narrow.tuning_ok());
    }

    #[test]
    fn a_stored_pair_out_of_band_is_repaired_keeping_shift_rate_and_polarity() {
        let stored = RttyConfig {
            center_hz: 3800.0,
            shift_hz: 850.0,
            baud: 50.0,
            reverse: true,
            usos: false,
        };
        let r = stored.repaired();
        assert!(r.tuning_ok());
        assert!((r.center_hz - 3475.0).abs() < 1e-9);
        assert!(
            (r.shift_hz - 850.0).abs() < 1e-9
                && (r.baud - 50.0).abs() < 1e-9
                && r.reverse
                && !r.usos
        );
        // a good pair is not touched
        let good = RttyConfig::default();
        let kept = good.repaired();
        assert!((kept.center_hz - good.center_hz).abs() < 1e-9);
        assert!((kept.shift_hz - good.shift_hz).abs() < 1e-9);
        assert!((kept.baud - good.baud).abs() < 1e-9);
        assert!(kept.reverse == good.reverse && kept.usos == good.usos);
        // a value that is not a number falls back alone
        let bad = RttyConfig {
            shift_hz: f64::NAN,
            baud: 75.0,
            ..RttyConfig::default()
        };
        let r = bad.repaired();
        assert!(
            r.tuning_ok()
                && (r.baud - 75.0).abs() < 1e-9
                && (r.shift_hz - RTTY_SHIFT_HZ).abs() < 1e-9
        );
    }

    #[test]
    fn fit_center_keeps_the_wide_tones_inside() {
        let mut c = RttyConfig {
            center_hz: 3800.0,
            shift_hz: 850.0,
            ..RttyConfig::default()
        };
        assert!(c.validate().is_err());
        c.fit_center();
        assert!((c.center_hz - 3475.0).abs() < 1e-9 && c.validate().is_ok());
        c.center_hz = 200.0;
        c.fit_center();
        assert!((c.center_hz - 525.0).abs() < 1e-9 && c.validate().is_ok());
        // a narrow shift leaves the centre alone
        let mut n = RttyConfig {
            center_hz: 3800.0,
            ..RttyConfig::default()
        };
        n.fit_center();
        assert!((n.center_hz - 3800.0).abs() < 1e-9);
    }

    #[test]
    fn fit_center_fits_a_narrow_preset_at_the_band_edge() {
        // mark 3715 Hz at 170 Hz is legal (centre 3800); the 240 Hz preset must pull the centre in
        let mut c = RttyConfig {
            center_hz: 3800.0,
            shift_hz: 240.0,
            ..RttyConfig::default()
        };
        assert!(!c.tuning_ok());
        c.fit_center();
        assert!(c.tuning_ok());
        assert!((c.center_hz - 3780.0).abs() < 1e-9);
        let mut c = RttyConfig {
            center_hz: 200.0,
            shift_hz: 240.0,
            ..RttyConfig::default()
        };
        c.fit_center();
        assert!(c.tuning_ok() && (c.center_hz - 220.0).abs() < 1e-9);
    }

    #[test]
    fn default_is_valid_and_mark_is_lower() {
        let c = RttyConfig::default();
        assert!(c.validate().is_ok());
        assert!((c.mark_bb_hz() + 85.0).abs() < 1e-9);
        let r = RttyConfig {
            reverse: true,
            ..c.clone()
        };
        assert!((r.mark_bb_hz() - 85.0).abs() < 1e-9);
        for bad in [
            RttyConfig {
                shift_hz: 1000.0,
                ..c.clone()
            },
            // 850 Hz shift: the space tone would pass 3900 Hz
            RttyConfig {
                center_hz: 3600.0,
                shift_hz: 850.0,
                ..c.clone()
            },
            RttyConfig {
                baud: 0.0,
                ..c.clone()
            },
            RttyConfig {
                center_hz: f64::NAN,
                ..c.clone()
            },
        ] {
            assert!(bad.validate().is_err());
        }
    }

    #[test]
    fn code_probabilities_sum_to_one() {
        let llr = [3.0, -2.0, 0.5, -0.1, 8.0];
        let lp = code_logp(&llr);
        let s: f64 = lp.iter().map(|&v| f64::from(v).exp()).sum();
        assert!((s - 1.0).abs() < 1e-4);
        // most probable code: bits 1,0,1,0,1 = 1 + 4 + 16
        let best = (0..32).max_by(|&a, &b| lp[a].total_cmp(&lp[b])).unwrap();
        assert_eq!(best, 21);
        // a huge LLR does not overflow
        let lp = code_logp(&[200.0, -200.0, 200.0, -200.0, 200.0]);
        assert!(lp[21].abs() < 1e-6 && lp[0] < -100.0);
    }

    #[test]
    fn decoded_char_only_with_token() {
        let mut c = RttyChar {
            time_s: 1.0,
            llr: [0.0; 5],
            frame_llr: (-1.0, 1.0),
            code_logp: [0.0; N_CODES],
            code: 31,
            token: None,
            confidence: 0.9,
        };
        assert!(c.decoded().is_none());
        c.token = Some(2);
        assert_eq!(c.decoded().unwrap().token, 2);
        assert!(!c.decoded().unwrap().line_break);
    }

    #[test]
    fn cr_and_lf_are_spaces_that_break_the_line() {
        let mk = |code: u8, token: u8| RttyChar {
            time_s: 2.0,
            llr: [0.0; 5],
            frame_llr: (-1.0, 1.0),
            code_logp: [0.0; N_CODES],
            code,
            token: Some(token),
            confidence: 0.9,
        };
        for code in [2u8, 8] {
            let d = mk(code, SPACE).decoded().unwrap();
            assert_eq!(d.token, SPACE);
            assert!(d.line_break);
        }
        // a plain space (code 4) and a letter do not
        assert!(!mk(4, SPACE).decoded().unwrap().line_break);
        assert!(!mk(3, 6).decoded().unwrap().line_break);
    }
}
