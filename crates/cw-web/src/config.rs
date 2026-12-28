//! The configuration a page hands to a session (JSON in, checked values out).

use crate::cards::Workspace;
use crate::error::WebError;
use cw_dsp::resample::Resampler;
use cw_engine::{ContextProfile, ExchangeFormat, Mode};
use cw_lang::owncall::{OwnCallConfig, OwnCallMatcher};
use serde::Deserialize;

/// Channel selection, as the page names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebMode {
    /// One channel at `freq_hz`.
    Fixed,
    /// One channel following the best signal around `freq_hz` (± `capture_hz`).
    Single,
    /// Up to `max_channels` channels found by the detector.
    Multi,
}

/// Which decoder runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebDecoder {
    /// Fixed-channel radioteletype.
    Rtty,
    /// The neural model (needs the model in the assets).
    Neural,
    /// The classic threshold decoder.
    Classic,
}

/// Decoding with context: language model weight, callsign bonus and the profile. For the RTTY receiver (T69.2) only the
/// profile counts: the weights and the search are the constants of `cw_engine::rtty_context`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebContext {
    /// Weight of the n-gram score, 0..=5.
    #[serde(default = "default_lm_weight")]
    pub lm_weight: f32,
    /// Bonus for a known callsign, 0..=20.
    #[serde(default = "default_call_bonus")]
    pub call_bonus: f32,
    /// Log-score per token of the revision search, 0..=3 (0 = off; T38.4).
    #[serde(default)]
    pub length_bonus: f32,
    /// Beam width of the revision search, 1..=256 (default 16).
    #[serde(default = "default_beam")]
    pub beam: usize,
    /// Hypotheses kept by the revision search, 1..=beam (default 3).
    #[serde(default = "default_n_best")]
    pub n_best: usize,
    /// Language model of the profile's traffic (T38.4, stage 3). The page does not carry the
    /// mode models yet, so `true` is refused; default `false`.
    #[serde(default)]
    pub lm_mode: bool,
    /// Memory of the channel (T38.4, stage 4). The page does not turn it on yet: `true` is
    /// refused until it is decided; default `false`.
    #[serde(default)]
    pub memory: bool,
    /// Revise while a long transmission goes on (T48.3, M48): the decoder cuts it into segments of
    /// about 8 s and the revisions come at most about 12 s behind; the page then also gets the
    /// `settled` event. Works with the general profile only (ignored with another one). The page
    /// has no switch for it yet (T48.5); default `false`.
    #[serde(default)]
    pub rolling: bool,
    /// With `rolling` and the general profile: the configuration of `cw_engine::rolling_context` (T48.10, T48.13): the
    /// weights, the beam and the word bonus are the constants of the engine and `lm_weight`, `call_bonus`, `length_bonus`, `beam`
    /// and `n_best` of this object are not used; the page gives the model `lm-ragchew-open-v2` and the word lists in the assets (a
    /// missing word list means no word bonus). Default `false`: `rolling` alone cuts the transmission into segments with the
    /// weights of this object, as before. `true` without `rolling` is refused.
    #[serde(default)]
    pub rolling_preset: bool,
    /// The second opinion (T67.7, SPEC §35): a transmission of which the network is not sure is read once more from its sound by
    /// another decoder, with the callsigns of the book in the assets, and its text is the one of the revision (`"second":true`); with
    /// `rolling_preset` hand keying is read again also when the network is sure. It needs its character model in the assets
    /// (`set_second_lm`). The session makes the readings itself, or another worker of the page does while the desk of the assets is open
    /// (T67.27, [`crate::session::Second`]); the text is the same. Default `false`; the page has a switch for it.
    #[serde(default)]
    pub second: bool,
    /// "Wait longer, correct better" (T74.1b, SPEC §35 "Dźwięk za granicą"): with `second` and `rolling_preset` a piece of a conversation with one station is read
    /// again when two seconds of the sound after it have come; without them, or in the mode `multi`, it changes nothing. Default `false`; the page has a
    /// switch for it.
    #[serde(default)]
    pub later_sound: bool,
    /// General, contest or DX (serde form of `cw_lang::ContextProfile`).
    #[serde(default)]
    pub profile: ContextProfile,
}

