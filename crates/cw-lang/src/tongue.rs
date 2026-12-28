//! Whether a conversation is in English or in another language, by its finished words (SPEC §35, "Język rozmowy").
//!
//! The letters of a word tell it: a small table has for every letter after two others how much more likely it is in the foreign languages
//! together than in English. It is made of texts of the project (`docs/results/t745/letters.py`), and does not say which of the languages it is.

use cw_core::token::{decode, SPACE};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// From this sum on (nats) a conversation is foreign, and below the other one it is English again.
const ON: f32 = 3.5;
const OFF: f32 = 1.0;
/// The sum stays between these, so that a conversation may change its language in both directions. Below 0 it remembers that the words were English:
/// one odd word among them tells nothing.
const LEAST: f32 = -4.0;
const MOST: f32 = 7.0;
/// What one word tells at most, for another language and for English.
const WORD_FOREIGN: f32 = 5.0;
const WORD_ENGLISH: f32 = 3.5;
/// After one of these the next words may be a name or a town: so many that look foreign do not count, up to the end of the sentence.
const BEFORE_NAMES: [&str; 5] = ["NAME", "NAMES", "OP", "QTH", "TOWN"];
const NAMES: u8 = 2;
/// Longest word that is kept while its end has not come; no word has more letters.
const LONGEST: usize = 32;

/// The start of a word and the letters; the end of a word is the last column.
const SIGNS: usize = 27;
/// The table has `STEP` steps to a nat, written as signs around `ZERO`.
const STEP: f32 = 8.0;
const ZERO: u8 = b'P';

struct Letters {
    /// Words that never count.
    skip: BTreeSet<&'static str>,
    /// Rows of [`SIGNS`] for the last but one letter and the last one, 0 = the start of the word.
    rows: Vec<&'static [u8]>,
}

fn letters() -> &'static Letters {
    static LETTERS: OnceLock<Letters> = OnceLock::new();
    LETTERS.get_or_init(|| {
        let mut lines = include_str!("../data/tongue-v1.txt")
            .lines()
            .filter(|l| !l.starts_with("# "));
        let skip = lines.next().unwrap_or_default().split(' ').collect();
        Letters {
            skip,
            rows: lines.map(str::as_bytes).collect(),
        }
    })
}

/// How much more likely a word (capital letters) is in the foreign languages than in English (nats, at most what one word may tell); 0 for a
/// word that does not count: a single letter, an abbreviation of CW, and one with anything else than letters, such as a callsign.
pub fn evidence(word: &str) -> f32 {
    let table = letters();
    let is_word = word.len() > 1 && word.bytes().all(|c| c.is_ascii_uppercase());
    if !is_word || table.skip.contains(word) {
        return 0.0;
    }
    let signs = word.bytes().map(|c| usize::from(c - b'A'));
    let (mut a, mut b, mut sum) = (0, 0, 0.0);
    for c in signs.chain([SIGNS - 1]) {
        let step = table.rows.get(a * SIGNS + b).and_then(|r| r.get(c));
        sum += step.map_or(0.0, |x| (f32::from(*x) - f32::from(ZERO)) / STEP);
        (a, b) = (b, c + 1);
    }
    sum.clamp(-WORD_ENGLISH, WORD_FOREIGN)
}

/// What the words of a conversation have told about its language so far. It begins as English.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tongue {
    sum: f32,
    foreign: bool,
    /// The word whose end has not come (tokens).
    open: Vec<u8>,
    /// How many of the next words may be names.
    names: u8,
}

impl Tongue {
    /// Whether the conversation is in one of the foreign languages.
    pub fn is_foreign(&self) -> bool {
        self.foreign
    }

    /// The next piece of the text (tokens), as it stands after the piece before; `over` = its last word ends with it.
    pub fn hear(&mut self, text: &[u8], over: bool) {
        for t in text {
            match *t {
                SPACE => self.end_word(),
                t if self.open.len() < LONGEST => self.open.push(t),
                _ => {}
            }
        }
        if over {
            self.end_word();
        }
    }

