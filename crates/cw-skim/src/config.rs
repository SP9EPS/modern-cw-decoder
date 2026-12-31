use crate::error::SkimError;
use cw_iq::ddc::check_decoding_rate;
use cw_iq::trackdec::TrackContext;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The default budget of decoders of the whole set (the number measured in T44.17).
pub const MAX_TRACKS: usize = 226;
/// The default number of threads beside the calling one.
pub const DEFAULT_WORKERS: usize = 2;

/// One stream of IQ frames.
#[derive(Clone, Debug)]
pub struct BandConfig {
    /// Name, unique in the set (e.g. "40m").
    pub name: String,
    /// Centre frequency of the stream, Hz.
    pub center_hz: f64,
    /// Frames per second: a multiple of 4000 from 16 000 to 384 000.
    pub sample_rate: u32,
    /// Radio frequencies `(lo, hi)`, Hz, this band decodes; `None` = the whole usable band.
    pub owned_hz: Option<(f64, f64)>,
}

impl BandConfig {
    /// A band that decodes all it hears.
    pub fn new(name: &str, center_hz: f64, sample_rate: u32) -> BandConfig {
        BandConfig {
            name: name.to_string(),
            center_hz,
            sample_rate,
            owned_hz: None,
        }
    }
}

/// Settings of a [`crate::SkimSet`].
#[derive(Clone)]
pub struct SkimSetConfig {
    /// The streams; a band is named by its position here.
    pub bands: Vec<BandConfig>,
    /// Budget of decoders of all bands together.
    pub max_tracks: usize,
    /// Threads beside the calling one; the result does not depend on it.
    pub workers: usize,
    /// Tracks with a lower SNR are not decoded.
    pub min_snr_db: Option<f64>,
    /// Context for the decoders.
    pub context: Option<Arc<TrackContext>>,
    /// Decode RTTY exclusively instead of CW.
    pub rtty: bool,
    /// Optional ceiling for one band within the shared budget.
    pub per_band_max: Option<usize>,
}

impl SkimSetConfig {
    /// The defaults: [`MAX_TRACKS`] decoders, [`DEFAULT_WORKERS`] threads, no SNR limit, no context.
    pub fn new(bands: Vec<BandConfig>) -> SkimSetConfig {
        SkimSetConfig {
            bands,
            max_tracks: MAX_TRACKS,
            workers: DEFAULT_WORKERS,
            min_snr_db: None,
            context: None,
            rtty: false,
            per_band_max: None,
        }
    }

    /// Checks the settings: at least one band, unique non-empty names, finite frequencies, rates the decoder takes, an owned
    /// range that overlaps its stream, and at least one decoder for every band.
    pub fn validate(&self) -> Result<(), SkimError> {
        let bad = |s: String| Err(SkimError::Config(s));
        if self.bands.is_empty() {
            return bad("no bands".into());
        }
        let mut names = BTreeSet::new();
        for b in &self.bands {
            if b.name.is_empty() || !names.insert(b.name.as_str()) {
                return bad(format!("band name {:?} is empty or used twice", b.name));
            }
            if !b.center_hz.is_finite() {
                return bad(format!("band {}: centre {} Hz", b.name, b.center_hz));
            }
            // a multiple of 4000 also makes a block of 0.1 s a whole number of frames
            check_decoding_rate(b.sample_rate)
                .map_err(|e| SkimError::Config(format!("band {}: {e}", b.name)))?;
            if let Some((lo, hi)) = b.owned_hz {
                let half = f64::from(b.sample_rate) / 2.0;
                if !(lo.is_finite() && hi.is_finite() && lo < hi)
                    || hi <= b.center_hz - half
                    || lo >= b.center_hz + half
                {
                    return bad(format!("band {}: owned range {lo}..{hi} Hz", b.name));
                }
            }
        }
        if self.per_band_max == Some(0) {
            return bad("per-band decoder limit must be positive".into());
        }
        if self.max_tracks < self.bands.len() {
            return bad(format!(
                "{} decoders for {} bands",
                self.max_tracks,
                self.bands.len()
            ));
        }
        if self.min_snr_db.is_some_and(|s| !s.is_finite()) {
            return bad("min_snr_db is not a number".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> SkimSetConfig {
        SkimSetConfig::new(vec![
            BandConfig::new("40m", 7_020_000.0, 48_000),
            BandConfig::new("20m", 14_030_000.0, 72_000),
        ])
    }

    #[test]
    fn the_defaults_are_valid() {
        let c = two();
        assert!(c.validate().is_ok());
        assert_eq!((c.max_tracks, c.workers), (226, 2));
        assert_eq!(MAX_TRACKS, 226);
        assert!(BandConfig::new("x", 0.0, 16_000).owned_hz.is_none());
    }

    #[test]
    fn what_cannot_be_used_is_refused_with_a_reason() {
        let refused = |change: fn(&mut SkimSetConfig), word: &str| {
            let mut c = two();
            change(&mut c);
            let e = c.validate().unwrap_err().to_string();
            assert!(e.contains(word), "{e}");
        };
        refused(|c| c.bands.clear(), "no bands");
        refused(|c| c.bands[1].name = "40m".into(), "used twice");
        refused(|c| c.bands[0].name.clear(), "empty");
        refused(|c| c.bands[0].center_hz = f64::NAN, "centre");
        refused(|c| c.bands[0].sample_rate = 44_100, "44100");
        refused(|c| c.bands[0].sample_rate = 12_000, "12000");
        refused(|c| c.bands[0].sample_rate = 388_000, "388000");
        refused(|c| c.bands[0].owned_hz = Some((2.0, 1.0)), "owned");
        refused(|c| c.bands[0].owned_hz = Some((7.1e6, 7.2e6)), "owned");
        refused(|c| c.max_tracks = 1, "decoders");
        refused(|c| c.min_snr_db = Some(f64::INFINITY), "min_snr_db");
        let mut c = two();
        c.bands[0].owned_hz = Some((7_000_000.0, 7_040_000.0));
        assert!(c.validate().is_ok());
    }
}
