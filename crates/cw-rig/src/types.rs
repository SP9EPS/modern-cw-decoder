//! What every way to the radio gives: [`RigState`], [`RigMode`] and the trait [`RigClient`].

use crate::error::RigError;

/// The mode of the radio, as far as the program tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RigMode {
    /// CW.
    Cw,
    /// CW reverse (the other sideband).
    CwR,
    /// Upper sideband.
    Usb,
    /// Lower sideband.
    Lsb,
    /// Any other mode of the radio.
    Other,
}

/// The state of the radio at one reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigState {
    /// The frequency the radio shows, Hz.
    pub freq_hz: f64,
    /// The mode.
    pub mode: RigMode,
    /// Transmitting now; `None` when the radio does not say.
    pub ptt: Option<bool>,
}

/// A way to the radio.
pub trait RigClient {
    /// Reads the frequency, the mode and the transmit state.
    fn poll(&mut self) -> Result<RigState, RigError>;
    /// Sets the frequency of the VFO, Hz (within [`crate::FREQ_MIN_HZ`]..[`crate::FREQ_MAX_HZ`]).
    fn set_freq(&mut self, hz: f64) -> Result<(), RigError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(RigState);
    impl RigClient for Fixed {
        fn poll(&mut self) -> Result<RigState, RigError> {
            Ok(self.0)
        }
        fn set_freq(&mut self, hz: f64) -> Result<(), RigError> {
            self.0.freq_hz = hz;
            Ok(())
        }
    }

    #[test]
    fn a_client_can_be_used_through_the_trait() {
        let mut c: Box<dyn RigClient> = Box::new(Fixed(RigState {
            freq_hz: 7_030_000.0,
            mode: RigMode::Cw,
            ptt: Some(false),
        }));
        c.set_freq(7_040_000.0).unwrap();
        assert!((c.poll().unwrap().freq_hz - 7_040_000.0).abs() < 1e-9);
    }
}
