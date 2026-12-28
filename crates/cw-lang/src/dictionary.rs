//! A list of words (English and CW abbreviations) and a scorer that rewards a finished word that
//! is on it (T48.7, M48). The list is data (`databases/scowl-60.txt`, `databases/cw-abbrev.txt`);
//! the scorer never punishes a word that is not on it.

use crate::beam::Scorer;
use crate::calls::{last_word, CallBook, MAX_CALL_LEN};
use crate::error::LangError;
use cw_core::score::callsign_shaped;
use cw_core::token::{decode, encode, SPACE};
use std::path::Path;
use std::sync::Arc;

/// Longest word of a list that is kept, in bytes (the same limit as a line of a callsign book).
pub const MAX_WORD_LEN: usize = MAX_CALL_LEN;

/// What was read from the files of a [`WordList`] and what was dropped, for the report of a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordListStats {
    /// Words of the main list (SCOWL) that are on the list.
    pub words_kept: usize,
    /// Words of the main list dropped for being one letter long (only the abbreviation list may
    /// have those).
    pub words_one_letter: usize,
    /// Words of the main list dropped for a character outside the alphabet of the decoder
    /// (letters and digits only), or for being longer than [`MAX_WORD_LEN`].
    pub words_bad_chars: usize,
    /// Abbreviations that are on the list (a word that is also a word of the main list is counted
    /// in both).
    pub abbrev_kept: usize,
    /// Abbreviations dropped for a character outside the alphabet of the decoder or for length.
    pub abbrev_bad_chars: usize,
    /// Words of the list in all, each once.
    pub total: usize,
}

/// A set of words, sorted, for exact lookups. Built from a main list of words (SCOWL) and a list
/// of abbreviations of CW traffic.
///
/// A word of the main list that is one letter long is dropped: a bonus for the words `E` or `T`
/// would make the search cut single letters off longer words. The one-letter words that are
/// really words in traffic (`A`, `I`, `U`) come from the abbreviation list only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordList {
    words: Vec<String>,
    stats: WordListStats,
}

/// Whether `w` (already upper case) is made of the letters and digits of the decoder's alphabet only
/// and is not empty or too long.
fn in_alphabet(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= MAX_WORD_LEN
        && w.bytes().all(|b| b.is_ascii_alphanumeric())
        && encode(w).is_ok_and(|t| !t.contains(&SPACE) && decode(&t) == w)
}

/// The lines of a list as words: upper case, trimmed; empty lines and lines starting with `#` or
/// `!` are skipped; a BOM at the start is dropped; at most the capped number of bytes are read.
fn lines_of(bytes: &[u8]) -> Vec<String> {
    let cap = usize::try_from(cw_core::limits::MAX_TEXT_FILE_BYTES).unwrap_or(usize::MAX);
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(cap)]);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(['#', '!']))
        .map(str::to_ascii_uppercase)
        .collect()
}

impl WordList {
    /// A list from the bytes of a main list (one word per line) and of an abbreviation list (the
    /// same format). Words are made upper case; those with a character outside the alphabet of the
    /// decoder are dropped, and so are the one-letter words of the main list. Comment lines
    /// (`#`) and empty lines are ignored. Duplicates are dropped.
    pub fn from_bytes(words: &[u8], abbrev: &[u8]) -> Self {
        let mut stats = WordListStats::default();
        let mut all: Vec<String> = Vec::new();
        for w in lines_of(words) {
            if !in_alphabet(&w) {
                stats.words_bad_chars += 1;
            } else if w.len() == 1 {
                stats.words_one_letter += 1;
            } else {
                stats.words_kept += 1;
                all.push(w);
            }
        }
        for w in lines_of(abbrev) {
            if in_alphabet(&w) {
                stats.abbrev_kept += 1;
                all.push(w);
            } else {
                stats.abbrev_bad_chars += 1;
            }
        }
        all.sort();
        all.dedup();
        stats.total = all.len();
        WordList { words: all, stats }
    }