fn default_lm_weight() -> f32 {
    0.1
}
fn default_call_bonus() -> f32 {
    4.0
}
fn default_beam() -> usize {
    cw_engine::DEFAULT_BEAM
}
fn default_n_best() -> usize {
    cw_engine::DEFAULT_N_BEST
}
fn default_rate() -> u32 {
    48_000
}
fn default_mode() -> WebMode {
    WebMode::Fixed
}
fn default_baud() -> f64 {
    cw_rtty::config::RTTY_BAUD
}
fn default_shift() -> f64 {
    cw_rtty::config::RTTY_SHIFT_HZ
}
fn default_usos() -> bool {
    cw_rtty::RttyConfig::default().usos
}
fn default_freq() -> f64 {
    600.0
}
fn default_capture() -> f64 {
    100.0
}
fn default_max_channels() -> usize {
    16
}
fn default_true() -> bool {
    true
}
fn default_decoder() -> WebDecoder {
    WebDecoder::Neural
}

/// The settings of one decoding session. Every field has a default, unknown fields are refused.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebConfig {
    /// Rate of the audio the page pushes (one of SPEC §6; the page uses 48000).
    #[serde(default = "default_rate")]
    pub sample_rate: u32,
    /// Channel selection.
    #[serde(default = "default_mode")]
    pub mode: WebMode,
    /// Channel frequency (`fixed`) or target (`single`), Hz, 200..=3500.
    #[serde(default = "default_freq")]
    pub freq_hz: f64,
    /// How much of the change of `freq_hz` since the last configuration came from steps of the arrow keys or of the wheel, Hz: fine tuning, not the
    /// choice of another signal ([`cw_lang::qso::QsoBank::tune_signal`]). Read by [`crate::WebSession::set_mode`] only.
    #[serde(default)]
    pub stepped_hz: f64,
    /// Capture range around the target in `single`, Hz, 10..=500.
    #[serde(default = "default_capture")]
    pub capture_hz: f64,
    /// Channels in `multi`, 1..=32.
    #[serde(default = "default_max_channels")]
    pub max_channels: usize,
    /// Automatic frequency control.
    #[serde(default = "default_true")]
    pub afc: bool,
    /// Decoder.
    #[serde(default = "default_decoder")]
    pub decoder: WebDecoder,
    /// RTTY symbol rate.
    #[serde(default = "default_baud")]
    pub rtty_baud: f64,
    /// Distance between RTTY tones.
    #[serde(default = "default_shift")]
    pub rtty_shift_hz: f64,
    /// Swap the mark and space tones.
    #[serde(default)]
    pub rtty_reverse: bool,
    /// Unshift on space (USOS), as `RttyConfig::usos`; a page from before this field gets the default.
    #[serde(default = "default_usos")]
    pub rtty_usos: bool,
    /// Watched callsigns (K4): an alarm like the one for `my_call` for each of them; invalid
    /// entries are left out. A page from before this field has none.
    #[serde(default)]
    pub watch_calls: Vec<String>,
    /// The watched callsigns among them that alarm once and stay quiet while heard (the DX callsign of the card, PD-3).
    #[serde(default)]
    pub watch_quiet: Vec<String>,
    /// Context revisions (neural decoder only); `null` or missing = none.
    #[serde(default)]
    pub context: Option<WebContext>,
    /// Produce bytes for the serial port (`fixed` and `single` only).
    #[serde(default = "default_true")]
    pub tnc: bool,
    /// UTC (Unix seconds) of stream time 0, read from the page's clock at the start of the
    /// session; without it the time stamps of paragraphs are stream times.
    #[serde(default)]
    pub anchor_unix_s: Option<f64>,
    /// The operator's own callsign for the alarm (T18.4); `null` or empty = no alarm.
    #[serde(default)]
    pub my_call: Option<String>,
    /// Alarm also for a callsign one typical CW error away from the own one.
    #[serde(default = "default_true")]
    pub alert_near: bool,
    /// Alarm also for a fragment of the own callsign ending in `?`.
    #[serde(default = "default_true")]
    pub alert_partial: bool,
    /// Every channel has a card of its own (multi mode, a switch that is off by default).
    #[serde(default)]
    pub per_channel: bool,
    /// The cards of the channels are fed whether or not they are drawn: CW in every mode (RU5-6; a page from before this field has none).
    #[serde(default)]
    pub collect_channels: bool,
    /// The hidden card engine flag of the page (`?card=b`, T38.20 B2–B4; empty is the old card; see `CardEngine::from_flag`).
    #[serde(default)]
    pub card: String,
    /// The work area whose card is computed (T18.6).
    #[serde(default)]
    pub workspace: Workspace,
    /// The exchange of the contest for the exchange card.
    #[serde(default = "default_exchange")]
    pub exchange: ExchangeFormat,
    /// The DX station for the DX card; `null` or empty = none.
    #[serde(default)]
    pub dx_call: Option<String>,
    /// The callers of the DX station are read next to it (FUNC3.3, a switch that is off by default; only in the DX area, with one CW
    /// station and the neural decoder).
    #[serde(default)]
    pub dx_listen: bool,
}

