//! `ExchangeScorer`: a bonus for the exchange of a contest QSO (a report, then a field that fits
//! the format the operator chose).

use crate::beam::Scorer;
use crate::error::LangError;
use crate::words::tail_words;
use cw_core::token::SPACE;
use serde::{Deserialize, Serialize};

/// Bonus for a finished report word (`5NN`, `599`, `ENN`) (tuned; start 1.0).
pub const REPORT_BONUS: f32 = 1.0;
/// Bonus for a finished field that fits the exchange format (tuned; start 1.5).
pub const FIELD_BONUS: f32 = 1.5;

/// What follows the report in the exchange.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExchangeFormat {
    /// A CQ zone, 1-40 (`5NN 15`).
    RstZone,
    /// A serial number, at least 1, up to four characters (`5NN 001`).
    RstSerial,
    /// One of the listed abbreviations (province, state, county).
    RstList(Vec<String>),
    /// Any field: only the report word is rewarded.
    RstAny,
    /// An ITU zone, 1-90 (`5NN 28`, IARU HF).
    RstItuZone,
    /// Transmitter power: a number (`100`, `1T0`) or `K`/`KW` with an optional number before it
    ///.
    RstPower,
    /// An age, two digits 01-99 (`5NN 25`); also glued to the report as in the rules' example
    /// (`5NN25`, `59925`; All Asian DX).
    RstAge,
    /// The field fits any of the formats (the exchange depends on who is sending).
    OneOf(Vec<ExchangeFormat>),
    /// The exchange has several fields after the report, in any order (CQ WW RTTY: zone and state/province): each field
    /// is checked against any of the formats; the cards read the first field after the report, the others are not read.
    AllOf(Vec<ExchangeFormat>),
}

/// Value of a numeric field written with the usual cut numbers (`T` = 0, `A` = 1, `N` = 9).
pub(crate) fn cut_number(w: &str) -> Option<u32> {
    if w.is_empty() || w.len() > 4 {
        return None;
    }
    let mut v = 0u32;
    for c in w.chars() {
        let d = match c {
            '0'..='9' => c.to_digit(10)?,
            'T' => 0,
            'A' => 1,
            'N' => 9,
            _ => return None,
        };
        v = v * 10 + d;
    }
    Some(v)
}

/// Whether `w` can be the number of an exchange: up to four digits and cut digits (`073`, `T7N`, `9A5N`). Some of them have the shape of a callsign.
pub fn is_exchange_number(w: &str) -> bool {
    cut_number(w).is_some()
}

/// Whether `w` is a report word.
pub fn is_report(w: &str) -> bool {
    matches!(w, "5NN" | "599" | "ENN")
}

impl ExchangeFormat {
    /// Whether `w` is a valid field for this format (`RstAny` has no field to check: `false`).
    pub fn field_matches(&self, w: &str) -> bool {
        match self {
            ExchangeFormat::RstZone => {
                w.len() <= 2 && cut_number(w).is_some_and(|v| (1..=40).contains(&v))
            }
            ExchangeFormat::RstSerial => cut_number(w).is_some_and(|v| v >= 1),
            ExchangeFormat::RstList(list) => list.iter().any(|x| x == w),
            ExchangeFormat::RstAny => false,
            ExchangeFormat::RstItuZone => {
                w.len() <= 2 && cut_number(w).is_some_and(|v| (1..=90).contains(&v))
            }
            ExchangeFormat::RstPower => {
                cut_number(w).is_some_and(|v| v >= 1) || {
                    let num = w.strip_suffix("KW").or_else(|| w.strip_suffix('K'));
                    num.is_some_and(|num| {
                        num.len() <= 2
                            && num.bytes().all(|b| b.is_ascii_digit())
                            && (num.is_empty() || num.bytes().any(|b| b != b'0'))
                    })
                }
            }
            ExchangeFormat::RstAge => w.len() == 2 && cut_number(w).is_some_and(|v| v >= 1),
            ExchangeFormat::OneOf(v) | ExchangeFormat::AllOf(v) => {
                v.iter().any(|f| f.field_matches(w))
            }
        }
    }

    /// The format of the first field after the report: the first format of an `AllOf`, the format itself for any other (T52.9).
    pub fn first_field(&self) -> &ExchangeFormat {
        match self {
            ExchangeFormat::AllOf(v) => v.first().map_or(self, ExchangeFormat::first_field),
            _ => self,
        }
    }

