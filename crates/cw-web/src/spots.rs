//! Spots for the logger on the page (M41, T41.7c): the same feed as the program's (`cw_spots::feed`), but the spots are not turned into
//! telnet lines here: the page takes them as JSON (`take_spots`) and sends them to the local bridge, which owns the telnet server.
//!
//! The page tells the session which node (the operator's callsign) the spots are for, when the capture started (Unix time) and, on every
//! reading of its radio, the frequency, mode and display convention. Without a radio frequency characters give no spot.

use crate::error::WebError;
use cw_engine::engine::EngineEvent;
use cw_rig::{Convention, DisplayKind, RigMode, RigState};
use cw_spots::feed::{Fed, RfMap, SpotsFeed};
use serde::Deserialize;

/// Most spots kept for the page between two `take_spots` calls (the oldest are dropped).
const MAX_PENDING: usize = 256;

/// What `set_spots` takes: `{"node":"SP0XXX","start_unix":1795867200}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpotsConfig {
    node: String,
    start_unix: f64,
}

/// What `set_spots_radio` and `read_dial` take: `{"freq_hz":7030000,"mode":"cw","ptt":false,"display":"signal","pitch_hz":600}`; without `ptt` (or
/// with `null`) the radio does not say whether it transmits.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RadioJson {
    freq_hz: f64,
    mode: String,
    #[serde(default)]
    ptt: Option<bool>,
    display: String,
    pitch_hz: f64,
}

/// The reading of the radio in the JSON of the page, `None` for an empty string or `"null"`.
pub(crate) fn parse_radio(json: &str) -> Result<Option<(RigState, Convention)>, WebError> {
    let json = json.trim();
    if json.is_empty() || json == "null" {
        return Ok(None);
    }
    let r: RadioJson =
        serde_json::from_str(json).map_err(|e| WebError::Config(format!("radio: {e}")))?;
    let mode = match r.mode.as_str() {
        "cw" => RigMode::Cw,
        "cwr" => RigMode::CwR,
        "usb" => RigMode::Usb,
        "lsb" => RigMode::Lsb,
        _ => RigMode::Other,
    };
    let display = match r.display.as_str() {
        "signal" => DisplayKind::Signal,
        "carrier" => DisplayKind::Carrier,
        _ => return Err(WebError::Config("radio: display".into())),
    };
    if !r.freq_hz.is_finite()
        || r.freq_hz <= 0.0
        || !r.pitch_hz.is_finite()
        || !(0.0..=5000.0).contains(&r.pitch_hz)
    {
        return Err(WebError::Config("radio: range".into()));
    }
    let state = RigState {
        freq_hz: r.freq_hz,
        mode,
        ptt: r.ptt,
    };
    let conv = Convention {
        display,
        pitch_hz: r.pitch_hz,
    };
    Ok(Some((state, conv)))
}

/// The feed of one session and what it has made.
pub struct WebSpots {
    feed: SpotsFeed,
    radio: Option<(RigState, Convention)>,
    pending: Vec<Fed>,
}

impl WebSpots {
    /// Starts a feed from the JSON of `set_spots`; the node must be a callsign (the same check as the program's).
    pub fn from_json(json: &str) -> Result<Self, WebError> {
        let c: SpotsConfig =
            serde_json::from_str(json).map_err(|e| WebError::Config(format!("spots: {e}")))?;
        let node = cw_spots::clean_call(c.node.trim())
            .and_then(|n| cw_spots::clean_node(&n))
            .ok_or_else(|| WebError::Config("spots: the node is not a callsign".into()))?;
        if !c.start_unix.is_finite() || c.start_unix < 0.0 {
            return Err(WebError::Config("spots: start_unix".into()));
        }
        Ok(Self {
            feed: SpotsFeed::new(&node, c.start_unix),
            radio: None,
            pending: Vec::new(),
        })
    }

    /// Sets the radio the characters are given frequencies from (`"null"` or an empty string: none, so characters give no spot).
    pub fn set_radio(&mut self, json: &str) -> Result<(), WebError> {
        self.radio = parse_radio(json)?;
        Ok(())
    }

    /// One engine event; `own_tx(t)` tells whether stream time `t` is the operator's own transmission.
    pub fn event(&mut self, ev: &EngineEvent, own_tx: impl Fn(f64) -> bool) {
        let rf = self
            .radio
            .as_ref()
            .map(|(state, conv)| RfMap { state, conv });
        let spots = self.feed.event(ev, rf.as_ref(), own_tx);
        self.pending.extend(spots);
        self.bound();
    }

    /// Keeps the newest [`MAX_PENDING`] spots.
    fn bound(&mut self) {
        if self.pending.len() > MAX_PENDING {
            let extra = self.pending.len() - MAX_PENDING;
            self.pending.drain(..extra);
        }
    }

    /// The spots made since the last call as the JSON array the bridge takes (`[{"call","freq_hz","snr_db","wpm","cq"}]`), `None` when
    /// there are none.
    pub fn take_json(&mut self) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let items: Vec<serde_json::Value> = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|f| {
                let mut o = serde_json::Map::new();
                o.insert("call".into(), f.line.call.into());
                o.insert("freq_hz".into(), f.line.rf_hz.into());
                if let Some(v) = f.line.snr_db {
                    o.insert("snr_db".into(), v.into());
                }
                if let Some(v) = f.line.wpm {
                    o.insert("wpm".into(), v.into());
                }
                o.insert("cq".into(), f.line.cq.into());
                o.into()
            })
            .collect();
        Some(serde_json::Value::Array(items).to_string())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use cw_spots::SpotLine;

    fn fed(n: usize) -> Fed {
        Fed {
            line: SpotLine {
                call: "SP9ABC".into(),
                rf_hz: 7_010_000.0 + n as f64,
                snr_db: None,
                wpm: None,
                cq: false,
                rtty: false,
            },
            unix_s: n as f64,
        }
    }

    #[test]
    fn the_pending_spots_are_bounded_and_the_oldest_go() {
        let mut s = WebSpots::from_json(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
        s.pending = (0..MAX_PENDING + 40).map(fed).collect();
        s.bound();
        assert_eq!(s.pending.len(), MAX_PENDING);
        assert_eq!(s.pending[0].unix_s, 40.0, "the oldest went");
        let json: serde_json::Value = serde_json::from_str(&s.take_json().unwrap()).unwrap();
        assert_eq!(json.as_array().unwrap().len(), MAX_PENDING);
        assert!(json[0].get("snr_db").is_none(), "no value, no key");
        assert!(s.take_json().is_none());
    }
}
