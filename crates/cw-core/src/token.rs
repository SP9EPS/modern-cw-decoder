//! Tokens and text conversion (SPEC §2).

use crate::consts::VOCAB;
use crate::error::CoreError;
use crate::morse::TABLE;

/// CTC blank token.
pub const BLANK: u8 = 0;
/// Word space token.
pub const SPACE: u8 = 1;

/// Text form of a token ("A", "/", "<SK>", " "); None for BLANK and ids >= VOCAB.
pub fn token_str(token: u8) -> Option<&'static str> {
    if token == BLANK || token as usize >= VOCAB {
        return None;
    }
    Some(TABLE[token as usize].0)
}

/// True for the tokens written as `<..>`: `<SK>`, `<KN>`, `<AS>` and `<ERR>` (SPEC §2).
pub fn is_prosign(token: u8) -> bool {
    token_str(token).is_some_and(|s| s.len() > 1 && s.starts_with('<'))
}

fn prosign_token(name: &str) -> Option<u8> {
    match name {
        "SK" => Some(45),
        "KN" => Some(46),
        "AS" => Some(47),
        "ERR" => Some(48),
        "AR" => Some(43),
        "BT" => Some(42),
        _ => None,
    }
}

fn char_token(c: char) -> Option<u8> {
    if c.len_utf8() != 1 {
        return None;
    }
    let mut buf = [0u8; 4];
    let s: &str = c.encode_utf8(&mut buf);
    TABLE
        .iter()
        .enumerate()
        .skip(2)
        .take(VOCAB - 2)
        .find(|(_, e)| e.0.len() == 1 && e.0 == s)
        .and_then(|(i, _)| u8::try_from(i).ok())
}

fn parse(text: &str, lossy: bool) -> Result<Vec<u8>, CoreError> {
    let upper = text.to_uppercase();
    let chars: Vec<char> = upper.chars().collect();
    let mut out: Vec<u8> = Vec::new();
    let mut pending_space = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            pending_space = true;
            i += 1;
            continue;
        }
        let (tok, next) = if c == '<' {
            match chars[i + 1..].iter().position(|&x| x == '>') {
                Some(off) => {
                    let name: String = chars[i + 1..i + 1 + off].iter().collect();
                    let end = i + 1 + off + 1;
                    match prosign_token(&name) {
                        Some(t) => (Some(t), end),
                        None if lossy => (None, end),
                        None => return Err(CoreError::UnknownProsign(name)),
                    }
                }
                None if lossy => (None, i + 1),
                None => return Err(CoreError::UnknownChar('<')),
            }
        } else {
            match char_token(c) {
                Some(t) => (Some(t), i + 1),
                None if lossy => (None, i + 1),
                None => return Err(CoreError::UnknownChar(c)),
            }
        };
        i = next;
        if let Some(t) = tok {
            if pending_space && !out.is_empty() {
                out.push(SPACE);
            }
            pending_space = false;
            out.push(t);
        }
    }
    Ok(out)
}

/// Parse text into tokens per SPEC §2 (uppercasing, aliases <AR>/<BT>,
/// whitespace runs -> one SPACE, leading/trailing spaces dropped).
/// Unknown characters -> Err.
pub fn encode(text: &str) -> Result<Vec<u8>, CoreError> {
    parse(text, false)
}

/// Like encode, but silently skips unknown characters and unknown <...> groups.
pub fn encode_lossy(text: &str) -> Vec<u8> {
    parse(text, true).unwrap_or_default()
}

/// Tokens -> text. BLANK and invalid ids are skipped.
pub fn decode(tokens: &[u8]) -> String {
    tokens.iter().filter_map(|&t| token_str(t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_roundtrip() {
        let t = encode("cq  de sp9abc <ar>").unwrap();
        assert_eq!(decode(&t), "CQ DE SP9ABC +");
        assert_eq!(t[0], 4);
        assert_eq!(*t.last().unwrap(), 43);
    }

    #[test]
    fn spaces() {
        assert_eq!(encode(" a ").unwrap(), vec![2]);
        assert_eq!(encode("").unwrap(), Vec::<u8>::new());
        assert_eq!(encode("a \t b").unwrap(), vec![2, SPACE, 3]);
    }

    #[test]
    fn errors_and_lossy() {
        assert_eq!(encode("A#"), Err(CoreError::UnknownChar('#')));
        assert_eq!(encode_lossy("A#B"), vec![2, 3]);
        assert!(matches!(encode("<XX>"), Err(CoreError::UnknownProsign(_))));
        assert_eq!(encode("<"), Err(CoreError::UnknownChar('<')));
        assert_eq!(encode_lossy("A<XX>B"), vec![2, 3]);
    }

    #[test]
    fn prosigns() {
        assert_eq!(decode(&[45]), "<SK>");
        assert_eq!(encode("<sk>").unwrap(), vec![45]);
        assert_eq!(encode("<bt>").unwrap(), vec![42]);
    }

    #[test]
    fn is_prosign_marks_exactly_the_angle_bracket_tokens() {
        let marked: Vec<u8> = (0..=255u8).filter(|&t| is_prosign(t)).collect();
        assert_eq!(marked, vec![45, 46, 47, 48]);
        assert!(!is_prosign(BLANK) && !is_prosign(SPACE));
        assert!(!is_prosign(42) && !is_prosign(43) && !is_prosign(44));
    }

    #[test]
    fn token_str_bounds() {
        assert_eq!(token_str(BLANK), None);
        assert_eq!(token_str(SPACE), Some(" "));
        assert_eq!(token_str(49), None);
        assert_eq!(decode(&[0, 2, 200]), "A");
    }
}
