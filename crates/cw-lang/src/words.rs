//! Words of a token sequence, for scorers that look at the last few words.

use crate::exchange::{cut_number, is_report};
use cw_core::score::callsign_shaped;
use cw_core::token::{token_str, SPACE};

/// What a finished word is, for colouring the transcript (T15.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordKind {
    /// Has the shape of a callsign (`SP9XYZ`, `SP9XYZ/P`).
    Call,
    /// A procedural word or a prosign (`CQ`, `DE`, `K`, `<AR>`).
    Proc,
    /// A report word (`5NN`, `599`, `ENN`).
    Report,
    /// Digits, possibly with the cut numbers `T`, `A`, `N` (`1TT`, `0123`).
    Number,
    /// Anything else.
    Plain,
}

impl WordKind {
    /// The name in JSON: `call`, `proc`, `report`, `number` or `plain`.
    pub fn as_str(self) -> &'static str {
        match self {
            WordKind::Call => "call",
            WordKind::Proc => "proc",
            WordKind::Report => "report",
            WordKind::Number => "number",
            WordKind::Plain => "plain",
        }
    }
}

/// The procedural words of CW practice (prosigns in angle brackets are recognised separately).
pub const PROC_WORDS: [&str; 34] = [
    "CQ", "DE", "K", "KN", "BK", "TU", "R", "QRZ", "QRL", "AGN", "PSE", "UP", "DN", "TEST", "73",
    "88", "GM", "GA", "GE", "GN", "OM", "ES", "HW", "CPY", "FB", "UR", "RST", "NAME", "OP", "QTH",
    "RIG", "ANT", "PWR", "WX",
];