    /// Reads the files (each optional; at least one is needed to have words, none gives an empty
    /// list). The size of a file is capped as for the callsign book.
    pub fn load(words: Option<&Path>, abbrev: Option<&Path>) -> Result<Self, LangError> {
        let read = |p: Option<&Path>| -> Result<Vec<u8>, LangError> {
            match p {
                Some(p) => Ok(cw_core::limits::read_file_capped(
                    p,
                    cw_core::limits::MAX_TEXT_FILE_BYTES,
                )?),
                None => Ok(Vec::new()),
            }
        };
        Ok(Self::from_bytes(&read(words)?, &read(abbrev)?))
    }

    /// Whether `word` is on the list (case-insensitive).
    pub fn contains(&self, word: &str) -> bool {
        // the decoder's words are upper case already: no copy for them
        let upper: std::borrow::Cow<'_, str> = if word.bytes().any(|b| b.is_ascii_lowercase()) {
            word.to_ascii_uppercase().into()
        } else {
            word.into()
        };
        self.words
            .binary_search_by(|w| w.as_str().cmp(upper.as_ref()))
            .is_ok()
    }

    /// The words in alphabetical order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.words.iter().map(String::as_str)
    }

    /// Number of words.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    /// Whether the list is empty.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// What was read and what was dropped.
    pub fn stats(&self) -> WordListStats {
        self.stats
    }
}

/// Rewards a finished word that is on a [`WordList`]: once per word, when it ends (the next token
/// is a space, or the hypothesis ends). The reward is `bonus + letter_bonus * characters`; a fixed
/// part alone rewards cutting a word in two (`TO NIGHT` would get two bonuses, `TONIGHT` one), the
/// part per character does not. It never punishes a word that is not on the list.
///
/// A word that is a callsign of `book` gets nothing here: the callsign scorer rewards it, and the
/// two bonuses are not added (as in [`crate::calls::MemoryScorer`]). Nor does a word with the shape
/// of a callsign ([`cw_core::score::callsign_shaped`]): the memory of a channel remembers only such
/// words, so the word reward and the memory reward never meet on one word. A prosign (`<SK>`) ends the
/// word it stands in and is never matched (as [`crate::calls::CallScorer`] treats it).
pub struct WordScorer {
    list: Arc<WordList>,
    book: Option<Arc<CallBook>>,
    bonus: f32,
    letter_bonus: f32,
}

impl WordScorer {
    /// A scorer for `list` with the reward `bonus + letter_bonus * characters`. `book` is the
    /// callsign book of the callsign scorer of the same context, if there is one.
    pub fn new(
        list: Arc<WordList>,
        book: Option<Arc<CallBook>>,
        bonus: f32,
        letter_bonus: f32,
    ) -> Self {
        WordScorer {
            list,
            book,
            bonus,
            letter_bonus,
        }
    }

    /// The reward for the last word of `prefix` once it is finished.
    fn reward(&self, prefix: &[u8]) -> f32 {
        let Some(w) = last_word(prefix) else {
            return 0.0;
        };
        if w.is_empty() || !self.list.contains(&w) {
            return 0.0;
        }
        // callsigns are the business of the callsign and memory scorers
        if callsign_shaped(&w) || self.book.as_ref().is_some_and(|b| b.contains(&w)) {
            return 0.0;
        }
        self.bonus + self.letter_bonus * w.len() as f32
    }
}

