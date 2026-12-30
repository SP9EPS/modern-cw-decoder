//! The language of a conversation (SPEC §35, "Język rozmowy"): the reader that knows the other languages, and what it is chosen by.

use super::SecondReader;
use crate::error::DecodeError;
use cw_core::timing::out_time;
use cw_lang::CharTable;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// After a longer silence it may be another station: the language is forgotten (s).
const FORGET_S: f64 = 120.0;

/// The knowledge about foreign conversations. It may come later than the reader: the page loads it when it is needed for the first time.
#[derive(Default)]
pub(super) struct Foreign {
    reader: OnceLock<Box<SecondReader>>,
    wanted: AtomicBool,
}

impl SecondReader {
    /// Gives a reader that knows conversations ([`SecondReader::with_talk`]) what it needs for those that are not in English: `table` = the character
    /// model of all other languages together; the ordinary words get their chances in it. `false` when it has that already or
    /// knows no conversations: then nothing changes. The channels that share the reader use it from their next reading on.
    pub fn learn_foreign(&self, table: Arc<CharTable>) -> Result<bool, DecodeError> {
        let Some(talk) = self.talk.as_ref().filter(|_| !self.knows_foreign()) else {
            return Ok(false);
        };
        let words = Arc::new(talk.words.in_model(&table, self.cfg.word_power));
        let calls = Arc::clone(&self.calls);
        // one letter is a word in many languages, and nobody knows here which (T67.58: the Italian "E")
        let mut cfg = self.cfg.clone();
        cfg.stray = 0.0;
        let other = SecondReader::new(cfg, Arc::clone(&self.table), calls)?;
        let mut other = other.with_talk(table, words);
        if let Some(t) = &mut other.talk {
            t.english = Some(Arc::clone(&talk.table));
        }
        Ok(self.foreign.reader.set(Box::new(other)).is_ok())
    }

    /// Whether it knows foreign conversations ([`SecondReader::learn_foreign`]).
    pub fn knows_foreign(&self) -> bool {
        self.foreign.reader.get().is_some()
    }

    /// Whether a conversation was in a foreign language and the reader did not know them.
    pub fn wants_foreign(&self) -> bool {
        self.foreign.wanted.load(Ordering::Relaxed) && !self.knows_foreign()
    }

    /// The reader for a conversation in a foreign language, when there is one.
    pub(super) fn for_foreign(&self) -> Option<&SecondReader> {
        self.foreign.reader.get().map(AsRef::as_ref)
    }

    /// The reader for a conversation in this language: itself when it does not know the foreign ones.
    pub(super) fn speaking(&self, foreign: bool) -> &SecondReader {
        self.for_foreign().filter(|_| foreign).unwrap_or(self)
    }

    /// A conversation is in a foreign language that it does not know.
    pub(super) fn wish_foreign(&self) {
        self.foreign.wanted.store(true, Ordering::Relaxed);
    }
}

/// Whether the language that was heard up to the row `done` (none = nothing was) still counts at the row `start`.
pub(super) fn is_same_talk(done: Option<u64>, start: u64) -> bool {
    done.is_some_and(|done| out_time(start) - out_time(done) < FORGET_S)
}

#[cfg(test)]
mod tests {
    use super::super::tests::reader;
    use super::super::SecondConfig;
    use super::*;

    #[test]
    fn a_reader_learns_the_foreign_conversations_once_and_only_when_it_knows_conversations() {
        let table = || Arc::new(CharTable::every_letter());
        let plain = reader(SecondConfig::default(), &[]);
        assert!(!plain.learn_foreign(table()).unwrap() && !plain.knows_foreign());
        let talk = plain.with_talk(table(), Arc::default());
        assert!(!talk.wants_foreign() && std::ptr::eq(talk.speaking(true), &talk));
        talk.wish_foreign();
        assert!(talk.wants_foreign());
        assert!(talk.learn_foreign(table()).unwrap());
        assert!(!talk.wants_foreign() && talk.knows_foreign());
        assert!(std::ptr::eq(talk.speaking(false), &talk));
        assert!(!std::ptr::eq(talk.speaking(true), &talk));
        // only the reader for the foreign ones has the model of the English ones beside its own
        let english = |r: &SecondReader| r.talk.as_ref().unwrap().english.clone();
        let own = &talk.talk.as_ref().unwrap().table;
        assert!(Arc::ptr_eq(&english(talk.speaking(true)).unwrap(), own));
        assert!(english(&talk).is_none());
        assert!(!talk.learn_foreign(table()).unwrap(), "it has them");
    }

    #[test]
    fn the_language_of_a_conversation_is_forgotten_after_two_minutes() {
        let rows = |s: f64| (s / 0.016) as u64;
        assert!(!is_same_talk(None, 0));
        assert!(is_same_talk(Some(1000), 1000 + rows(119.0)));
        assert!(!is_same_talk(Some(1000), 1000 + rows(121.0)));
    }
}