    /// The format of the second field of an `AllOf` (the formats after the first, as one `OneOf` when there are several), `None` for
    /// any other format (T52.9).
    pub fn second_field(&self) -> Option<ExchangeFormat> {
        match self {
            ExchangeFormat::AllOf(v) if v.len() == 2 => v.get(1).cloned(),
            ExchangeFormat::AllOf(v) if v.len() > 2 => Some(ExchangeFormat::OneOf(v[1..].to_vec())),
            _ => None,
        }
    }

    /// Whether `w` is a word of the second field of an `AllOf` and not of the first (T52.9): the zone `05` is the first field of CQ
    /// WW RTTY, `CA` the second. A word of letters that fits both is the second field (`TN`, Tennessee, would read as the cut zone 09);
    /// a word of digits that fits both is the first. Always `false` for a format that is not an `AllOf`, so that no other exchange reads
    /// a second field.
    pub fn is_second_field(&self, w: &str) -> bool {
        match (self, self.second_field()) {
            (ExchangeFormat::AllOf(_), Some(rest)) => {
                rest.field_matches(w)
                    && (!self.first_field().field_matches(w)
                        || !w.chars().all(|c| c.is_ascii_digit()))
            }
            _ => false,
        }
    }

    /// Whether the field can be a CQ zone (`RstZone`, also inside `OneOf`): the zone check of
    /// T10.4 runs only then.
    pub fn has_cq_zone(&self) -> bool {
        match self {
            ExchangeFormat::RstZone => true,
            ExchangeFormat::OneOf(v) | ExchangeFormat::AllOf(v) => {
                v.iter().any(ExchangeFormat::has_cq_zone)
            }
            _ => false,
        }
    }

    /// Whether `w` is a report with the field glued to it (`5NN25`): only `RstAge`, whose rules
    /// write the exchange that way.
    pub fn glued_matches(&self, w: &str) -> bool {
        match self {
            ExchangeFormat::RstAge => {
                w.len() == 5 && is_report(&w[..3]) && self.field_matches(&w[3..])
            }
            ExchangeFormat::OneOf(v) | ExchangeFormat::AllOf(v) => {
                v.iter().any(|f| f.glued_matches(w))
            }
            _ => false,
        }
    }

    /// Reads the abbreviations of `RstList` from text: one per line, `#` starts a comment, blank
    /// lines are skipped; every entry must be letters and digits. An empty list is an error.
    pub fn list_from_text(text: &str) -> Result<Vec<String>, LangError> {
        let mut out = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let w = line.to_uppercase();
            if !w.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(LangError::Invalid(format!(
                    "exchange list, line {}: '{line}' is not letters and digits",
                    i + 1
                )));
            }
            out.push(w);
        }
        if out.is_empty() {
            return Err(LangError::Invalid("the exchange list is empty".into()));
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}

/// Rewards a report word and the field after it. It never punishes: other words get `0.0`.
pub struct ExchangeScorer {
    /// Format of the field.
    pub format: ExchangeFormat,
    /// Bonus for the report word.
    pub report_bonus: f32,
    /// Bonus for a matching field.
    pub field_bonus: f32,
}

impl ExchangeScorer {
    /// A scorer with the starting bonuses.
    pub fn new(format: ExchangeFormat) -> Self {
        ExchangeScorer {
            format,
            report_bonus: REPORT_BONUS,
            field_bonus: FIELD_BONUS,
        }
    }

    /// The bonus for the word that has just ended: the last word of `prefix`. The automaton state
    /// is read from the last three words each time (a scorer has no state of its own).
    fn bonus(&self, prefix: &[u8]) -> f32 {
        let w = tail_words(prefix, 3);
        let Some(last) = w[0].as_deref() else {
            return 0.0;
        };
        if is_report(last) {
            return self.report_bonus;
        }
        if last.is_ascii() && self.format.glued_matches(last) {
            return self.report_bonus + self.field_bonus; // `5NN25`: report and field in one word
        }
        if let Some(prev) = w[1].as_deref() {
            if is_report(prev) && self.format.field_matches(last) {
                return self.field_bonus; // `5NN 15`
            }
            // the field repeated at once (`5NN 15 15`) counts like the first one
            if let Some(before) = w[2].as_deref() {
                if is_report(before) && prev == last && self.format.field_matches(last) {
                    return self.field_bonus;
                }
            }
        }
        0.0
    }
}

