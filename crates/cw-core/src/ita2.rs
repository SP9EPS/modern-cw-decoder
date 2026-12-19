//! ITA2 / US-TTY (Baudot) alphabet for RTTY and its mapping to the tokens of SPEC §2 (SPEC §17.2–§17.4).

use crate::error::CoreError;
use crate::token::SPACE;

/// The LTRS shift code.
pub const LTRS: u8 = 31;
/// The FIGS shift code.
pub const FIGS: u8 = 27;
/// The space code.
pub const SPACE_CODE: u8 = 4;
/// The line feed code (it gives the space token, SPEC §17.4).
pub const LF_CODE: u8 = 2;
/// The carriage return code (it gives the space token, SPEC §17.4).
pub const CR_CODE: u8 = 8;
/// Number of 5-bit codes.
pub const N_CODES: usize = 32;

/// Shift state of an RTTY transmitter or receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    /// Letters.
    Letters,
    /// Figures.
    Figures,
}

/// True for the codes that end a line of text: LF and CR (SPEC §17.4). Their token is still the space.
pub fn is_line_break(code: u8) -> bool {
    code == LF_CODE || code == CR_CODE
}

/// Meaning of one code in one shift state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A token of SPEC §2 (CR and LF map to the space token).
    Token(u8),
    /// A shift code.
    Shift(Shift),
    /// NUL: nothing.
    Nothing,
    /// A character without a token (D3): dropped and counted. The char is for statistics only.
    Dropped(char),
}

use Entry::{Dropped as D, Nothing as N, Token as T};

const LETTERS: [Entry; N_CODES] = [
    N,
    T(6),
    T(SPACE),
    T(2),
    T(SPACE),
    T(20),
    T(10),
    T(22),
    T(SPACE),
    T(5),
    T(19),
    T(11),
    T(15),
    T(7),
    T(4),
    T(12),
    T(21),
    T(27),
    T(13),
    T(24),
    T(9),
    T(26),
    T(17),
    T(18),
    T(16),
    T(3),
    T(8),
    Entry::Shift(Shift::Figures),
    T(14),
    T(25),
    T(23),
    Entry::Shift(Shift::Letters),
];

const FIGURES: [Entry; N_CODES] = [
    N,
    T(31),
    T(SPACE),
    T(44),
    T(SPACE),
    D('\u{7}'),
    T(36),
    T(35),
    T(SPACE),
    D('$'),
    T(32),
    D('\''),
    T(41),
    D('!'),
    D(':'),
    D('('),
    T(33),
    D('"'),
    D(')'),
    T(30),
    D('#'),
    T(34),
    T(28),
    T(29),
    T(37),
    T(39),
    D('&'),
    Entry::Shift(Shift::Figures),
    T(40),
    T(38),
    D(';'),
    Entry::Shift(Shift::Letters),
];

/// Meaning of `code` in the shift state `shift` (SPEC §17.2). Codes above 31 are an error.
pub fn lookup(code: u8, shift: Shift) -> Result<Entry, CoreError> {
    let table = match shift {
        Shift::Letters => &LETTERS,
        Shift::Figures => &FIGURES,
    };
    table
        .get(usize::from(code))
        .copied()
        .ok_or(CoreError::InvalidToken(code))
}

/// The code of a token and the shift it needs (`None` for the space, which is the same in both).
/// `None` for tokens without an RTTY code (`=`, `+`, prosigns, blank, ids outside the vocabulary).
pub fn code_of(token: u8) -> Option<(u8, Option<Shift>)> {
    if token == SPACE {
        return Some((SPACE_CODE, None));
    }
    let find = |table: &[Entry; N_CODES]| {
        (0u8..32).find(|&c| table[usize::from(c)] == Entry::Token(token) && c != 2 && c != 8)
    };
    if let Some(c) = find(&LETTERS) {
        return Some((c, Some(Shift::Letters)));
    }
    find(&FIGURES).map(|c| (c, Some(Shift::Figures)))
}

/// The five bits of a code in transmission order (`b1` first, SPEC §17.2); `true` = mark.
pub fn code_bits(code: u8) -> [bool; 5] {
    let mut out = [false; 5];
    for (i, b) in out.iter_mut().enumerate() {
        *b = (code >> i) & 1 == 1;
    }
    out
}

