//! The way back of the radio (FUNC2.13): where it stood before the operator sent it to a station of the queue, and the key that takes it
//! there again. Nothing here sets the radio by itself.

use std::time::Instant;

use crate::app::CwApp;
use crate::rig::{TuneRefusal, STATION_DRIFT_HZ, TARGET_SHOWN, TUNE_SPACING};
use crate::strings::{fill, s as txt};

/// The key of the way back.
pub const HOME_KEY: &str = "Ctrl+R";
/// A turn of the dial of at most this much after a jump is a correction on the station, not a new place, Hz.
pub const NEAR_HZ: f64 = 500.0;

/// The place to come back to in words, `None` while there is none.
pub(crate) fn home_text(khz: Option<&str>) -> String {
    format!("\u{21a9} {}", khz.unwrap_or("\u{2013}"))
}

/// The amateur band the radio listens to with its display at `freq_hz`; `None` outside the bands.
fn band_at(
    state: &cw_rig::RigState,
    freq_hz: f64,
    conv: &cw_rig::Convention,
) -> Option<&'static str> {
    let there = cw_rig::RigState { freq_hz, ..*state };
    let rf = cw_rig::audio_to_rf(&there, conv.pitch_hz, conv).ok()?;
    cw_iq::info::band_name(rf)
}

/// The place to come back to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Home {
    /// Its frequency on the display of the radio, Hz.
    pub hz: f64,
    /// Where the last jump ended, Hz.
    pub to_hz: f64,
    /// Where the radio last received, Hz: in split operation some radios give the frequency of the transmitter while they transmit.
    pub rx_hz: f64,
    /// When this place became the one to come back to.
    pub since: Instant,
}

/// The place to come back to after a jump from `from_hz` to `to_hz`: several jumps in a row keep the one before the first of them.
pub(crate) fn after_jump(old: Option<Home>, from_hz: f64, to_hz: f64) -> Option<Home> {
    match old {
        Some(h) if (from_hz - h.to_hz).abs() <= NEAR_HZ => Some(Home {
            to_hz,
            rx_hz: to_hz,
            ..h
        }),
        _ if (from_hz - to_hz).abs() <= STATION_DRIFT_HZ => old.map(|h| Home {
            to_hz,
            rx_hz: to_hz,
            ..h
        }),
        _ => Some(Home {
            hz: from_hz,
            to_hz,
            rx_hz: to_hz,
            since: Instant::now(),
        }),
    }
}

/// Takes in one reading of the radio and says whether `home` is over: the radio is back there, or the operator transmits while it listens elsewhere
/// than at the station of the last jump. The frequency read during a transmission says nothing: it can be the one of the other VFO.
fn is_over(home: &mut Home, state: &cw_rig::RigState) -> bool {
    let sends = state.ptt == Some(true);
    if !sends {
        home.rx_hz = state.freq_hz;
    }
    (home.rx_hz - home.hz).abs() <= STATION_DRIFT_HZ
        || (sends && (home.rx_hz - home.to_hz).abs() > NEAR_HZ)
}

impl CwApp {
    /// The radio went from `from_hz` to `to_hz` because the operator chose a station of the queue.
    pub(crate) fn note_jump(&mut self, from_hz: f64, to_hz: f64) {
        self.home = after_jump(self.home, from_hz, to_hz);
    }

    /// Once per frame: the radio that is back, also by hand, has nowhere to come back to; nor has one the operator transmits with at a new place
    /// (FUNC2.14).
    pub(crate) fn home_step(&mut self) {
        // a tuning that waits, or was not confirmed yet, says nothing of where the operator has settled
        if self.rig_pending.is_some() || self.rig_doubt.is_some() {
            return;
        }
        let Some(r) = self.radio_reading().filter(|r| !r.stale()) else {
            return;
        };
        if self.home.as_mut().is_some_and(|h| is_over(h, &r.state)) {
            self.home = None;
        }
    }

    /// The place to come back to as the window shows it in the area with the queue, kHz ([`CwApp::way_back_khz`]).
    pub(crate) fn home_khz(&self) -> Option<String> {
        let area = crate::run::radar_area(self.extra.workspace_kind());
        self.way_back_khz().filter(|_| area)
    }

    /// The place to come back to, kHz: with the tuning allowed, and on the band the radio is on.
    pub(crate) fn way_back_khz(&self) -> Option<String> {
        let h = self.home.filter(|_| self.extra.rig_tune)?;
        let r = self.radio_reading().filter(|r| !r.stale())?;
        (self.rig_connected() && self.on_band_of_radio(&r.state, h.hz))
            .then(|| crate::rig::khz_text(h.hz))
    }

    /// Whether the radio with its display at `hz` listens to the band it listens to now.
    fn on_band_of_radio(&self, state: &cw_rig::RigState, hz: f64) -> bool {
        let conv = self.radio_convention();
        let band = band_at(state, hz, &conv);
        band.is_some() && band == band_at(state, state.freq_hz, &conv)
    }

    /// The radio is back at `hz`: the window says so, and listens where the operator does.
    pub(crate) fn arrived_home(&mut self, hz: f64) {
        self.home = None;
        self.leave_radio();
        let qrg = fill(txt().rig_status_qrg, &[&crate::rig::khz_text(hz), ""]);
        let note = format!("\u{21a9} {}", qrg.trim_end());
        self.check_note = Some((note, crate::rig::NoteTone::Good, Instant::now()));
        // the dial of an SDR that follows the radio moves next, and its tones with it
        self.relisten = self.sdr_follows() && self.mode == crate::settings::ModeChoice::Single;
    }

