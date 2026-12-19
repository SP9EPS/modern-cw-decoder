//! One DX-cluster spot line in the RBN style (SPEC "Spoty dla loggera").

/// Lowest frequency a spot may carry, Hz (the same limits as `cw-rig`).
pub const FREQ_MIN_HZ: f64 = 100_000.0;
/// Highest frequency a spot may carry, Hz.
pub const FREQ_MAX_HZ: f64 = 60_000_000.0;
/// Callsign length limits in a spot line.
const CALL_LEN: std::ops::RangeInclusive<usize> = 3..=15;
/// Longest node name (without the `-#` suffix).
const NODE_MAX: usize = 15;
/// Node name used when the configured one is unusable.
const NODE_FALLBACK: &str = "NOCALL";

/// What one spot says; the formatter turns it into a line.
#[derive(Clone, Debug, PartialEq)]
pub struct SpotLine {
    /// The callsign as decoded (cleaned by [`clean_call`] before use).
    pub call: String,
    /// Radio frequency of the station, Hz.
    pub rf_hz: f64,
    /// Signal-to-noise ratio, dB; `None` leaves it out of the comment.
    pub snr_db: Option<f64>,
    /// Keying speed, WPM; `None` (or outside 5–99) leaves it out of the comment.
    pub wpm: Option<f64>,
    /// The station was calling CQ.
    pub cq: bool,
    /// The signal is RTTY (the comment says `RTTY` instead of `CW`; no speed).
    pub rtty: bool,
}

/// A callsign fit for a spot (no trimming: spaces and control characters refuse it): upper-cased, only `A–Z 0–9 /`, 3–15 characters, at least one
/// digit and one letter. Anything else gives `None` (the spot is not published).
pub fn clean_call(raw: &str) -> Option<String> {
    let s = raw.to_ascii_uppercase();
    let ok = CALL_LEN.contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'/')
        && s.bytes().any(|b| b.is_ascii_digit())
        && s.bytes().any(|b| b.is_ascii_uppercase());
    ok.then_some(s)
}

/// A node name fit for the line: upper-cased, only `A–Z 0–9 /`, a trailing `-#` or `-` removed,
/// 1–15 characters. Anything else gives `None`.
pub fn clean_node(raw: &str) -> Option<String> {
    let s = raw.to_ascii_uppercase();
    let s = s
        .strip_suffix("-#")
        .or_else(|| s.strip_suffix('-'))
        .unwrap_or(&s);
    let ok = !s.is_empty()
        && s.len() <= NODE_MAX
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'/');
    ok.then(|| s.to_string())
}

/// [`format_spot`] with the UTC `HHMM` taken from a Unix time (seconds; negative counts as 0).
pub fn format_spot_unix(line: &SpotLine, node: &str, unix_s: f64) -> Option<String> {
    let secs = if unix_s.is_finite() {
        unix_s.max(0.0) as u64 % 86_400
    } else {
        0
    };
    format_spot(line, node, ((secs / 3600) as u8, (secs % 3600 / 60) as u8))
}

/// The spot as one cluster line, `\r\n` included, or `None` when the callsign or the frequency
/// is unusable. `node` is the name of this local node (cleaned by [`clean_node`]; `NOCALL`
/// when unusable); the `-#` suffix marks a skimmer. `hhmm` is UTC `(hour, minute)`, clamped.
///
/// Layout (hypothesis from the examples in the logger documentation, to be confirmed in T41.5):
/// `DX de <node>-#:` padded to 10, the frequency in kHz with one decimal right-aligned in 9,
/// two spaces, the callsign padded to 13, two spaces, the comment padded to 28 (`CW`, SNR `dB`,
/// `WPM`, `CQ`; parts without a value are left out), `HHMMZ`.
pub fn format_spot(spot: &SpotLine, node: &str, hhmm: (u8, u8)) -> Option<String> {
    let call = clean_call(&spot.call)?;
    if !(spot.rf_hz.is_finite() && (FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&spot.rf_hz)) {
        return None;
    }
    // Tenths of kHz in integers: no float formatting, `…,95 kHz` rounds up like a human would.
    let tenths = (spot.rf_hz / 100.0).round() as u64;
    let freq = format!("{}.{}", tenths / 10, tenths % 10);
    let node = clean_node(node).unwrap_or_else(|| NODE_FALLBACK.to_string());
    let spotter = format!("{node}-#:");

    let mut comment = String::from(if spot.rtty { "RTTY" } else { "CW" });
    if let Some(snr) = spot.snr_db.filter(|v| v.is_finite()) {
        comment.push_str(&format!("  {:>3} dB", snr.round().clamp(0.0, 99.0) as u32));
    }
    if let Some(wpm) = spot
        .wpm
        .filter(|v| !spot.rtty && v.is_finite() && (4.5..99.5).contains(v))
    {
        comment.push_str(&format!("  {:>2} WPM", wpm.round() as u32));
    }
    if spot.cq {
        comment.push_str("  CQ");
    }
    Some(format!(
        "DX de {spotter:<10}{freq:>9}  {call:<13}  {comment:<28}{:02}{:02}Z\r\n",
        hhmm.0.min(23),
        hhmm.1.min(59)
    ))
}