impl Scorer for ExchangeScorer {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        if next == SPACE {
            self.bonus(prefix)
        } else {
            0.0
        }
    }

    fn finish(&self, prefix: &[u8]) -> f32 {
        self.bonus(prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    #[test]
    fn a_number_of_an_exchange_has_digits_and_cut_digits_only() {
        for w in ["073", "T7N", "9A5N", "A6T3", "5"] {
            assert!(is_exchange_number(w), "{w}");
        }
        for w in ["", "K1T", "9A5K", "12345", "TU"] {
            assert!(!is_exchange_number(w), "{w}");
        }
    }

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    #[test]
    fn zone_field_accepts_1_to_40_with_cut_numbers_only() {
        let f = ExchangeFormat::RstZone;
        for ok in ["1", "5", "14", "15", "40", "A", "AT", "N", "1N", "T5"] {
            assert!(f.field_matches(ok), "{ok}");
        }
        for bad in [
            "", "0", "00", "41", "99", "100", "1H", "H", "SP", "5NN", "TT", "NN",
        ] {
            assert!(!f.field_matches(bad), "{bad}");
        }
    }

    #[test]
    fn serial_field_is_one_to_four_characters_of_a_positive_number() {
        let f = ExchangeFormat::RstSerial;
        for ok in ["1", "001", "T01", "123", "1234", "NNN", "AAAA"] {
            assert!(f.field_matches(ok), "{ok}");
        }
        for bad in ["", "0", "000", "TTT", "12345", "1H", "SP9"] {
            assert!(!f.field_matches(bad), "{bad}");
        }
    }

    #[test]
    fn list_field_needs_the_whole_word_and_any_has_no_field() {
        let f = ExchangeFormat::RstList(vec!["MAZ".into(), "SLK".into()]);
        assert!(f.field_matches("MAZ") && !f.field_matches("MA") && !f.field_matches("MAZZ"));
        assert!(!ExchangeFormat::RstAny.field_matches("15"));
    }

    #[test]
    fn list_files_follow_the_scp_format_and_bad_input_is_an_error() {
        let l = ExchangeFormat::list_from_text("# province\nmaz\n\n SLK \nmaz\n").unwrap();
        assert_eq!(l, vec!["MAZ", "SLK"]);
        assert!(ExchangeFormat::list_from_text("# only a comment\n\n").is_err());
        assert!(ExchangeFormat::list_from_text("").is_err());
        assert!(ExchangeFormat::list_from_text("MAZ\nSL K\n").is_err());
        let bom = ExchangeFormat::list_from_text("\u{feff}MAZ\n").unwrap();
        assert_eq!(bom, vec!["MAZ"]);
    }

    #[test]
    fn bonuses_follow_the_report_and_never_punish() {
        let s = ExchangeScorer::new(ExchangeFormat::RstZone);
        // the report word itself
        assert_eq!(s.extend(&tok("CQ SP9ABC 5NN"), SPACE), REPORT_BONUS);
        assert_eq!(s.finish(&tok("5NN")), REPORT_BONUS);
        assert_eq!(s.extend(&tok("599"), SPACE), REPORT_BONUS);
        assert_eq!(s.extend(&tok("ENN"), SPACE), REPORT_BONUS);
        // a fitting field right after it
        assert_eq!(s.extend(&tok("5NN 15"), SPACE), FIELD_BONUS);
        assert_eq!(s.finish(&tok("TU 5NN 14")), FIELD_BONUS);
        assert_eq!(s.finish(&tok("5NN AT")), FIELD_BONUS);
        // the same field repeated
        assert_eq!(s.extend(&tok("5NN 15 15"), SPACE), FIELD_BONUS);
        // a field that does not fit gets exactly what it would get without the scorer
        for bad in ["5NN 41", "5NN 00", "5NN 1H", "5NN SP9", "5NN 15 16"] {
            assert_eq!(s.finish(&tok(bad)), 0.0, "{bad}");
        }
        // no report before the number: no bonus
        assert_eq!(s.finish(&tok("TU 15")), 0.0);
        assert_eq!(s.finish(&tok("CQ 15 15")), 0.0);
        // a word is only finished by a space; other characters add nothing
        assert_eq!(s.extend(&tok("5NN 1"), tok("5")[0]), 0.0);
        // the empty last word and the empty prefix
        let mut spaced = tok("5NN");
        spaced.push(SPACE);
        assert_eq!(s.finish(&spaced), 0.0);
        assert_eq!(s.extend(&[], SPACE), 0.0);
        // never negative, whatever the prefix
        for p in ["", "5", "5NN 5NN", "ENN ENN ENN", "QQQ 5NN 99"] {
            assert!(
                s.extend(&tok(p), SPACE) >= 0.0 && s.finish(&tok(p)) >= 0.0,
                "{p}"
            );
        }
    }

    #[test]
    fn one_of_matches_when_any_member_matches_and_never_punishes() {
        let f = ExchangeFormat::OneOf(vec![
            ExchangeFormat::RstList(vec!["MAZ".into()]),
            ExchangeFormat::RstSerial,
        ]);
        assert!(f.field_matches("MAZ") && f.field_matches("123"));
        assert!(!f.field_matches("SP9") && !f.field_matches(""));
        assert!(!ExchangeFormat::OneOf(vec![]).field_matches("1"));
        let s = ExchangeScorer::new(f);
        // an uncertain field is rewarded exactly when one of the formats fits
        assert_eq!(s.finish(&tok("5NN MAZ")), FIELD_BONUS);
        assert_eq!(s.finish(&tok("5NN 123")), FIELD_BONUS);
        assert_eq!(s.finish(&tok("5NN SP9")), 0.0);
        assert_eq!(s.finish(&tok("5NN")), REPORT_BONUS);
    }

    #[test]
    fn any_format_rewards_the_report_only() {
        let s = ExchangeScorer::new(ExchangeFormat::RstAny);
        assert_eq!(s.finish(&tok("5NN")), REPORT_BONUS);
        assert_eq!(s.finish(&tok("5NN 15")), 0.0);
        let l = ExchangeScorer::new(ExchangeFormat::RstList(vec!["MAZ".into()]));
        assert_eq!(l.finish(&tok("5NN MAZ")), FIELD_BONUS);
        assert_eq!(l.finish(&tok("5NN MA")), 0.0);
    }
    #[test]
    fn itu_zone_power_and_age_fields() {
        let itu = ExchangeFormat::RstItuZone;
        for w in ["1", "28", "90", "T5", "9T", "8N"] {
            assert!(itu.field_matches(w), "{w}");
        }
        for w in ["0", "91", "NN", "100", "PZK"] {
            assert!(!itu.field_matches(w), "{w}");
        }
        let pw = ExchangeFormat::RstPower;
        for w in [
            "5", "100", "1T0", "1500", "K", "KW", "1K", "1KW", "2K", "15K",
        ] {
            assert!(pw.field_matches(w), "{w}");
        }
        for w in ["0", "KK", "WK", "0K", "123K", "W", "QRP", "10000"] {
            assert!(!pw.field_matches(w), "{w}");
        }
        let age = ExchangeFormat::RstAge;
        for w in ["01", "25", "99", "2T", "NN"] {
            assert!(age.field_matches(w), "{w}");
        }
        for w in ["1", "00", "100", "AB"] {
            assert!(!age.field_matches(w), "{w}");
        }
        assert!(
            age.glued_matches("5NN25") && age.glued_matches("59901") && age.glued_matches("ENN2T")
        );
        assert!(
            !age.glued_matches("5NN") && !age.glued_matches("5NN00") && !age.glued_matches("12345")
        );
        assert!(!ExchangeFormat::RstSerial.glued_matches("5NN25"));
        assert!(ExchangeFormat::OneOf(vec![ExchangeFormat::RstSerial, age]).glued_matches("5NN25"));
    }

    #[test]
    fn a_glued_report_and_age_gets_both_bonuses() {
        let s = ExchangeScorer::new(ExchangeFormat::RstAge);
        let r = REPORT_BONUS + FIELD_BONUS;
        assert!((s.bonus(&tok("TU 5NN25 ")) - r).abs() < 1e-6);
        assert!((s.bonus(&tok("TU 5NN 25 ")) - FIELD_BONUS).abs() < 1e-6);
        assert!(s.bonus(&tok("TU 5NN00 ")).abs() < 1e-6);
        // other formats give no bonus to a glued word
        let z = ExchangeScorer::new(ExchangeFormat::RstZone);
        assert!(z.bonus(&tok("TU 5NN15 ")).abs() < 1e-6);
    }
    #[test]
    fn only_formats_with_a_cq_zone_have_the_zone_check() {
        assert!(ExchangeFormat::RstZone.has_cq_zone());
        assert!(
            ExchangeFormat::OneOf(vec![ExchangeFormat::RstSerial, ExchangeFormat::RstZone])
                .has_cq_zone()
        );
        for f in [
            ExchangeFormat::RstSerial,
            ExchangeFormat::RstItuZone,
            ExchangeFormat::RstAny,
            ExchangeFormat::RstAge,
        ] {
            assert!(!f.has_cq_zone());
        }
    }
}