fn default_exchange() -> ExchangeFormat {
    ExchangeFormat::RstAny
}

impl Default for WebConfig {
    fn default() -> Self {
        WebConfig {
            sample_rate: default_rate(),
            mode: default_mode(),
            freq_hz: default_freq(),
            stepped_hz: 0.0,
            capture_hz: default_capture(),
            max_channels: default_max_channels(),
            afc: true,
            decoder: default_decoder(),
            rtty_baud: default_baud(),
            rtty_shift_hz: default_shift(),
            rtty_reverse: false,
            rtty_usos: default_usos(),
            watch_calls: Vec::new(),
            watch_quiet: Vec::new(),
            context: None,
            tnc: true,
            anchor_unix_s: None,
            my_call: None,
            alert_near: true,
            alert_partial: true,
            workspace: Workspace::Ragchew,
            per_channel: false,
            collect_channels: false,
            card: String::new(),
            exchange: ExchangeFormat::RstAny,
            dx_call: None,
            dx_listen: false,
        }
    }
}

fn bad<T>(m: impl Into<String>) -> Result<T, WebError> {
    Err(WebError::Config(m.into()))
}

fn in_range(name: &str, v: f64, lo: f64, hi: f64) -> Result<(), WebError> {
    if v.is_finite() && (lo..=hi).contains(&v) {
        Ok(())
    } else {
        bad(format!("{name} must be between {lo} and {hi}, got {v}"))
    }
}

impl WebConfig {
    /// Checks every value; the first problem is returned.
    pub fn validate(&self) -> Result<(), WebError> {
        if Resampler::new(self.sample_rate).is_err() {
            return bad(format!(
                "sample_rate {} is not supported (8000, 12000, 16000, 22050, 44100, 48000, \
                 88200, 96000, 176400 or 192000)",
                self.sample_rate
            ));
        }
        if self.decoder == WebDecoder::Rtty {
            if self.mode != WebMode::Fixed {
                return bad("RTTY needs fixed mode");
            }
            self.rtty_config()
                .validate()
                .map_err(|e| WebError::Config(e.to_string()))?;
        } else {
            in_range(
                "freq_hz",
                self.freq_hz,
                cw_engine::waterfall::TUNE_MIN_HZ,
                cw_engine::waterfall::TUNE_MAX_HZ,
            )?;
        }
        in_range("capture_hz", self.capture_hz, 10.0, 500.0)?;
        in_range("max_channels", self.max_channels as f64, 1.0, 32.0)?;
        if let Some(c) = &self.my_call {
            check_my_call(c)?;
        }
        if let Some(a) = self.anchor_unix_s {
            in_range("anchor_unix_s", a, 0.0, 1.0e11)?;
        }
        if let Some(c) = &self.context {
            if self.decoder == WebDecoder::Classic {
                return bad("context needs the neural decoder or the RTTY receiver");
            }
            in_range("lm_weight", f64::from(c.lm_weight), 0.0, 5.0)?;
            in_range("call_bonus", f64::from(c.call_bonus), 0.0, 20.0)?;
            // the ranges of the engine's own check (`cw_engine::check_search`)
            cw_engine::check_search(c.length_bonus, c.beam, c.n_best)
                .map_err(|e| WebError::Config(e.to_string()))?;
            if c.rolling_preset && !c.rolling {
                return bad("rolling_preset needs rolling");
            }
            if c.lm_mode {
                return bad("lm_mode needs the mode models, which the page does not carry yet: set lm_mode to false");
            }
            if c.memory {
                return bad("memory is not on the page yet: set memory to false");
            }
            c.profile
                .validate()
                .map_err(|e| WebError::Config(format!("profile: {e}")))?;
        }
        check_watch(&self.watch_calls)?;
        check_watch(&self.watch_quiet)?;
        // after the profile, whose message names it (the page's tests look for it)
        check_view(&self.exchange, self.dx_call.as_deref())
    }

