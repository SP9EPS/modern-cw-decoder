#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Checks against the REAL word lists (`databases/scowl-60.txt`, `databases/cw-abbrev.txt`): the
//! counts of what is kept and what is dropped, and the words the scorer is meant to reward.

use cw_lang::WordList;

fn real() -> WordList {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../databases");
    WordList::load(
        Some(&dir.join("scowl-60.txt")),
        Some(&dir.join("cw-abbrev.txt")),
    )
    .unwrap()
}

#[test]
fn the_real_lists_load_with_the_documented_counts() {
    let l = real();
    let s = l.stats();
    // scowl-60.txt has 79653 words; its two one-letter words (A, I) are dropped
    assert_eq!(
        (s.words_kept, s.words_one_letter, s.words_bad_chars),
        (79651, 2, 0)
    );
    assert_eq!(s.abbrev_bad_chars, 0);
    assert!(
        s.abbrev_kept >= 100 && s.abbrev_kept <= 200,
        "{}",
        s.abbrev_kept
    );
    // the counts SPEC gives (161 abbreviations, 19 of them also in SCOWL)
    assert_eq!((s.abbrev_kept, s.total), (161, 79_793));
    assert_eq!(l.len(), s.total);
    assert!(s.total <= s.words_kept + s.abbrev_kept);
}

#[test]
fn the_real_lists_know_conversation_words_and_cw_abbreviations() {
    let l = real();
    for w in [
        "NAVY", "TONIGHT", "WEATHER", "ANTENNA", "TNX", "QSO", "73", "5NN", "CONDX", "KN", "SK",
    ] {
        assert!(l.contains(w), "{w}");
    }
    // one-letter words come from the abbreviations only: A, I, U yes; E, T no; K and R are left
    // out on purpose (as words they split YOUR into YOU R and ASK into AS K)
    for w in ["A", "I", "U"] {
        assert!(l.contains(w), "{w}");
    }
    for w in ["E", "T", "N", "S", "K", "R"] {
        assert!(!l.contains(w), "{w}");
    }
    assert!(!l.contains("ANAVY"));
}