/// A power figure with its unit (`100W`, `5W`, `1KW`): it has the shape of a callsign but is none (L8-d8).
pub fn is_power_word(word: &str) -> bool {
    let body = word
        .strip_suffix("KW")
        .or_else(|| word.strip_suffix('W'))
        .unwrap_or("");
    !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `word` has the shape of a callsign but is another thing a QSO is full of (R5, PR-4, PL-4, PD-9): a power figure
/// (`100W`), a band (`40M`, `160M`), a time in UTC (`1900Z`), a temperature (`25C`), an age (`AGE82`) or the name of a rig
/// (`IC7300`, `FT710`, `TS830S`, `FTDX101D`): a rig is a short model prefix and three or four digits, a callsign has one or two.
pub fn is_call_lookalike(word: &str) -> bool {
    if is_power_word(word) {
        return true;
    }
    let digits = |s: &str, lo: usize, hi: usize| {
        (lo..=hi).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
    };
    if let Some(d) = word.strip_suffix('M') {
        if digits(d, 1, 3) {
            return true;
        }
    }
    if let Some(d) = word.strip_suffix('Z') {
        if digits(d, 3, 4) {
            return true;
        }
    }
    if let Some(d) = word.strip_suffix('C').or_else(|| word.strip_suffix('F')) {
        if digits(d, 1, 3) {
            return true;
        }
    }
    if let Some(d) = word.strip_prefix("AGE") {
        if digits(d, 1, 3) {
            return true;
        }
    }
    // `UP5`, `DN10`: where a DX station listens
    if let Some(n) = word.strip_prefix("UP").or_else(|| word.strip_prefix("DN")) {
        if digits(n, 1, 3) {
            return true;
        }
    }
    ["FTDX", "IC", "FT", "TS", "TR", "KX", "SDR"]
        .iter()
        .any(|p| {
            word.strip_prefix(p).is_some_and(|rest| {
                let n = rest.bytes().take_while(u8::is_ascii_digit).count();
                (3..=4).contains(&n)
                    && rest[n..].len() <= 2
                    && rest[n..].bytes().all(|b| b.is_ascii_uppercase())
            })
        })
}

/// The radio of a word that is a radio and `ES` (and) sent without a gap, `K3` of `K3ES`: the decoder writes `K3 ES` so when the hand leaves a short
/// one. It has the shape of a callsign. `None` for every other word.
pub fn rig_before_es(word: &str) -> Option<&str> {
    let rig = word.strip_suffix("ES")?;
    let short = ["K1", "K2", "K3", "K3S", "K4", "KX1", "KX2", "KX3"].contains(&rig);
    // (a power or a band also looks like a callsign)
    let is_long = || rig.len() > 4 && !rig.ends_with(['M', 'Z', 'W']) && is_call_lookalike(rig);
    (short || is_long()).then_some(rig)
}

/// Classifies a finished word. Order: procedural words and prosigns, report words, short
/// numbers (`1TT` has the shape of a callsign but is a number), callsigns, other numbers
/// (at least one digit), the rest. The caller classifies a word only after its end is known.
pub fn classify(word: &str) -> WordKind {
    if PROC_WORDS.contains(&word)
        || (word.len() >= 3 && word.starts_with('<') && word.ends_with('>'))
    {
        return WordKind::Proc;
    }
    if is_report(word) {
        return WordKind::Report;
    }
    let number = cut_number(word).is_some() && word.bytes().any(|b| b.is_ascii_digit());
    if number && word.len() <= 3 {
        return WordKind::Number;
    }
    if callsign_shaped(word) && !is_call_lookalike(word) {
        return WordKind::Call;
    }
    if number {
        return WordKind::Number;
    }
    WordKind::Plain
}

/// Confidence below which a character of a word counts as unknown (`?`) when the word is judged
/// as a callsign: the value of the callsign tracker's default `min_conf` and of the transcript's
/// low-confidence limit.
pub const CALL_MIN_CONF: f32 = 0.6;

/// The word with every character whose confidence is below `min_conf` replaced by `?`. The
/// characters come as (text, confidence); a character with a longer text (a prosign) is kept as
/// it is or replaced as a whole.
pub fn mask_low_confidence<'a, I>(chars: I, min_conf: f32) -> String
where
    I: IntoIterator<Item = (&'a str, f32)>,
{
    chars
        .into_iter()
        .map(|(t, c)| if c < min_conf { "?" } else { t })
        .collect()
}

/// Whether a word, with its low-confidence characters already replaced by `?`, may count as a
/// callsign (a chip, a "worked" entry, the `call` colour): at least one known (not `?`) digit and
/// one known letter remain, and the known characters are not a report word (`5NN?`). So `TU?`
/// and `?` are not callsigns, while `SP9?`, `DL1?BC` and `SP9XYZ` are. Without `?` it only
/// checks the digit and the letter; the shape of the word is the business of [`classify`].
pub fn masked_call_ok(masked: &str) -> bool {
    let known: String = masked.chars().filter(|&c| c != '?').collect();
    known.chars().any(|c| c.is_ascii_digit())
        && known.chars().any(|c| c.is_ascii_alphabetic())
        && !(masked.contains('?') && is_report(&known))
}

/// [`classify`] for a word seen with its low-confidence characters masked: a word that is a
/// callsign by its raw text but fails [`masked_call_ok`] in its masked form is `Plain`; every
/// other kind is as [`classify`] says for `raw`.
pub fn classify_masked(raw: &str, masked: &str) -> WordKind {
    match classify(raw) {
        WordKind::Call if !masked_call_ok(masked) => WordKind::Plain,
        k => k,
    }
}

/// The last `n` words of `tokens`, the last (possibly unfinished) word first.
///
/// A word is the tokens between spaces, as text. An empty word (the sequence ends with a space)
/// and a word that holds a prosign or a token without a text form are `None`: they never match
/// anything. Words are not trimmed or case-folded (tokens are upper case already).
pub(crate) fn tail_words(tokens: &[u8], n: usize) -> Vec<Option<String>> {
    let mut out = Vec::with_capacity(n);
    let mut end = tokens.len();
    for _ in 0..n {
        let start = tokens[..end]
            .iter()
            .rposition(|&t| t == SPACE)
            .map_or(0, |i| i + 1);
        out.push(word_text(&tokens[start..end]));
        if start == 0 {
            // fewer than `n` words: the rest does not exist
            while out.len() < n {
                out.push(None);
            }
            break;
        }
        end = start - 1;
    }
    out
}

fn word_text(tokens: &[u8]) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    let mut w = String::new();
    for &t in tokens {
        let s = token_str(t)?;
        if s.starts_with('<') {
            return None;
        }
        w.push_str(s);
    }
    Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    #[test]
    fn a_radio_and_es_without_a_gap_is_no_callsign() {
        for (word, rig) in [
            ("K3ES", "K3"),
            ("KX3ES", "KX3"),
            ("IC7300ES", "IC7300"),
            ("FT817ES", "FT817"),
        ] {
            assert_eq!(rig_before_es(word), Some(rig));
        }
        for word in [
            "K5ES", "DL3ES", "W3ES", "K3", "ES", "YES", "100WES", "K3TES", "ES5ES",
        ] {
            assert_eq!(rig_before_es(word), None, "{word}");
        }
    }

    #[test]
    fn kind_names() {
        let names: Vec<&str> = [
            WordKind::Call,
            WordKind::Proc,
            WordKind::Report,
            WordKind::Number,
            WordKind::Plain,
        ]
        .into_iter()
        .map(WordKind::as_str)
        .collect();
        assert_eq!(names, ["call", "proc", "report", "number", "plain"]);
    }

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    #[test]
    fn words_come_out_last_first_and_missing_ones_are_none() {
        let w = tail_words(&tok("CQ TEST SP9ABC"), 3);
        assert_eq!(
            w,
            vec![
                Some("SP9ABC".into()),
                Some("TEST".into()),
                Some("CQ".into())
            ]
        );
        let w = tail_words(&tok("SP9ABC"), 3);
        assert_eq!(w, vec![Some("SP9ABC".into()), None, None]);
        assert_eq!(tail_words(&[], 2), vec![None, None]);
        let mut spaced = tok("CQ SP9ABC");
        spaced.push(SPACE);
        assert_eq!(tail_words(&spaced, 2), vec![None, Some("SP9ABC".into())]);
    }

    #[test]
    fn a_prosign_makes_its_word_unmatchable() {
        let sk = (0u8..=255).find(|&t| token_str(t) == Some("<SK>")).unwrap();
        let mut t = tok("5NN");
        t.push(SPACE);
        t.push(sk);
        assert_eq!(tail_words(&t, 2), vec![None, Some("5NN".into())]);
    }
}

#[cfg(test)]
mod classify_tests {
    use super::*;

    #[test]
    fn a_masked_word_is_a_callsign_only_with_a_known_digit_and_letter() {
        for w in ["SP9?", "DL1?BC", "DL2?XT", "SP9XYZ", "TA1???", "?P9"] {
            assert!(masked_call_ok(w), "{w}");
        }
        for w in ["TU?", "?", "???", "5NN?", "SP?XYZ", ""] {
            assert!(!masked_call_ok(w), "{w}");
        }
    }

    #[test]
    fn masking_by_confidence_and_the_class_of_a_masked_word() {
        let m = mask_low_confidence([("T", 0.9), ("U", 0.9), ("5", 0.4)], CALL_MIN_CONF);
        assert_eq!(m, "TU?");
        // exactly at the limit the character is known
        assert_eq!(mask_low_confidence([("5", 0.6)], CALL_MIN_CONF), "5");
        assert_eq!(classify("TU5"), WordKind::Call);
        assert_eq!(classify_masked("TU5", "TU?"), WordKind::Plain);
        assert_eq!(classify_masked("SP9XY5", "SP9XY?"), WordKind::Call);
        assert_eq!(classify_masked("SP9XYZ", "SP9XYZ"), WordKind::Call);
        // other kinds do not change
        assert_eq!(classify_masked("5NN", "5NN"), WordKind::Report);
        assert_eq!(classify_masked("CQ", "??"), WordKind::Proc);
        assert_eq!(classify_masked("HANS", "HA??"), WordKind::Plain);
    }

    #[test]
    fn calls() {
        for w in ["SP9XYZ", "SP9XYZ/P", "DL1ABC", "OK1ABC", "9A1A"] {
            assert_eq!(classify(w), WordKind::Call, "{w}");
        }
    }

    #[test]
    fn procedural_words_and_prosigns() {
        for w in [
            "K", "DE", "CQ", "TEST", "73", "<AR>", "<SK>", "<BT>", "<KN>",
        ] {
            assert_eq!(classify(w), WordKind::Proc, "{w}");
        }
    }

    #[test]
    fn reports() {
        for w in ["5NN", "599", "ENN"] {
            assert_eq!(classify(w), WordKind::Report, "{w}");
        }
    }

    #[test]
    fn numbers() {
        for w in ["1TT", "15", "0123", "2A", "123"] {
            assert_eq!(classify(w), WordKind::Number, "{w}");
        }
    }

    #[test]
    fn plain_words() {
        for w in ["E", "HANS", "BERLIN", "TT", "", "A"] {
            assert_eq!(classify(w), WordKind::Plain, "{w:?}");
        }
    }

    #[test]
    fn a_power_figure_is_not_a_callsign() {
        for w in ["100W", "5W", "1KW", "50W"] {
            assert!(is_power_word(w), "{w}");
        }
        for w in ["W1AW", "SP9XYZ", "5NN", "3W1A", "W", "KW", "100"] {
            assert!(!is_power_word(w), "{w}");
        }
        assert_ne!(classify("100W"), WordKind::Call);
        assert_eq!(classify("SP9XYZ"), WordKind::Call);
    }

    #[test]
    fn bands_times_temperatures_ages_and_rigs_are_not_callsigns() {
        for w in [
            "40M", "15M", "160M", "1900Z", "0830Z", "25C", "AGE82", "IC7300", "FT710", "TS830S",
            "FTDX101D", "FT991A", "KX3",
        ] {
            // KX3 has one digit: it stays a callsign shape
            let lookalike = is_call_lookalike(w);
            assert_eq!(lookalike, w != "KX3", "{w}");
        }
        for w in [
            "W1AW", "SP9XYZ", "IC8ABC", "FT5ABC", "TS1A", "3Y0J", "7M1ABC", "K3LR", "TR7W", "9A1A",
        ] {
            assert!(!is_call_lookalike(w), "{w}");
            assert_eq!(classify(w), WordKind::Call, "{w}");
        }
        for w in ["40M", "1900Z", "IC7300", "TS830S", "AGE82"] {
            assert_ne!(classify(w), WordKind::Call, "{w}");
        }
    }
}