    pub(crate) fn rtty_config(&self) -> cw_rtty::RttyConfig {
        cw_rtty::RttyConfig {
            center_hz: self.freq_hz,
            shift_hz: self.rtty_shift_hz,
            baud: self.rtty_baud,
            reverse: self.rtty_reverse,
            usos: self.rtty_usos,
        }
    }

    /// The engine's channel mode.
    pub fn engine_mode(&self) -> Mode {
        match self.mode {
            WebMode::Fixed => Mode::Fixed {
                freq_hz: self.freq_hz,
            },
            WebMode::Single => Mode::Single {
                target_hz: self.freq_hz,
                capture_hz: self.capture_hz,
            },
            WebMode::Multi => Mode::Multi {
                max_channels: self.max_channels,
            },
        }
    }
}

/// Checks the operator's callsign the way the alarm matcher does (`OwnCallMatcher::new`): empty
/// is allowed (the alarm is off), anything else must have the shape of a callsign. Returns the
/// callsign as the matcher uses it (trimmed, upper case; empty stays empty).
pub fn check_my_call(call: &str) -> Result<String, WebError> {
    let call = call.trim();
    if call.is_empty() {
        return Ok(String::new());
    }
    OwnCallMatcher::new(OwnCallConfig::with_call(call), None)
        .map(|_| call.to_uppercase())
        .map_err(|e| WebError::Config(format!("my_call: {e}")))
}

/// What the cards need while running (the view part of the configuration).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewConfig {
    /// The work area.
    #[serde(default)]
    pub workspace: Workspace,
    /// The exchange of the contest.
    #[serde(default = "default_exchange")]
    pub exchange: ExchangeFormat,
    /// The DX callsign.
    #[serde(default)]
    pub dx_call: Option<String>,
    /// The callers of the DX station are read next to it (FUNC3.3, a switch that is off by default; only in the DX area, with one CW
    /// station and the neural decoder).
    #[serde(default)]
    pub dx_listen: bool,
    /// Every channel has a card of its own (multi mode, a switch that is off by default; the page sends it only in that mode).
    #[serde(default)]
    pub per_channel: bool,
    /// The cards of the channels are fed whether or not they are drawn (CW in every mode, RU5-6).
    #[serde(default)]
    pub collect_channels: bool,
    /// The hidden card engine flag of the page (`?card=b`, T38.20 B2–B4; empty is the old card).
    #[serde(default)]
    pub card: String,
}

/// Longest configuration or view JSON accepted from the page: 1 MiB (a real one has under 1 kB).
/// A proposal awaiting the confirmation.
pub const MAX_CONFIG_JSON_BYTES: usize = 1 << 20;

fn check_config_len(json: &str) -> Result<(), WebError> {
    if json.len() > MAX_CONFIG_JSON_BYTES {
        return bad(format!(
            "the configuration is longer than {MAX_CONFIG_JSON_BYTES} bytes"
        ));
    }
    Ok(())
}

/// Parses the JSON of [`ViewConfig`].
pub fn parse_view(json: &str) -> Result<ViewConfig, WebError> {
    check_config_len(json)?;
    serde_json::from_str(json).map_err(|e| WebError::Config(e.to_string()))
}

/// The most callsigns the operator lists to be watched (the page and the program cut the list there).
pub const WATCH_MAX: usize = 40;
/// The most callsigns the alarm takes: the list and the DX callsign of the DX area, which is
/// watched without being listed.
pub const WATCH_EFFECTIVE_MAX: usize = WATCH_MAX + 1;
/// The longest watched callsign, characters.
pub const WATCH_CALL_MAX: usize = 20;

/// Checks the list of watched callsigns against the limits (the same for the configuration and
/// for `set_watch`): at most [`WATCH_EFFECTIVE_MAX`] entries (the [`WATCH_MAX`] of the list and the DX
/// callsign) of at most [`WATCH_CALL_MAX`] characters.
pub fn check_watch(calls: &[String]) -> Result<(), WebError> {
    if calls.len() > WATCH_EFFECTIVE_MAX || calls.iter().any(|c| c.chars().count() > WATCH_CALL_MAX)
    {
        return bad(format!(
            "watch_calls: at most {WATCH_EFFECTIVE_MAX} callsigns of at most {WATCH_CALL_MAX} characters"
        ));
    }
    Ok(())
}

