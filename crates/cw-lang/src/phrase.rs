//! `DxScorer`: what an expedition keeps sending (its own callsign, a few fixed phrases, the
//! `UP n` listening instruction).

use crate::beam::Scorer;
use crate::words::tail_words;
use cw_core::token::SPACE;

/// Fixed words of DX operation.
pub const DX_PHRASES: [&str; 17] = [
    "UP", "TU", "QRZ", "QRZ?", "QRX", "EU", "NA", "SA", "AS", "AF", "OC", "JA", "QRP", "ONLY",
    "DX", "5NN", "ENN",
];
/// Bonus for a fixed phrase (tuned; start 1.0).
pub const PHRASE_BONUS: f32 = 1.0;
/// Bonus for the expedition's callsign (tuned). The first idea was 4.0, but then a callsign two
/// characters away at 80% each would be swapped for it (2 x ln 4 = 2.8 < 4); 2.5 keeps that
/// test (T10.3) and still decides a single uncertain character.
pub const DX_CALL_BONUS: f32 = 2.5;
/// Bonus for the number after `UP` (tuned; start 1.5, like an exchange field).
pub const UP_BONUS: f32 = 1.5;

/// Rewards the expedition's callsign, fixed phrases and `UP n`. It never punishes.
pub struct DxScorer {
    /// The expedition's callsign, upper case, if the operator gave one.
    pub dx_call: Option<String>,
    /// Fixed phrases.
    pub phrases: Vec<String>,
    /// Bonus for a phrase.
    pub phrase_bonus: f32,
    /// Bonus for the callsign.
    pub call_bonus: f32,
    /// Bonus for the number after `UP`.
    pub up_bonus: f32,
}

impl DxScorer {
    /// A scorer with the starting bonuses and the standard phrases.
    pub fn new(dx_call: Option<String>) -> Self {
        DxScorer {
            dx_call: dx_call.map(|c| c.to_uppercase()),
            phrases: DX_PHRASES.iter().map(|s| (*s).to_string()).collect(),
            phrase_bonus: PHRASE_BONUS,
            call_bonus: DX_CALL_BONUS,
            up_bonus: UP_BONUS,
        }
    }

    fn bonus(&self, prefix: &[u8]) -> f32 {
        let w = tail_words(prefix, 2);
        let Some(last) = w[0].as_deref() else {
            return 0.0;
        };
        if self.dx_call.as_deref() == Some(last) {
            return self.call_bonus;
        }
        if self.phrases.iter().any(|p| p == last) {
            return self.phrase_bonus;
        }
        // `UP 1`, `UP 5`: one or two digits after `UP`
        if w[1].as_deref() == Some("UP")
            && (1..=2).contains(&last.len())
            && last.chars().all(|c| c.is_ascii_digit())
            && last.parse::<u32>().is_ok_and(|v| v >= 1)
        {
            return self.up_bonus;
        }
        0.0
    }
}

impl Scorer for DxScorer {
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

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    #[test]
    fn call_phrases_and_up_numbers_are_rewarded_and_nothing_else() {
        let s = DxScorer::new(Some("3y0j".into()));
        assert_eq!(s.extend(&tok("CQ 3Y0J"), SPACE), DX_CALL_BONUS);
        assert_eq!(s.finish(&tok("3Y0J")), DX_CALL_BONUS);
        assert_eq!(s.finish(&tok("3Y0K")), 0.0);
        assert_eq!(s.finish(&tok("3Y0")), 0.0);
        for p in ["UP", "TU", "QRZ", "QRZ?", "5NN", "EU"] {
            assert_eq!(s.finish(&tok(p)), PHRASE_BONUS, "{p}");
        }
        assert_eq!(s.finish(&tok("UP 1")), UP_BONUS);
        assert_eq!(s.finish(&tok("TU UP 12")), UP_BONUS);
        for p in ["UP 0", "UP 123", "UP X", "TU 1", "UP5", "XYZ"] {
            assert_eq!(s.finish(&tok(p)), 0.0, "{p}");
        }
        assert_eq!(s.extend(&tok("UP"), tok("1")[0]), 0.0); // only a space ends a word
        let mut spaced = tok("UP");
        spaced.push(SPACE);
        assert_eq!(s.finish(&spaced), 0.0);
        // without a callsign the phrases still work
        let n = DxScorer::new(None);
        assert_eq!(n.finish(&tok("3Y0J")), 0.0);
        assert_eq!(n.finish(&tok("QRZ")), PHRASE_BONUS);
    }
}
