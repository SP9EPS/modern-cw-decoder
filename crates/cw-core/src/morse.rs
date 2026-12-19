//! Morse table and timing (SPEC §2, §3).

use crate::consts::VOCAB;

/// `(text, pattern)` indexed by token id.
pub(crate) const TABLE: [(&str, &str); VOCAB] = [
    ("", ""),
    (" ", ""),
    ("A", ".-"),
    ("B", "-..."),
    ("C", "-.-."),
    ("D", "-.."),
    ("E", "."),
    ("F", "..-."),
    ("G", "--."),
    ("H", "...."),
    ("I", ".."),
    ("J", ".---"),
    ("K", "-.-"),
    ("L", ".-.."),
    ("M", "--"),
    ("N", "-."),
    ("O", "---"),
    ("P", ".--."),
    ("Q", "--.-"),
    ("R", ".-."),
    ("S", "..."),
    ("T", "-"),
    ("U", "..-"),
    ("V", "...-"),
    ("W", ".--"),
    ("X", "-..-"),
    ("Y", "-.--"),
    ("Z", "--.."),
    ("0", "-----"),
    ("1", ".----"),
    ("2", "..---"),
    ("3", "...--"),
    ("4", "....-"),
    ("5", "....."),
    ("6", "-...."),
    ("7", "--..."),
    ("8", "---.."),
    ("9", "----."),
    ("/", "-..-."),
    ("?", "..--.."),
    (".", ".-.-.-"),
    (",", "--..--"),
    ("=", "-...-"),
    ("+", ".-.-."),
    ("-", "-....-"),
    ("<SK>", "...-.-"),
    ("<KN>", "-.--."),
    ("<AS>", ".-..."),
    ("<ERR>", "........"),
];

/// Dot/dash pattern for a token, e.g. ".-" for A. None for BLANK, SPACE, invalid.
pub fn pattern(token: u8) -> Option<&'static str> {
    if token < 2 {
        return None;
    }
    TABLE.get(token as usize).map(|e| e.1)
}

/// Reverse lookup: pattern -> token. None if the pattern is not in the table.
pub fn token_for_pattern(pattern: &str) -> Option<u8> {
    if pattern.is_empty() {
        return None;
    }
    TABLE
        .iter()
        .position(|e| e.1 == pattern)
        .and_then(|i| u8::try_from(i).ok())
}

/// Dit length in seconds for a speed in WPM (SPEC §3).
pub fn dit_seconds(wpm: f64) -> f64 {
    1.2 / wpm
}

/// One element of a keyed character sequence, for [`morse_distance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Elem {
    Dit,
    Dah,
    Gap,
}

/// The elements of `tokens`: the dots and dashes of each character, a `Gap` between characters.
/// Tokens without a pattern (space, blank, unknown) are skipped.
fn elements(tokens: &[u8]) -> Vec<Elem> {
    let mut out = Vec::new();
    for &t in tokens {
        let Some(p) = pattern(t) else { continue };
        if !out.is_empty() {
            out.push(Elem::Gap);
        }
        out.extend(
            p.bytes()
                .map(|b| if b == b'.' { Elem::Dit } else { Elem::Dah }),
        );
    }
    out
}

/// Distance between two token sequences as the keying differs: an edit distance over dits,
/// dahs and gaps between characters. Dit/dah swap 1.0; adding or removing a dit or a dah 1.0;
/// adding or removing a gap 0.5; a gap against a dit or a dah 1.5. `S`-`H` is 1.0 and `AN`-`P`
/// 0.5, so a character glued from two (or split in two) is "near" in a way the plain edit
/// distance cannot say.
pub fn morse_distance(a: &[u8], b: &[u8]) -> f32 {
    let (x, y) = (elements(a), elements(b));
    let indel = |e: Elem| if e == Elem::Gap { 0.5 } else { 1.0 };
    let sub = |p: Elem, q: Elem| {
        if p == q {
            0.0
        } else if p == Elem::Gap || q == Elem::Gap {
            1.5
        } else {
            1.0
        }
    };
    let mut prev: Vec<f32> = Vec::with_capacity(y.len() + 1);
    prev.push(0.0);
    for e in &y {
        let last = prev.last().copied().unwrap_or(0.0);
        prev.push(last + indel(*e));
    }
    let mut cur = vec![0.0f32; y.len() + 1];
    for p in &x {
        cur[0] = prev[0] + indel(*p);
        for (j, q) in y.iter().enumerate() {
            let del = prev[j + 1] + indel(*p);
            let ins = cur[j] + indel(*q);
            let rep = prev[j] + sub(*p, *q);
            cur[j + 1] = del.min(ins).min(rep);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[y.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_unique_and_reversible() {
        for id in 2..=48u8 {
            let p = pattern(id).unwrap();
            assert_eq!(token_for_pattern(p), Some(id));
        }
        assert_eq!(token_for_pattern("......."), None);
        assert_eq!(token_for_pattern(""), None);
    }

    fn d(a: &str, b: &str) -> f32 {
        morse_distance(
            &crate::token::encode(a).unwrap(),
            &crate::token::encode(b).unwrap(),
        )
    }

    #[test]
    fn morse_distance_examples() {
        let cases = [
            ("S", "H", 1.0),
            ("5", "H", 1.0),
            ("B", "6", 1.0),
            ("E", "T", 1.0),
            ("AN", "P", 0.5),
            ("EE", "I", 0.5),
            ("A", "A", 0.0),
            ("SP9XYZ", "SP9XYS", 2.0),
        ];
        for (a, b, want) in cases {
            assert!((d(a, b) - want).abs() < 1e-6, "{a}-{b}: {}", d(a, b));
            assert!((d(b, a) - want).abs() < 1e-6, "symmetric {b}-{a}");
        }
        assert!((d("", "") - 0.0).abs() < 1e-6);
        // a gap against a dit costs 1.5: "E E" (dit gap dit) against "E" (dit) is a gap + dit = 1.5
        assert!((d("EE", "E") - 1.5).abs() < 1e-6);
        // spaces carry no pattern and are skipped
        assert!((d("S P", "SP") - 0.0).abs() < 1e-6);
    }

    #[test]
    fn known_patterns() {
        assert_eq!(pattern(6), Some("."));
        assert_eq!(pattern(28), Some("-----"));
        assert_eq!(pattern(48), Some("........"));
        assert_eq!(pattern(0), None);
        assert_eq!(pattern(1), None);
        assert_eq!(pattern(49), None);
    }

    #[test]
    fn table_layout() {
        assert_eq!(TABLE.len(), 49);
        for (i, c) in ('A'..='Z').enumerate() {
            assert_eq!(TABLE[2 + i].0, c.to_string());
        }
        for (i, c) in ('0'..='9').enumerate() {
            assert_eq!(TABLE[28 + i].0, c.to_string());
        }
    }

    #[test]
    fn dit_length() {
        assert!((dit_seconds(20.0) - 0.06).abs() < 1e-12);
    }
}