impl Scorer for WordScorer {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        if next == SPACE {
            self.reward(prefix)
        } else {
            0.0
        }
    }

    fn finish(&self, prefix: &[u8]) -> f32 {
        self.reward(prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beam::{beam_search, NullScorer};
    use crate::calls::CombinedScorer;
    use cw_core::consts::VOCAB;

    fn tok(s: &str) -> Vec<u8> {
        encode(s).unwrap()
    }

    fn list(words: &str, abbrev: &str) -> WordList {
        WordList::from_bytes(words.as_bytes(), abbrev.as_bytes())
    }

    fn scorer(words: &str, abbrev: &str, bonus: f32, letter: f32) -> WordScorer {
        WordScorer::new(Arc::new(list(words, abbrev)), None, bonus, letter)
    }

    #[test]
    fn words_are_upper_cased_and_one_letter_words_come_from_the_abbreviations_only() {
        let l = list(
            "navy\nA\nI\nE\nworking\n  Antenna  \n",
            "# header\nu\nK\nTNX\n",
        );
        assert!(l.contains("NAVY") && l.contains("navy") && l.contains("ANTENNA"));
        assert!(l.contains("WORKING") && l.contains("TNX"));
        // one-letter words: only from the abbreviation list
        assert!(l.contains("U") && l.contains("K"));
        assert!(!l.contains("A") && !l.contains("I") && !l.contains("E"));
        let s = l.stats();
        assert_eq!(
            (s.words_kept, s.words_one_letter, s.words_bad_chars),
            (3, 3, 0)
        );
        assert_eq!((s.abbrev_kept, s.abbrev_bad_chars, s.total), (3, 0, 6));
        assert_eq!((l.len(), l.is_empty()), (6, false));
        let words: Vec<&str> = l.iter().collect();
        assert_eq!(words, ["ANTENNA", "K", "NAVY", "TNX", "U", "WORKING"]);
    }

    #[test]
    fn characters_outside_the_alphabet_and_long_words_are_dropped() {
        let long = "A".repeat(MAX_WORD_LEN + 1);
        let l = list(
            &format!("don't\ncaf\u{e9}\nabc def\nab-cd\n<sk>\nok\n{long}\n"),
            "qso/p\n73\n5nn\nbad!\n",
        );
        assert!(l.contains("OK") && l.contains("73") && l.contains("5NN"));
        assert_eq!(l.len(), 3);
        let s = l.stats();
        assert_eq!((s.words_kept, s.words_bad_chars), (1, 6));
        assert_eq!((s.abbrev_kept, s.abbrev_bad_chars), (2, 2));
        for w in ["DON'T", "ABC DEF", "AB-CD", "<SK>", "QSO/P"] {
            assert!(!l.contains(w));
        }
    }

    #[test]
    fn duplicates_and_comments_are_dropped_and_a_bom_is_skipped() {
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(b"navy\r\nNavy\r\n# comment\r\n!also\r\n\r\nship\r\n");
        let l = WordList::from_bytes(&raw, b"navy\ntnx\n");
        assert_eq!(l.len(), 3);
        assert!(l.contains("NAVY") && l.contains("SHIP") && l.contains("TNX"));
        // a word in both lists is counted in both statistics and once in the list
        assert_eq!(
            (l.stats().words_kept, l.stats().abbrev_kept, l.stats().total),
            (3, 2, 3)
        );
        assert!(WordList::from_bytes(b"", b"").is_empty());
        assert!(!WordList::default().contains("A"));
    }

    #[test]
    fn load_reads_the_files_and_a_missing_file_is_an_error() {
        let dir = cw_testkit::temp_dir().join(format!("cw-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, a) = (dir.join("w.txt"), dir.join("a.txt"));
        std::fs::write(&w, "navy\nship\n").unwrap();
        std::fs::write(&a, "tnx\na\n").unwrap();
        let both = WordList::load(Some(&w), Some(&a)).unwrap();
        let only_words = WordList::load(Some(&w), None).unwrap();
        let none = WordList::load(None, None).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(both, WordList::from_bytes(b"navy\nship\n", b"tnx\na\n"));
        assert_eq!(only_words.len(), 2);
        assert!(none.is_empty());
        assert!(WordList::load(Some(Path::new("no/such/words.txt")), None).is_err());
        assert!(WordList::load(None, Some(Path::new("no/such/abbrev.txt"))).is_err());
    }

    #[test]
    fn the_reward_is_paid_when_the_word_ends_and_never_punishes() {
        let sc = scorer("NAVY\nSHIP\n", "A\nTNX\n", 2.0, 0.0);
        // at a space
        assert_eq!(sc.extend(&tok("THE NAVY"), SPACE), 2.0);
        assert_eq!(sc.extend(&tok("A"), SPACE), 2.0);
        assert_eq!(sc.extend(&tok("THE NAVX"), SPACE), 0.0);
        // another character does not end the word
        assert_eq!(sc.extend(&tok("THE NAVY"), tok("S")[0]), 0.0);
        // an empty last word (after a space, or nothing at all) has no reward
        let mut spaced = tok("NAVY");
        spaced.push(SPACE);
        assert_eq!(sc.extend(&spaced, SPACE), 0.0);
        assert_eq!(sc.extend(&[], SPACE), 0.0);
        // only the part after the last space counts
        assert_eq!(sc.extend(&tok("NAVY XYZ"), SPACE), 0.0);
        // at the end of the hypothesis
        assert_eq!(sc.finish(&tok("THE NAVY")), 2.0);
        assert_eq!(sc.finish(&tok("THE NAVX")), 0.0);
        assert_eq!(sc.finish(&spaced), 0.0);
        assert_eq!(sc.finish(&[]), 0.0);
        // never negative
        for p in ["", "X", "QQQ QQ9QQQ", "NAV", "NAVYS", "1"] {
            assert!(sc.extend(&tok(p), SPACE) >= 0.0 && sc.finish(&tok(p)) >= 0.0);
        }
    }

    #[test]
    fn the_reward_has_a_fixed_part_and_a_part_per_character() {
        let l = Arc::new(list("NAVY\nTONIGHT\nTO\nNIGHT\n", ""));
        let fixed = WordScorer::new(Arc::clone(&l), None, 1.5, 0.0);
        let per_letter = WordScorer::new(Arc::clone(&l), None, 0.0, 0.5);
        let both = WordScorer::new(Arc::clone(&l), None, 1.0, 0.25);
        assert_eq!(fixed.finish(&tok("NAVY")), 1.5);
        assert_eq!(fixed.finish(&tok("TONIGHT")), 1.5);
        assert_eq!(per_letter.finish(&tok("NAVY")), 2.0);
        assert_eq!(per_letter.finish(&tok("TONIGHT")), 3.5);
        assert!((both.finish(&tok("NAVY")) - 2.0).abs() < 1e-6);
        assert!((both.finish(&tok("TONIGHT")) - 2.75).abs() < 1e-6);
        // a word cut in two pays the fixed part twice, the part per character the same in all
        let cut = |s: &WordScorer| s.extend(&tok("TO"), SPACE) + s.finish(&tok("TO NIGHT"));
        assert_eq!(cut(&fixed), 3.0);
        assert_eq!(cut(&per_letter), 3.5);
        assert_eq!(per_letter.finish(&tok("TONIGHT")), cut(&per_letter));
        // zero and zero is neutral
        let off = WordScorer::new(l, None, 0.0, 0.0);
        assert_eq!(off.finish(&tok("NAVY")), 0.0);
    }

    #[test]
    fn a_callsign_of_the_book_gets_no_word_reward() {
        // a book line need not have the shape of a callsign (`TNX` here); it is never paid twice
        let l = Arc::new(list("NAVY\nSP9ABC\nTNX\n", ""));
        let book = Arc::new(CallBook::from_calls([
            "SP9ABC".to_string(),
            "TNX".to_string(),
        ]));
        let sc = WordScorer::new(Arc::clone(&l), Some(Arc::clone(&book)), 2.0, 0.1);
        assert_eq!(sc.finish(&tok("SP9ABC")), 0.0);
        assert_eq!(sc.extend(&tok("SP9ABC"), SPACE), 0.0);
        assert_eq!(sc.finish(&tok("TNX")), 0.0);
        assert_eq!(sc.extend(&tok("TNX"), SPACE), 0.0);
        assert!((sc.finish(&tok("NAVY")) - 2.4).abs() < 1e-6);
        // without a book the word that is not callsign-shaped is rewarded
        let no_book = WordScorer::new(l, None, 2.0, 0.1);
        assert!((no_book.finish(&tok("TNX")) - 2.3).abs() < 1e-6);
        assert_eq!(no_book.finish(&tok("SP9ABC")), 0.0);
    }

    #[test]
    fn a_word_with_the_shape_of_a_callsign_gets_no_word_reward() {
        // on the list, not in any book: still nothing (the memory of a channel may reward it)
        let sc = scorer("NAVY\n", "5N9\n5NN\n73\nDL1ABC\n", 2.0, 0.0);
        assert_eq!(sc.finish(&tok("DL1ABC")), 0.0);
        assert_eq!(sc.extend(&tok("5N9"), SPACE), 0.0);
        // the reports the memory never keeps, and numbers, are words
        assert_eq!(sc.finish(&tok("5NN")), 2.0);
        assert_eq!(sc.finish(&tok("73")), 2.0);
        // and so the word reward and the memory reward of one word are never both paid
        let memory = crate::calls::MemoryScorer::new(["DL1ABC".to_string()], 2.0, None, 0.0);
        let both = CombinedScorer(vec![Box::new(sc), Box::new(memory)]);
        assert_eq!(both.finish(&tok("DL1ABC")), 2.0);
    }

    #[test]
    fn a_prosign_ends_the_word_and_is_never_matched() {
        let sc = scorer("NAVY\nSK\n", "", 2.0, 0.0);
        // `<SK>` is not the word SK, and the word it stands in is not matched
        assert_eq!(sc.finish(&tok("NAVY <SK>")), 0.0);
        assert_eq!(sc.finish(&tok("<SK>")), 0.0);
        assert_eq!(sc.extend(&tok("NAVY<SK>"), SPACE), 0.0);
        // a space after the prosign ends the (empty) word; the word after it is a word again
        assert_eq!(sc.finish(&tok("<SK> NAVY")), 2.0);
        assert_eq!(sc.finish(&tok("SK")), 2.0);
    }

    /// A row with the given probabilities by token (the rest impossible).
    fn row(p: &[(u8, f64)]) -> Vec<f32> {
        let mut r = vec![f32::NEG_INFINITY; VOCAB];
        for &(t, x) in p {
            r[usize::from(t)] = x.ln() as f32;
        }
        r
    }

    #[test]
    fn the_search_prefers_a_navy_to_anavy_when_the_model_gives_the_space_some_probability() {
        let t = |c: &str| tok(c)[0];
        let sure = |c: &str| row(&[(t(c), 0.97), (0, 0.03)]);
        // A, then a gap where blank 0.75 and the space 0.25, then N A V Y
        let gap = row(&[(0, 0.75), (SPACE, 0.25)]);
        let lp: Vec<f32> = [sure("A"), gap, sure("N"), sure("A"), sure("V"), sure("Y")].concat();
        let a_navy = tok("A NAVY");
        let anavy = tok("ANAVY");
        // without a bonus the space is not worth it: the acoustic model alone says ANAVY
        let plain = beam_search(&lp, 16, 4, &NullScorer);
        assert_eq!(plain[0].tokens, anavy);
        assert!(plain.iter().any(|h| h.tokens == a_navy));
        // with the word reward (A is an abbreviation, NAVY a word) the space wins
        let sc = scorer("NAVY\n", "A\n", 2.0, 0.0);
        let with = beam_search(&lp, 16, 4, &sc);
        assert_eq!(with[0].tokens, a_navy);
        // and so does it inside the sum of scorers the engine builds
        let combined = CombinedScorer(vec![Box::new(scorer("NAVY\n", "A\n", 2.0, 0.0))]);
        assert_eq!(beam_search(&lp, 16, 4, &combined)[0].tokens, a_navy);
        // the reward of ANAVY is zero: it is not a word
        assert_eq!(
            with.iter().find(|h| h.tokens == anavy).unwrap().log_ctx,
            0.0
        );
        // a bonus too small to outweigh the missing space changes nothing
        let weak = scorer("NAVY\n", "A\n", 0.2, 0.0);
        assert_eq!(beam_search(&lp, 16, 4, &weak)[0].tokens, anavy);
    }
}