fn encode_impl(tokens: &[u8], usos: bool, lossy: bool) -> Result<Vec<u8>, CoreError> {
    let mut out = vec![LTRS];
    let mut state = Shift::Letters;
    for &tok in tokens {
        let Some((code, need)) = code_of(tok) else {
            if lossy {
                continue;
            }
            return Err(CoreError::InvalidToken(tok));
        };
        match need {
            None => {
                out.push(code);
                if usos {
                    state = Shift::Letters;
                }
            }
            Some(shift) => {
                if shift != state {
                    out.push(match shift {
                        Shift::Letters => LTRS,
                        Shift::Figures => FIGS,
                    });
                    state = shift;
                }
                out.push(code);
            }
        }
    }
    Ok(out)
}

/// Tokens → codes per SPEC §17.3 (leading LTRS, shift codes only when needed, USOS assumed at the
/// receiver when `usos`). A token without a code is an error.
pub fn encode(tokens: &[u8], usos: bool) -> Result<Vec<u8>, CoreError> {
    encode_impl(tokens, usos, false)
}

/// Like [`encode`], but tokens without a code are skipped.
pub fn encode_lossy(tokens: &[u8], usos: bool) -> Vec<u8> {
    encode_impl(tokens, usos, true).unwrap_or_default()
}

/// Receiver-side code decoder with its shift state (SPEC §17.4).
#[derive(Clone, Debug)]
pub struct Decoder {
    shift: Shift,
    usos: bool,
    dropped: u64,
}

impl Decoder {
    /// A decoder in the LTRS state; `usos` = unshift on space.
    pub fn new(usos: bool) -> Self {
        Decoder {
            shift: Shift::Letters,
            usos,
            dropped: 0,
        }
    }

    /// Current shift state.
    pub fn shift(&self) -> Shift {
        self.shift
    }

    /// Sets the shift state (e.g. a search hypothesis).
    pub fn set_shift(&mut self, shift: Shift) {
        self.shift = shift;
    }

    /// Characters without a token seen so far (D3).
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Consumes one code; returns the token it produces, if any.
    pub fn push(&mut self, code: u8) -> Result<Option<u8>, CoreError> {
        match lookup(code, self.shift)? {
            Entry::Shift(s) => {
                self.shift = s;
                Ok(None)
            }
            Entry::Nothing => Ok(None),
            Entry::Dropped(_) => {
                self.dropped += 1;
                Ok(None)
            }
            Entry::Token(t) => {
                if code == SPACE_CODE && self.usos {
                    self.shift = Shift::Letters;
                }
                Ok(Some(t))
            }
        }
    }
}

