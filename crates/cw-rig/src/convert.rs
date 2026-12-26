//! The conversion between the tone of a signal in the audio (what the waterfall shows) and the radio frequency (T40.3), and the
//! frequency the radio must be set to so that a signal lands on the listening tone (the pitch).
//!
//! A radio's display is one of two things ([`DisplayKind`]): the frequency of the signal heard at the pitch tone (`Signal`: most new radios in
//! CW), or the carrier / BFO frequency (`Carrier`: the dial of a sideband radio, an old CW radio). In CW the signal at radio frequency `f`
//! gives the audio tone `a = d + (f - qrg)` (USB-like sideband; CW-R and LSB: `a = d - (f - qrg)`), where `d` is the pitch for `Signal`
//! in CW and CW-R, and 0 otherwise (the carrier is at tone 0). So `f = qrg + s * (a - d)` with `s = +1` for CW and USB, `-1` for CW-R and LSB.

use crate::error::RigError;
use crate::types::{RigMode, RigState};
use crate::{FREQ_MAX_HZ, FREQ_MIN_HZ};

/// What the display of the radio shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayKind {
    /// The frequency of the signal heard at the pitch tone (the carrier lies a pitch away).
    Signal,
    /// The carrier (BFO) frequency: a signal at the dial frequency has the tone 0.
    Carrier,
}

/// How the tone and the radio frequency relate for the radio at hand (settings "Radio").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Convention {
    /// What the display shows.
    pub display: DisplayKind,
    /// The pitch of the listening tone, Hz (the tone a station is tuned to).
    pub pitch_hz: f64,
}

/// The sign of the tone against the radio frequency and the tone `d` of a signal at the displayed frequency.
pub(crate) fn rule(mode: RigMode, conv: &Convention) -> Result<(f64, f64), RigError> {
    match mode {
        RigMode::Cw => Ok((
            1.0,
            if conv.display == DisplayKind::Signal {
                conv.pitch_hz
            } else {
                0.0
            },
        )),
        RigMode::CwR => Ok((
            -1.0,
            if conv.display == DisplayKind::Signal {
                conv.pitch_hz
            } else {
                0.0
            },
        )),
        RigMode::Usb => Ok((1.0, 0.0)),
        RigMode::Lsb => Ok((-1.0, 0.0)),
        RigMode::Other => Err(RigError::UnsupportedMode),
    }
}

fn in_range(f: f64) -> Result<f64, RigError> {
    if f.is_finite() && (FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&f) {
        Ok(f)
    } else {
        Err(RigError::OutOfRange)
    }
}

/// The radio frequency of a signal at tone `audio_hz`, for the radio in `state`.
pub fn audio_to_rf(state: &RigState, audio_hz: f64, conv: &Convention) -> Result<f64, RigError> {
    let (s, d) = rule(state.mode, conv)?;
    in_range(state.freq_hz + s * (audio_hz - d))
}

