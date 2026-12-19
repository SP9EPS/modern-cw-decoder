//! Scene description and labels (T1.6).

use crate::error::SimError;
use crate::fading::Fading;
use crate::keying::{CharSpan, Fist, Mark};
use crate::noise::{Carrier, Qrn};
use crate::noise_lib::NoiseSource;
use crate::rx::RxParams;
use crate::tx::TxParams;
use serde::{Deserialize, Serialize};

/// One transmitting station.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    /// Text to send (parsed leniently into tokens).
    pub text: String,
    /// Operator keying style.
    pub fist: Fist,
    /// Transmitter parameters.
    pub tx: TxParams,
    /// Fading of this station's signal.
    pub fading: Fading,
}

/// An interfering station.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QrmStation {
    /// The station itself.
    pub station: Station,
    /// Level relative to the primary station in dB.
    pub rel_db: f64,
    /// Start time relative to clip start (may be negative).
    pub start_s: f64,
}

/// Full description of a simulated clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    /// Root seed of all random streams.
    pub seed: u64,
    /// Silence before the primary station starts.
    pub lead_in_s: f64,
    /// Silence after the primary station ends.
    pub lead_out_s: f64,
    /// Content lasts at least this long (for empty text).
    pub min_content_s: f64,
    /// The wanted station.
    pub primary: Station,
    /// Callsigns contained in `primary.text` (for scoring).
    pub callsigns: Vec<String>,
    /// SNR in a 2500 Hz band (SPEC §5).
    pub snr_db: f64,
    /// Interfering stations.
    pub qrm: Vec<QrmStation>,
    /// Impulsive noise sources.
    pub qrn: Vec<Qrn>,
    /// Steady interfering carriers.
    pub carriers: Vec<Carrier>,
    /// Receiver model.
    pub rx: RxParams,
    /// Decoder tuning error to apply (used by gen-train/bench).
    pub tune_err_hz: f64,
    /// Where the noise comes from (T17.5); left out of the JSON for the default `Awgn`.
    #[serde(default, skip_serializing_if = "NoiseSource::is_awgn")]
    pub noise: NoiseSource,
}

/// Ground truth for a rendered clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Labels {
    /// Normalised primary text.
    pub text: String,
    /// Primary tokens.
    pub tokens: Vec<u8>,
    /// Character spans, relative to clip start.
    pub chars: Vec<CharSpan>,
    /// Key-down intervals, relative to clip start.
    pub marks: Vec<Mark>,
    /// Clip duration in seconds.
    pub duration_s: f64,
    /// The scenario that produced the clip.
    pub scenario: Scenario,
}

/// Longest clip `Scenario::validate` accepts, in seconds.
pub const MAX_CLIP_S: f64 = 3600.0;

impl Scenario {
    /// Check that parameters are finite and sensible, so `render` cannot panic or
    /// allocate absurd buffers. Call it on scenarios that come from outside.
    pub fn validate(&self) -> Result<(), SimError> {
        let bad = |m: &str| Err(SimError::Invalid(m.to_string()));
        let ok = |v: f64| v.is_finite();
        if !(ok(self.lead_in_s) && ok(self.lead_out_s) && ok(self.min_content_s)) {
            return bad("lead_in_s, lead_out_s and min_content_s must be finite");
        }
        if self.lead_in_s < 0.0 || self.lead_out_s < 0.0 || self.min_content_s < 0.0 {
            return bad("lead_in_s, lead_out_s and min_content_s must be >= 0");
        }
        if self.lead_in_s + self.lead_out_s + self.min_content_s > MAX_CLIP_S {
            return bad("clip too long");
        }
        if !ok(self.snr_db) || !ok(self.tune_err_hz) {
            return bad("snr_db and tune_err_hz must be finite");
        }
        let stations = std::iter::once(&self.primary).chain(self.qrm.iter().map(|q| &q.station));
        for st in stations {
            if !(ok(st.fist.wpm) && st.fist.wpm > 0.0 && st.fist.wpm < 1000.0) {
                return bad("wpm must be in (0, 1000)");
            }
            if !(ok(st.tx.freq_hz) && st.tx.freq_hz > 0.0 && st.tx.freq_hz < 4000.0) {
                return bad("freq_hz must be in (0, 4000)");
            }
            if st.tx.chirp_hz != 0.0 && (st.tx.chirp_tau_ms.is_nan() || st.tx.chirp_tau_ms <= 0.0) {
                return bad("chirp_tau_ms must be > 0 when chirp_hz != 0");
            }
        }
        if self.qrm.iter().any(|q| !ok(q.start_s) || !ok(q.rel_db)) {
            return bad("qrm start_s and rel_db must be finite");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::dist::{sample_scenario, ScenarioDist};

    #[test]
    fn validate_accepts_presets_and_rejects_bad() {
        let mut s = sample_scenario(&ScenarioDist::train_v1(), 1);
        assert!(s.validate().is_ok());
        s.primary.fist.wpm = 0.0;
        assert!(s.validate().is_err());
        s.primary.fist.wpm = 20.0;
        s.lead_in_s = f64::INFINITY;
        assert!(s.validate().is_err());
        s.lead_in_s = -1.0;
        assert!(s.validate().is_err());
        s.lead_in_s = 1.0;
        s.snr_db = f64::NAN;
        assert!(s.validate().is_err());
        s.snr_db = 10.0;
        s.primary.tx.freq_hz = 5000.0;
        assert!(s.validate().is_err());
    }
}
