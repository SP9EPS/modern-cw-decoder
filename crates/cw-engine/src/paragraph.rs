//! Time stamps of the paragraphs of the transcript: the clock text of one (moved from `cw-app` in T18.2, so the web page uses
//! the same code). Where a paragraph starts (the pause, the RTTY line break) is `cw_lang::over::OverTracker`. Nothing here reads a clock: the clock of the stream comes in as an argument.

/// `HH:MM:SS` of a Unix time in UTC.
pub fn utc_hms(unix_s: f64) -> String {
    let iso = crate::utc::utc_iso(unix_s.max(0.0) as u64);
    iso.get(11..19).unwrap_or("--:--:--").to_string()
}

/// `MM:SS` of a number of seconds (for the recording timer and for sources without a UTC anchor).
pub fn mmss(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// Clock text of a stream time: UTC when the clock of the stream is known, else
/// minutes:seconds of the stream time.
pub fn clock_for(clock: Option<&crate::utc::StreamClock>, t_s: f64) -> String {
    match clock {
        Some(c) => utc_hms(c.at(t_s)),
        None => mmss(t_s),
    }
}

/// The mean confidence below which a closed paragraph of the neural CW decoder is drawn dimmed (B2: strictly below; a mean of
/// exactly this value is a plain paragraph). Display only: the text, the clipboard, the file, the journal, the TNC output, the
/// alarms and the cards never read it.
pub const DIM_BELOW: f32 = 0.7;

/// The mean `confidence` of the characters of a paragraph, spaces left out by the caller: summed in order in `f32` and divided
/// as `f32`, the way the RTTY noise rule computes its mean (so both editions agree on the threshold); `None` for no character.
pub fn mean_confidence(confs: &[f32]) -> Option<f32> {
    if confs.is_empty() {
        return None;
    }
    let mut sum = 0.0f32;
    for c in confs {
        sum += *c;
    }
    Some(sum / confs.len() as f32)
}

/// Whether a paragraph is drawn dimmed: it is closed, it carries no "my callsign" alarm, and the mean of the RAW confidences
/// of its characters (before any context revision; `confs` has no spaces) is strictly below [`DIM_BELOW`]. A paragraph of one
/// or two characters follows the same rule. The caller applies the scope: neural CW decoder only, and the switch of the settings.
pub fn is_dimmed(confs: &[f32], closed: bool, alarm: bool) -> bool {
    closed && !alarm && mean_confidence(confs).is_some_and(|m| m < DIM_BELOW)
}

/// Whether a paragraph is closed: another paragraph of its channel follows it, its channel was closed, or more than
/// [`cw_lang::over::PARAGRAPH_GAP_S`] of stream time passed since its last character (a pause of exactly the gap still belongs to
/// it). The newest paragraph of an open channel is not closed, so a line never changes look while the operator reads it live.
pub fn is_closed(has_successor: bool, channel_closed: bool, t_end_s: f64, now_s: f64) -> bool {
    has_successor || channel_closed || now_s - t_end_s > cw_lang::over::PARAGRAPH_GAP_S
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_text() {
        assert_eq!(mmss(0.0), "00:00");
        assert_eq!(mmss(75.9), "01:15");
        assert_eq!(mmss(-3.0), "00:00");
    }

    #[test]
    fn utc_and_stream_clocks() {
        assert_eq!(utc_hms(0.0), "00:00:00");
        assert_eq!(utc_hms(86_399.0), "23:59:59");
        assert_eq!(
            clock_for(Some(&1_700_000_000.0.into()), 3725.0),
            utc_hms(1_700_003_725.0)
        );
        assert_eq!(clock_for(None, 65.0), "01:05");
    }

    /// The rule on the vectors the page's JS runs too (`testdata/ui/dim-vectors.json`, `tools/web/test-dim.mjs`).
    #[test]
    fn the_dim_rule_matches_the_shared_vectors() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/ui/dim-vectors.json")).unwrap();
        let cases = v["dim"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for c in cases {
            let confs: Vec<f32> = c["confs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap() as f32)
                .collect();
            let got = is_dimmed(
                &confs,
                c["closed"].as_bool().unwrap(),
                c["alarm"].as_bool().unwrap(),
            );
            assert_eq!(got, c["dimmed"].as_bool().unwrap(), "{}", c["name"]);
        }
        for c in v["closed"].as_array().unwrap() {
            let got = is_closed(
                c["successor"].as_bool().unwrap(),
                c["channel_closed"].as_bool().unwrap(),
                c["t_end"].as_f64().unwrap(),
                c["now"].as_f64().unwrap(),
            );
            assert_eq!(got, c["closed_is"].as_bool().unwrap(), "{}", c["name"]);
        }
    }

    #[test]
    fn the_mean_is_in_f32_and_the_threshold_is_strict() {
        assert_eq!(mean_confidence(&[]), None);
        assert!((mean_confidence(&[0.5, 1.0]).unwrap() - 0.75).abs() < 1e-6);
        // exactly the threshold in f32 is a plain paragraph, one step below it is dimmed
        assert!(!is_dimmed(&[DIM_BELOW, DIM_BELOW], true, false));
        let below = f32::from_bits(DIM_BELOW.to_bits() - 1);
        assert!(is_dimmed(&[below], true, false));
        assert!(
            !is_dimmed(&[0.1], false, false),
            "a growing paragraph is plain"
        );
        assert!(!is_dimmed(&[0.1], true, true), "an alarm is never dimmed");
        assert!(!is_dimmed(&[], true, false));
    }

    #[test]
    fn a_paragraph_closes_by_a_successor_by_its_channel_or_after_more_than_the_gap() {
        assert!(is_closed(true, false, 10.0, 10.0));
        assert!(is_closed(false, true, 10.0, 10.0));
        assert!(
            !is_closed(false, false, 10.0, 13.0),
            "exactly 3.0 s stay in it"
        );
        assert!(is_closed(false, false, 10.0, 13.01));
    }
}