/// The frequency to set the radio to so that the signal now at tone `audio_hz` lands at the pitch tone.
pub fn tune_target(state: &RigState, audio_hz: f64, conv: &Convention) -> Result<f64, RigError> {
    let (s, d) = rule(state.mode, conv)?;
    let f = audio_to_rf(state, audio_hz, conv)?;
    in_range(f - s * (conv.pitch_hz - d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(mode: RigMode, qrg: f64) -> RigState {
        RigState {
            freq_hz: qrg,
            mode,
            ptt: Some(false),
        }
    }
    const SIG: Convention = Convention {
        display: DisplayKind::Signal,
        pitch_hz: 600.0,
    };
    const CAR: Convention = Convention {
        display: DisplayKind::Carrier,
        pitch_hz: 600.0,
    };

    #[test]
    fn the_signal_display_puts_the_station_at_the_pitch_on_the_displayed_frequency() {
        // CW: the display shows the signal heard at 600 Hz; a signal at 700 Hz is 100 Hz above, at 500 Hz 100 Hz below
        let s = st(RigMode::Cw, 7_030_000.0);
        assert!((audio_to_rf(&s, 600.0, &SIG).unwrap() - 7_030_000.0).abs() < 0.01);
        assert!((audio_to_rf(&s, 700.0, &SIG).unwrap() - 7_030_100.0).abs() < 0.01);
        assert!((audio_to_rf(&s, 500.0, &SIG).unwrap() - 7_029_900.0).abs() < 0.01);
        // CW-R: the tone rises as the signal frequency falls
        let r = st(RigMode::CwR, 7_030_000.0);
        assert!((audio_to_rf(&r, 700.0, &SIG).unwrap() - 7_029_900.0).abs() < 0.01);
        assert!((audio_to_rf(&r, 500.0, &SIG).unwrap() - 7_030_100.0).abs() < 0.01);
    }

    #[test]
    fn the_carrier_display_has_the_signal_at_the_dial_at_tone_zero() {
        let s = st(RigMode::Cw, 7_030_000.0);
        assert!((audio_to_rf(&s, 600.0, &CAR).unwrap() - 7_030_600.0).abs() < 0.01);
        let r = st(RigMode::CwR, 7_030_000.0);
        assert!((audio_to_rf(&r, 600.0, &CAR).unwrap() - 7_029_400.0).abs() < 0.01);
        let u = st(RigMode::Usb, 7_100_000.0);
        assert!((audio_to_rf(&u, 1500.0, &CAR).unwrap() - 7_101_500.0).abs() < 0.01);
        let l = st(RigMode::Lsb, 7_100_000.0);
        assert!((audio_to_rf(&l, 1500.0, &SIG).unwrap() - 7_098_500.0).abs() < 0.01);
    }

    #[test]
    fn tuning_puts_the_station_at_the_pitch_in_every_mode_and_convention() {
        for conv in [SIG, CAR] {
            for mode in [RigMode::Cw, RigMode::CwR, RigMode::Usb, RigMode::Lsb] {
                for a in [350.0, 600.0, 812.5, 1400.0] {
                    let s = st(mode, 14_025_000.0);
                    let f = audio_to_rf(&s, a, &conv).unwrap();
                    let target = tune_target(&s, a, &conv).unwrap();
                    // after the radio is at `target`, the same signal has the pitch as its tone
                    let after = st(mode, target);
                    let tone_after = {
                        let (sgn, d) = rule(mode, &conv).unwrap();
                        d + sgn * (f - target)
                    };
                    assert!(
                        (tone_after - conv.pitch_hz).abs() < 0.01,
                        "{mode:?} {conv:?} {a}: {tone_after}"
                    );
                    // and the conversion is its own inverse: the pitch tone on the new frequency is `f`
                    assert!((audio_to_rf(&after, conv.pitch_hz, &conv).unwrap() - f).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn a_signal_at_the_pitch_does_not_change_the_frequency_with_the_signal_display() {
        for mode in [RigMode::Cw, RigMode::CwR] {
            let s = st(mode, 7_030_000.0);
            assert!((tune_target(&s, 600.0, &SIG).unwrap() - 7_030_000.0).abs() < 0.01);
        }
        // a signal 100 Hz above the pitch in CW moves the radio 100 Hz up
        let s = st(RigMode::Cw, 7_030_000.0);
        assert!((tune_target(&s, 700.0, &SIG).unwrap() - 7_030_100.0).abs() < 0.01);
    }

    #[test]
    fn other_modes_and_results_out_of_range_are_refused() {
        let o = st(RigMode::Other, 7_030_000.0);
        assert_eq!(audio_to_rf(&o, 600.0, &SIG), Err(RigError::UnsupportedMode));
        assert_eq!(tune_target(&o, 600.0, &SIG), Err(RigError::UnsupportedMode));
        let edge = st(RigMode::Cw, 100_050.0);
        assert_eq!(audio_to_rf(&edge, 0.0, &CAR).map(|_| ()), Ok(()));
        assert_eq!(tune_target(&edge, 0.0, &CAR), Err(RigError::OutOfRange));
        let nan = st(RigMode::Cw, f64::NAN);
        assert_eq!(audio_to_rf(&nan, 600.0, &SIG), Err(RigError::OutOfRange));
    }
}