/// Decodes a whole code sequence from the LTRS state; returns the tokens and the dropped count.
pub fn decode_codes(codes: &[u8], usos: bool) -> Result<(Vec<u8>, u64), CoreError> {
    let mut dec = Decoder::new(usos);
    let mut out = Vec::new();
    for &c in codes {
        if let Some(t) = dec.push(c)? {
            out.push(t);
        }
    }
    Ok((out, dec.dropped()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::VOCAB;
    use crate::token::{decode, encode as text_encode};

    #[test]
    fn table_matches_spec() {
        let letters = "\0E\nA SIU\rDRJNFCKTZLWHYPQOBG\0MXV\0";
        for (c, ch) in letters.chars().enumerate() {
            let e = lookup(c as u8, Shift::Letters).unwrap();
            match ch {
                '\0' => assert!(matches!(e, Entry::Nothing | Entry::Shift(_)), "{c}"),
                '\n' | '\r' | ' ' => assert_eq!(e, Entry::Token(SPACE)),
                _ => assert_eq!(
                    e,
                    Entry::Token(text_encode(&ch.to_string()).unwrap()[0]),
                    "{c}"
                ),
            }
        }
        let figures = "\u{0}3\n- \u{7}87\r$4',!:(5\")2#6019?&\u{0}./;\u{0}";
        for (c, ch) in figures.chars().enumerate() {
            let e = lookup(c as u8, Shift::Figures).unwrap();
            match ch {
                '\0' => assert!(matches!(e, Entry::Nothing | Entry::Shift(_)), "{c}"),
                '\n' | '\r' | ' ' => assert_eq!(e, Entry::Token(SPACE)),
                _ => match text_encode(&ch.to_string()) {
                    Ok(t) => assert_eq!(e, Entry::Token(t[0]), "{c}"),
                    Err(_) => assert_eq!(e, Entry::Dropped(ch), "{c}"),
                },
            }
        }
        assert_eq!(
            lookup(LTRS, Shift::Figures).unwrap(),
            Entry::Shift(Shift::Letters)
        );
        assert_eq!(
            lookup(FIGS, Shift::Letters).unwrap(),
            Entry::Shift(Shift::Figures)
        );
        assert!(lookup(32, Shift::Letters).is_err());
    }

    #[test]
    fn every_token_roundtrips_or_has_no_code() {
        let mut with_code = 0;
        for tok in 0..VOCAB as u8 {
            match code_of(tok) {
                Some(_) => {
                    with_code += 1;
                    let codes = encode(&[tok], true).unwrap();
                    assert_eq!(decode_codes(&codes, true).unwrap().0, vec![tok], "{tok}");
                }
                None => assert!(tok == 0 || tok == 42 || tok == 43 || tok >= 45, "{tok}"),
            }
        }
        // space, 26 letters, 10 digits, / ? . , -
        assert_eq!(with_code, 42);
    }

    #[test]
    fn text_roundtrip_and_minimal_shifts() {
        let toks = text_encode("CQ TEST SP9ABC 599 15 TU").unwrap();
        for usos in [true, false] {
            let codes = encode(&toks, usos).unwrap();
            assert_eq!(decode_codes(&codes, usos).unwrap(), (toks.clone(), 0));
        }
        // "A1" = LTRS A FIGS 1; "A A" = LTRS A space A
        assert_eq!(
            encode(&text_encode("A1").unwrap(), true).unwrap(),
            vec![31, 3, 27, 23]
        );
        assert_eq!(
            encode(&text_encode("A A").unwrap(), true).unwrap(),
            vec![31, 3, 4, 3]
        );
        // with USOS the figure after a space needs FIGS again; without, it does not
        let t = text_encode("5 9").unwrap();
        assert_eq!(encode(&t, true).unwrap(), vec![31, 27, 16, 4, 27, 24]);
        assert_eq!(encode(&t, false).unwrap(), vec![31, 27, 16, 4, 24]);
    }

    #[test]
    fn lost_figs_turns_599_into_too() {
        let codes = encode(&text_encode("599").unwrap(), true).unwrap();
        assert_eq!(codes, vec![LTRS, FIGS, 16, 24, 24]);
        let damaged: Vec<u8> = codes.iter().copied().filter(|&c| c != FIGS).collect();
        assert_eq!(decode(&decode_codes(&damaged, true).unwrap().0), "TOO");
    }

    #[test]
    fn unencodable_tokens() {
        let t = text_encode("A=<SK>B").unwrap();
        assert_eq!(encode(&t, true), Err(CoreError::InvalidToken(42)));
        assert_eq!(encode_lossy(&t, true), vec![31, 3, 25]);
    }

    #[test]
    fn decoder_dropped_cr_lf_and_usos() {
        // FIGS $ CR LF, then space switches back to letters with USOS
        let (toks, dropped) = decode_codes(&[FIGS, 9, 8, 2, 4, 16], true).unwrap();
        assert_eq!(toks, vec![SPACE, SPACE, SPACE, 21]);
        assert_eq!(dropped, 1);
        let (toks, _) = decode_codes(&[FIGS, 4, 16], false).unwrap();
        assert_eq!(toks, vec![SPACE, 33]);
        let mut d = Decoder::new(true);
        d.set_shift(Shift::Figures);
        assert_eq!(d.shift(), Shift::Figures);
        assert_eq!(d.push(0).unwrap(), None);
        assert!(d.push(40).is_err());
    }

    #[test]
    fn only_lf_and_cr_break_a_line() {
        let breaks: Vec<u8> = (0..N_CODES as u8).filter(|&c| is_line_break(c)).collect();
        assert_eq!(breaks, vec![LF_CODE, CR_CODE]);
        // both give the space token in either shift state
        for shift in [Shift::Letters, Shift::Figures] {
            for c in breaks.iter().copied() {
                let mut d = Decoder::new(true);
                d.set_shift(shift);
                assert_eq!(d.push(c).unwrap(), Some(SPACE));
            }
        }
    }

    #[test]
    fn bits_lsb_first() {
        assert_eq!(code_bits(1), [true, false, false, false, false]);
        assert_eq!(code_bits(LTRS), [true; 5]);
        assert_eq!(code_bits(16), [false, false, false, false, true]);
    }
}