    fn end_word(&mut self) {
        let word = decode(&std::mem::take(&mut self.open));
        if word == "=" || word == "." {
            self.names = 0;
        }
        let tells = evidence(&word);
        if BEFORE_NAMES.contains(&word.as_str()) {
            self.names = NAMES;
        } else if tells > 0.0 && self.names > 0 {
            self.names -= 1;
            return;
        }
        self.sum = (self.sum + tells).clamp(LEAST, MOST);
        self.foreign = self.sum >= if self.foreign { OFF } else { ON };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn after(tongue: &mut Tongue, text: &str) -> bool {
        tongue.hear(&encode(text).unwrap(), true);
        tongue.is_foreign()
    }

    fn is_foreign(text: &str) -> bool {
        after(&mut Tongue::default(), text)
    }

    const POLISH: &str = "DZIEKUJE ZA ZAWOLANIE = POGODA JEST DZISIAJ BARDZO DOBRA";
    const ENGLISH: &str = "THANKS FOR THE CALL = THE WEATHER HERE IS VERY NICE TODAY";

    #[test]
    fn the_table_is_whole() {
        let table = letters();
        assert_eq!(table.rows.len(), SIGNS * SIGNS);
        assert!(table.rows.iter().all(|r| r.len() == SIGNS));
        assert!(table.skip.contains("TNX") && !table.skip.contains("THE"));
    }

    #[test]
    fn words_tell_the_language() {
        for word in ["DZISIAJ", "WETTER", "POCASI", "TANAAN", "TIEMPO", "TEMPO"] {
            let e = evidence(word);
            assert!((-WORD_ENGLISH..=WORD_FOREIGN).contains(&e), "{word}");
        }
        assert!(evidence("DZISIAJ") > 2.0 && evidence("ZAWOLANIE") > 2.0);
        assert!(evidence("WEATHER") < -1.0 && evidence("THE") < -1.0);
    }

    #[test]
    fn what_is_no_word_of_a_language_does_not_count() {
        for word in [
            "", "A", "DZ", "TNX", "QTH", "599", "SP1ABC", "5NN", "?", "=", "DE",
        ] {
            let is_word = word == "DZ";
            assert_eq!(evidence(word) != 0.0, is_word, "{word}");
        }
    }

    #[test]
    fn a_conversation_is_english_until_its_words_tell_something_else() {
        assert!(!Tongue::default().is_foreign());
        assert!(!is_foreign("CQ CQ DE SP1ABC SP1ABC PSE K"));
        assert!(!is_foreign(ENGLISH));
        assert!(is_foreign(POLISH));
        assert!(is_foreign(
            "VIELEN DANK FUER DEN ANRUF = DAS WETTER IST HEUTE SEHR SCHLECHT"
        ));
    }

    #[test]
    fn it_may_change_in_both_directions() {
        let mut t = Tongue::default();
        for _ in 0..3 {
            assert!(after(&mut t, POLISH));
            assert!(!after(&mut t, ENGLISH));
        }
    }

    #[test]
    fn names_and_towns_after_their_word_do_not_count() {
        assert!(!is_foreign(
            "NAME IS KRZYSZTOF KRZYSZTOF = QTH SZCZECIN SZCZECIN"
        ));
        assert!(is_foreign("KRZYSZTOF KRZYSZTOF SZCZECIN SZCZECIN"));
    }

    #[test]
    fn one_odd_word_in_an_english_conversation_does_not_change_it() {
        let mut t = Tongue::default();
        for text in [ENGLISH, "ZAWOLANIE", ENGLISH, "ZAWOLANIE"] {
            assert!(!after(&mut t, text));
        }
        // at the start, when nothing is known, it is enough
        assert!(is_foreign("ZAWOLANIE"));
        assert!(after(&mut t, POLISH));
    }

    #[test]
    fn a_text_in_pieces_tells_the_same() {
        let whole = encode(&format!("{POLISH} {ENGLISH} {POLISH}")).unwrap();
        for size in [1, 2, 5, 13] {
            let (mut one, mut pieces) = (Tongue::default(), Tongue::default());
            one.hear(&whole, true);
            for piece in whole.chunks(size) {
                pieces.hear(piece, false);
            }
            pieces.hear(&[], true);
            assert_eq!(one, pieces);
        }
    }
}