    /// `Ctrl+R`: the radio goes back to where it stood before the jump. Only the key gets here, and the button of the card is the key; one press is
    /// at most one command. `shown` says whether the last frame drew the place, `queue` whether it drew the queue.
    pub(crate) fn rig_tune_back(&mut self, shown: bool, queue: bool) {
        // where there is no queue, nobody who has no place to come back to is told anything
        if self.rig_pending.is_some() || !(shown || queue) {
            return;
        }
        let plan = self.plan_back(shown);
        self.start_tune(plan, crate::rig::TuneKind::Back);
    }

    fn plan_back(&self, shown: bool) -> Result<crate::rig::TunePlan, TuneRefusal> {
        let r = crate::rig::ready(
            self.extra.rig_tune,
            self.rig_connected(),
            self.radio_reading(),
        )?;
        if self.rig_asked.is_some_and(|t| t.elapsed() < TUNE_SPACING) {
            return Err(TuneRefusal::TooSoon);
        }
        let home = self.home.ok_or(TuneRefusal::NoHome)?;
        if !self.on_band_of_radio(&r.state, home.hz) {
            return Err(TuneRefusal::HomeBand);
        }
        if !shown {
            return Err(TuneRefusal::HomeHidden);
        }
        if home.since.elapsed() < TARGET_SHOWN {
            return Err(TuneRefusal::JustChanged);
        }
        let mut plan = crate::rig::plan_to(&r.state, home.hz);
        if self.sdr_receiving() || self.band.is_some() {
            // the tones are the SDR's: they move with its dial, not with the radio
            plan.shift_audio_hz = 0.0;
        }
        Ok(plan)
    }

    /// Whether the button of the way back was clicked, just now and for the place that is still the one: a click is never kept for later.
    pub(crate) fn take_home_click(&mut self) -> bool {
        self.home_clicked.take().is_some_and(|(hz, at)| {
            at.elapsed() < TARGET_SHOWN && self.home.is_some_and(|h| (h.hz - hz).abs() < 1.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_in_a_row_keep_the_place_before_the_first_of_them() {
        let h = after_jump(None, 7_025_000.0, 7_058_000.0);
        assert!((h.unwrap().hz - 7_025_000.0).abs() < 1e-6);
        // the station was corrected by hand, then the next one
        let h = after_jump(h, 7_058_300.0, 7_011_000.0);
        assert!((h.unwrap().hz - 7_025_000.0).abs() < 1e-6);
        assert!((h.unwrap().to_hz - 7_011_000.0).abs() < 1e-6);
        // the operator went elsewhere by hand: that is the place now
        let h = after_jump(h, 7_040_000.0, 7_012_000.0);
        assert!((h.unwrap().hz - 7_040_000.0).abs() < 1e-6);
        // a station where the operator already is, is the last one now, and the place stays
        let near = after_jump(h, 7_020_000.0, 7_020_030.0).unwrap();
        assert!((near.hz - 7_040_000.0).abs() < 1e-6 && (near.to_hz - 7_020_030.0).abs() < 1e-6);
        // a jump to where the radio is, is none
        assert_eq!(after_jump(None, 7_025_000.0, 7_025_030.0), None);
    }

    #[test]
    fn own_transmission_at_a_new_place_ends_the_way_back() {
        let home = after_jump(None, 7_025_000.0, 7_058_000.0).unwrap();
        let mode = cw_rig::RigMode::Cw;
        // the radio receives at `rx`, then transmits and gives the frequency `tx`
        let over = |rx, tx| {
            let mut h = home;
            let state = |freq_hz, ptt| cw_rig::RigState { freq_hz, mode, ptt };
            assert!(!is_over(&mut h, &state(rx, Some(false))));
            assert!(!is_over(&mut h, &state(rx, None)));
            is_over(&mut h, &state(tx, Some(true)))
        };
        // the station of the jump is called, also after a turn of the dial, and in split operation
        assert!(!over(7_058_000.0, 7_058_000.0));
        assert!(!over(7_058_450.0, 7_058_450.0));
        assert!(!over(7_058_000.0, 7_060_000.0));
        assert!(!over(7_058_000.0, 7_025_000.0));
        // elsewhere: only a transmission says that the operator has settled there
        assert!(over(7_040_000.0, 7_040_000.0));
        assert!(over(7_025_300.0, 7_025_300.0));
        // back is back
        let back = cw_rig::RigState {
            freq_hz: 7_025_040.0,
            mode,
            ptt: Some(false),
        };
        assert!(is_over(&mut home.clone(), &back));
    }

    #[test]
    fn the_band_of_a_place_is_the_one_of_what_is_heard_there() {
        let state = cw_rig::RigState {
            freq_hz: 7_030_000.0,
            mode: cw_rig::RigMode::Cw,
            ptt: Some(false),
        };
        let conv = |display| cw_rig::Convention {
            display,
            pitch_hz: 600.0,
        };
        // the carrier stands just below the band, the signal is in it
        let carrier = conv(cw_rig::DisplayKind::Carrier);
        assert!(band_at(&state, 6_999_500.0, &carrier).is_some());
        assert_eq!(band_at(&state, 6_990_000.0, &carrier), None);
        let signal = conv(cw_rig::DisplayKind::Signal);
        assert_eq!(band_at(&state, 6_999_500.0, &signal), None);
        assert_ne!(
            band_at(&state, 14_030_000.0, &signal),
            band_at(&state, 7_030_000.0, &signal)
        );
        assert_eq!(home_text(Some("7025,0")), "\u{21a9} 7025,0");
        assert_eq!(home_text(None), "\u{21a9} \u{2013}");
    }
}
