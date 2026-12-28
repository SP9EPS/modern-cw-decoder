//! The sign `=` (BT), the break between two parts of a message, is never a part of a word (SPEC §35, "Słowa sklejone"): `FUN=` was sent
//! as `FUN =`.

use super::calls::CallTree;
use cw_core::token::SPACE;

/// The token of `=`.
pub(super) const BREAK: u8 = 42;
/// B and T: sent as one sign they are `=`.
const BT: [u8; 2] = [3, 21];

/// What stands after the last break of a text, and what stands before the first one.
pub(super) fn after_last(text: &[u8]) -> &[u8] {
    text.rsplit(|t| *t == BREAK).next().unwrap_or_default()
}

/// See [`after_last`].
pub(super) fn before_first(text: &[u8]) -> &[u8] {
    text.split(|t| *t == BREAK).next().unwrap_or_default()
}

/// Whether a space is missing before the token `i` of a text, because it or the one before it is a break. Not before a break that may be the
/// last two letters of a callsign of the list, `W1ABT` read as `W1A=`: `W1A` would be a callsign that nobody has sent.
fn is_missing(calls: &CallTree, text: &[u8], i: usize) -> bool {
    let (Some(&a), Some(&b)) = (i.checked_sub(1).and_then(|k| text.get(k)), text.get(i)) else {
        return false;
    };
    if a == SPACE || b == SPACE || a != BREAK && b != BREAK {
        return false;
    }
    let word = text[..i].rsplit(|t| *t == SPACE || *t == BREAK).next();
    let is_call = || calls.is_call(&[word.unwrap_or_default(), &BT].concat());
    a == BREAK || !is_call()
}

/// Whether a space is missing between the text that ends with `before` and the one that begins with `after`.
pub(super) fn is_border(calls: &CallTree, before: &[u8], after: &[u8]) -> bool {
    is_missing(calls, &[before, after].concat(), before.len())
}

/// Whether [`apart`] changes a text.
pub(super) fn is_glued(calls: &CallTree, before: &[u8], text: &[u8]) -> bool {
    let all = [before, text].concat();
    (before.len() + 1..all.len()).any(|i| is_missing(calls, &all, i))
}

/// Puts a space before and after every break inside a text (tokens). `before` = the start of its first word in the texts before it. `times` = those of the tokens, or none; a new space has the time of the
/// token before it.
pub(super) fn apart(calls: &CallTree, before: &[u8], tokens: &mut Vec<u8>, times: &mut Vec<f64>) {
    let all = [before, tokens].concat();
    for i in (1..tokens.len()).rev() {
        if is_missing(calls, &all, before.len() + i) {
            tokens.insert(i, SPACE);
            if let Some(t) = times.get(i - 1).copied() {
                times.insert(i, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::decode;

    /// The tokens of a text; unlike in [`cw_core::token::encode`] the spaces at its ends stay.
    fn encode(text: &str) -> Vec<u8> {
        let words = text.split(' ').map(cw_core::token::encode);
        words.map(Result::unwrap).collect::<Vec<_>>().join(&SPACE)
    }

    #[test]
    fn a_break_is_a_word_of_its_own() {
        assert_eq!([encode("="), encode("BT")], [vec![BREAK], BT.to_vec()]);
        let calls = CallTree::new(["W1ABT", "K1ABC"]);
        for (text, want) in [
            ("MORE FUN= EVERY", "MORE FUN = EVERY"),
            ("K =NAME IS", "K = NAME IS"),
            ("RIG=ILOOK", "RIG = ILOOK"),
            ("CPY?=5NN", "CPY? = 5NN"),
            ("=TU==K=", "= TU = = K ="),
            // "W1ABT" with its last two letters in one is no "W1A"
            ("DE W1A= K", "DE W1A= K"),
            ("DE W1A=TNX", "DE W1A= TNX"),
            ("K1ABC=TNX", "K1ABC = TNX"),
            // nothing is missing
            ("A = B", "A = B"),
            ("=", "="),
            (" =", " ="),
            ("SP9ABC 5NN<AR>", "SP9ABC 5NN<AR>"),
            ("", ""),
        ] {
            let (had, want) = (encode(text), encode(want));
            assert_eq!(is_glued(&calls, &[], &had), had != want, "{text}");
            let mut times: Vec<f64> = (0..had.len()).map(|i| i as f64).collect();
            let mut found = had.clone();
            apart(&calls, &[], &mut found, &mut times);
            assert_eq!(decode(&found), decode(&want));
            assert!(times.len() == found.len() && times.is_sorted(), "{text}");
            // the letters keep their times
            let letters = |t: &[u8]| t.iter().filter(|t| **t != SPACE).count();
            assert_eq!(letters(&found), letters(&had));
            // a text without times gets none
            let (mut again, mut none) = (had, Vec::new());
            apart(&calls, &[], &mut again, &mut none);
            assert!(again == found && none.is_empty() && !is_glued(&calls, &[], &found));
        }
    }

    #[test]
    fn a_new_space_has_the_time_of_the_sign_before_it() {
        let calls = CallTree::new([]);
        let mut tokens = encode("A=B");
        let mut times = vec![1.0, 2.0, 3.0];
        apart(&calls, &[], &mut tokens, &mut times);
        assert_eq!(decode(&tokens), "A = B");
        for (t, want) in times.iter().zip([1.0, 1.0, 2.0, 2.0, 3.0]) {
            assert!((t - want).abs() < 1e-9);
        }
    }

    #[test]
    fn a_space_is_missing_between_two_texts_when_a_break_stands_there() {
        let calls = CallTree::new(["W1ABT"]);
        let is = |a: &str, b: &str| is_border(&calls, &encode(a), &encode(b));
        assert!(is("FUN=", "TNX") && is("FUN", "=") && is("=", "="));
        assert!(!is("FUN", "TNX") && !is("", "=") && !is("=", ""));
        assert!(!is("DE W1A", "=") && is("DE W1A=", "TNX") && is("W1A FUN", "="));
        assert!(!is("= ", "TNX") && !is("FUN", " ="));
    }

    #[test]
    fn the_word_at_a_border_ends_at_a_break() {
        let ends = |text: &str| {
            let t = encode(text);
            [after_last(&t), before_first(&t)].map(decode)
        };
        assert_eq!(ends("TU=K1ABC"), ["K1ABC", "TU"]);
        assert_eq!(ends("A=B=C"), ["C", "A"]);
        assert_eq!(ends("K1ABC"), ["K1ABC", "K1ABC"]);
        assert_eq!(ends("="), ["", ""]);
    }
}