/// Checks the exchange format and the DX callsign of a card (the rules of the profiles).
pub fn check_view(exchange: &ExchangeFormat, dx_call: Option<&str>) -> Result<(), WebError> {
    ContextProfile::Contest {
        exchange: exchange.clone(),
    }
    .validate()
    .map_err(|e| WebError::Config(format!("exchange: {e}")))?;
    let call = dx_call.map(str::trim).filter(|c| !c.is_empty());
    ContextProfile::Dx {
        dx_call: call.map(str::to_uppercase),
    }
    .validate()
    .map_err(|e| WebError::Config(format!("dx_call: {e}")))
}

/// Parses and checks the configuration JSON of a session.
pub fn parse_config(json: &str) -> Result<WebConfig, WebError> {
    check_config_len(json)?;
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| WebError::Config(e.to_string()))?;
    // a JSON array would also fill the struct (as a sequence): only an object is a configuration
    if !value.is_object() {
        return bad("the configuration must be a JSON object");
    }
    let use_rtty_center = value.get("freq_hz").is_none() && value["decoder"] == "rtty";
    let mut c: WebConfig =
        serde_json::from_value(value).map_err(|e| WebError::Config(e.to_string()))?;
    if use_rtty_center {
        c.freq_hz = cw_rtty::config::RTTY_CENTER_HZ;
    }
    c.validate()?;
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_object_gives_the_defaults() {
        let c = parse_config("{}").unwrap();
        assert_eq!(c, WebConfig::default());
        assert_eq!(c.engine_mode(), Mode::Fixed { freq_hz: 600.0 });
    }

    #[test]
    fn a_full_configuration_is_read() {
        let c = parse_config(
            r#"{"sample_rate":44100,"mode":"single","freq_hz":700.5,"capture_hz":80,
                "max_channels":2,"afc":false,"decoder":"neural","tnc":false,
                "context":{"lm_weight":0.2,"call_bonus":3,"profile":{"Dx":{"dx_call":"3Y0J"}}}}"#,
        )
        .unwrap();
        assert_eq!(c.sample_rate, 44_100);
        assert_eq!(
            c.engine_mode(),
            Mode::Single {
                target_hz: 700.5,
                capture_hz: 80.0
            }
        );
        assert!(!c.afc && !c.tnc);
        let ctx = c.context.unwrap();
        assert!((ctx.lm_weight - 0.2).abs() < 1e-6 && (ctx.call_bonus - 3.0).abs() < 1e-6);
        assert_eq!(
            ctx.profile,
            ContextProfile::Dx {
                dx_call: Some("3Y0J".into())
            }
        );
        let m = parse_config(r#"{"mode":"multi","max_channels":8}"#).unwrap();
        assert_eq!(m.engine_mode(), Mode::Multi { max_channels: 8 });
    }

    #[test]
    fn the_watch_list_has_the_same_limits_in_the_configuration_and_in_set_watch() {
        let ok: Vec<String> = (0..WATCH_EFFECTIVE_MAX)
            .map(|i| format!("K{i}ABC"))
            .collect();
        assert!(
            check_watch(&ok).is_ok(),
            "the 40 of the list and the DX callsign"
        );
        let many: Vec<String> = (0..=WATCH_EFFECTIVE_MAX)
            .map(|i| format!("K{i}ABC"))
            .collect();
        assert!(check_watch(&many).is_err());
        assert!(check_watch(&["A".repeat(WATCH_CALL_MAX + 1)]).is_err());
        // the length counts characters, not bytes: 20 two-byte letters are allowed
        assert!(check_watch(&["Ł".repeat(WATCH_CALL_MAX)]).is_ok());
        assert!(check_watch(&["Ł".repeat(WATCH_CALL_MAX + 1)]).is_err());
        let json = format!(
            r#"{{"watch_calls":{}}}"#,
            serde_json::to_string(&many).unwrap()
        );
        assert!(
            parse_config(&json).is_err(),
            "the configuration is held to the limit too"
        );
        let json = format!(
            r#"{{"watch_calls":{}}}"#,
            serde_json::to_string(&ok).unwrap()
        );
        assert_eq!(
            parse_config(&json).unwrap().watch_calls.len(),
            WATCH_EFFECTIVE_MAX
        );
    }

    #[test]
    fn usos_defaults_to_the_receivers_default_and_reaches_the_rtty_config() {
        // a configuration from a page without the field: the default of `RttyConfig`
        let old = parse_config(r#"{"decoder":"rtty"}"#).unwrap();
        assert_eq!(old.rtty_usos, cw_rtty::RttyConfig::default().usos);
        assert_eq!(old.rtty_config(), cw_rtty::RttyConfig::default());
        let off =
            parse_config(r#"{"decoder":"rtty","rtty_usos":false,"rtty_reverse":true}"#).unwrap();
        let cfg = off.rtty_config();
        assert!(!cfg.usos && cfg.reverse, "{cfg:?}");
        assert_eq!(cfg.baud, cw_rtty::config::RTTY_BAUD);
        let on = parse_config(r#"{"decoder":"rtty","rtty_usos":true}"#).unwrap();
        assert!(on.rtty_config().usos);
    }

    #[test]
    fn the_work_area_and_its_card_settings_are_read() {
        let c = parse_config(r#"{"workspace":"contest","exchange":"RstZone","dx_call":"zl7dx"}"#)
            .unwrap();
        assert_eq!(c.workspace, Workspace::Contest);
        assert_eq!(c.exchange, ExchangeFormat::RstZone);
        assert_eq!(c.dx_call.as_deref(), Some("zl7dx"));
        assert_eq!(WebConfig::default().workspace, Workspace::Ragchew);
        assert!(parse_config(r#"{"dx_call":""}"#).is_ok());
    }

    #[test]
    fn the_own_callsign_is_checked_like_the_matcher_does() {
        assert_eq!(check_my_call("").unwrap(), "");
        assert_eq!(check_my_call("  sp9xyz ").unwrap(), "SP9XYZ");
        assert_eq!(check_my_call("SP9XYZ/P").unwrap(), "SP9XYZ/P");
        for bad in ["HELLO", "123", "SP", "SP9 XYZ"] {
            assert!(
                matches!(check_my_call(bad), Err(WebError::Config(_))),
                "{bad}"
            );
        }
        let c = parse_config(r#"{"my_call":"SP9XYZ","alert_near":false}"#).unwrap();
        assert_eq!(c.my_call.as_deref(), Some("SP9XYZ"));
        assert!(!c.alert_near && c.alert_partial);
    }

    #[test]
    fn the_search_settings_default_to_the_old_behaviour_and_are_read() {
        let d = parse_config(r#"{"context":{}}"#).unwrap();
        let c = d.context.unwrap();
        assert_eq!((c.length_bonus, c.beam, c.n_best), (0.0, 16, 3));
        let e = parse_config(r#"{"context":{"length_bonus":1.5,"beam":64,"n_best":50}}"#).unwrap();
        let c = e.context.unwrap();
        assert_eq!((c.length_bonus, c.beam, c.n_best), (1.5, 64, 50));
    }

    #[test]
    fn the_mode_model_is_off_and_refused_until_the_page_carries_the_models() {
        let d = parse_config(r#"{"context":{}}"#).unwrap();
        assert!(!d.context.unwrap().lm_mode);
        let e = parse_config(r#"{"context":{"lm_mode":true}}"#);
        let msg = match e {
            Err(err) => err.to_string(),
            Ok(_) => panic!("lm_mode must be refused"),
        };
        assert!(msg.contains("lm_mode needs the mode models"), "{msg}");
    }

    #[test]
    fn the_memory_is_off_and_refused_until_the_owner_decides() {
        let d = parse_config(r#"{"context":{}}"#).unwrap();
        assert!(!d.context.unwrap().memory);
        let e = parse_config(r#"{"context":{"memory":true}}"#);
        let msg = match e {
            Err(err) => err.to_string(),
            Ok(_) => panic!("memory must be refused"),
        };
        assert!(msg.contains("memory is not on the page yet"), "{msg}");
    }

    #[test]
    fn the_rolling_option_is_off_by_default_and_a_boolean() {
        let d = parse_config(r#"{"context":{}}"#).unwrap();
        assert!(!d.context.unwrap().rolling);
        let on = parse_config(r#"{"context":{"rolling":true}}"#).unwrap();
        assert!(on.context.unwrap().rolling);
        // with another profile it is accepted too: the engine ignores it there
        let dx = parse_config(r#"{"context":{"rolling":true,"profile":{"Dx":{"dx_call":null}}}}"#);
        assert!(dx.is_ok(), "{dx:?}");
        for bad in [
            r#"{"context":{"rolling":1}}"#,
            r#"{"context":{"rolling":"yes"}}"#,
        ] {
            assert!(parse_config(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_rolling_preset_is_off_by_default_and_needs_rolling() {
        let d = parse_config(r#"{"context":{"rolling":true}}"#).unwrap();
        assert!(!d.context.unwrap().rolling_preset);
        let on = parse_config(r#"{"context":{"rolling":true,"rolling_preset":true}}"#).unwrap();
        assert!(on.context.unwrap().rolling_preset);
        let alone = parse_config(r#"{"context":{"rolling_preset":true}}"#);
        assert!(alone.unwrap_err().to_string().contains("needs rolling"));
        assert!(parse_config(r#"{"context":{"rolling":true,"rolling_preset":1}}"#).is_err());
    }

    #[test]
    fn the_second_opinion_is_off_by_default_and_a_boolean() {
        let d = parse_config(r#"{"context":{}}"#).unwrap();
        assert!(!d.context.unwrap().second);
        // with every profile, and with the segments
        for json in [
            r#"{"context":{"second":true}}"#,
            r#"{"context":{"second":true,"rolling":true,"rolling_preset":true}}"#,
            r#"{"context":{"second":true,"profile":{"Dx":{"dx_call":null}}}}"#,
        ] {
            assert!(parse_config(json).unwrap().context.unwrap().second);
        }
        assert!(parse_config(r#"{"context":{"second":1}}"#).is_err());
    }

    #[test]
    fn waiting_for_later_sound_is_off_by_default_and_a_boolean() {
        let d = parse_config(r#"{"context":{"second":true}}"#).unwrap();
        assert!(!d.context.unwrap().later_sound);
        let on = parse_config(r#"{"context":{"second":true,"later_sound":true}}"#).unwrap();
        assert!(on.context.unwrap().later_sound);
        assert!(parse_config(r#"{"context":{"later_sound":1}}"#).is_err());
    }

    #[test]
    fn bad_configurations_are_refused() {
        for (json, why) in [
            ("", "empty"),
            ("{", "not json"),
            ("[]", "not an object"),
            (r#"{"sample_rate":12345}"#, "unsupported rate"),
            (r#"{"sample_rate":-1}"#, "negative rate"),
            (r#"{"mode":"both"}"#, "unknown mode"),
            (r#"{"decoder":"gru"}"#, "unknown decoder"),
            (r#"{"freq_hz":150}"#, "frequency too low"),
            (r#"{"freq_hz":3600}"#, "frequency too high"),
            (r#"{"freq_hz":null}"#, "null frequency"),
            (r#"{"capture_hz":5}"#, "capture too small"),
            (r#"{"max_channels":0}"#, "no channels"),
            (r#"{"max_channels":33}"#, "too many channels"),
            (r#"{"max_channels":-2}"#, "negative channels"),
            (r#"{"frequency":600}"#, "unknown field"),
            (r#"{"anchor_unix_s":-5}"#, "negative anchor"),
            (r#"{"my_call":"HELLO"}"#, "not a callsign"),
            (r#"{"dx_call":"x"}"#, "bad DX call"),
            (r#"{"workspace":"both"}"#, "unknown work area"),
            (r#"{"exchange":{"RstList":[]}}"#, "empty exchange list"),
            (r#"{"context":{"lm_weight":9}}"#, "lm weight"),
            (r#"{"context":{"call_bonus":-1}}"#, "negative bonus"),
            (
                r#"{"context":{"length_bonus":3.5}}"#,
                "length bonus above 3",
            ),
            (
                r#"{"context":{"length_bonus":-0.5}}"#,
                "negative length bonus",
            ),
            (r#"{"context":{"beam":0}}"#, "empty beam"),
            (r#"{"context":{"beam":257}}"#, "beam above 256"),
            (r#"{"context":{"n_best":0}}"#, "no hypothesis"),
            (
                r#"{"context":{"n_best":17}}"#,
                "more hypotheses than the beam",
            ),
            (r#"{"context":{"extra":1}}"#, "unknown context field"),
            (
                r#"{"decoder":"classic","context":{}}"#,
                "context with classic",
            ),
            (
                r#"{"context":{"profile":{"Dx":{"dx_call":"x"}}}}"#,
                "bad DX call",
            ),
        ] {
            assert!(
                matches!(parse_config(json), Err(WebError::Config(_))),
                "{why}: {json}"
            );
        }
    }
}
