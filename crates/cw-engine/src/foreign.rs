//! Conversations that are not in English, for the second opinion (SPEC §35, "Język rozmowy").

use crate::engine::SECOND_TALK_MIX;
use crate::error::EngineError;
use cw_decode::second::SecondReader;
use cw_lang::{CharTable, NgramModel};
use std::sync::Arc;

/// File name of the language model of the conversations in all other languages together (`models/`), beside that of the English ones.
pub const FOREIGN_LM_FILE: &str = "lm-ragchew-foreign-v2.json";

/// Gives the reader of the second opinion ([`crate::second_reader`]) the model of foreign conversations. `false` when it has one already or knows no
/// conversations: nothing changes then. A reader that is at work may learn them, too.
pub fn learn_foreign(reader: &SecondReader, lm: &NgramModel) -> Result<bool, EngineError> {
    let wrong = |e| EngineError::Context(format!("the model of foreign conversations: {e}"));
    let table = CharTable::new(lm, SECOND_TALK_MIX).map_err(wrong)?;
    (reader.learn_foreign(Arc::new(table))).map_err(EngineError::Model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{second_reader, ContextProfile, SecondOpinion};

    #[test]
    fn a_reader_of_conversations_learns_the_foreign_ones_once() {
        let model = |name: &str| {
            let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/");
            NgramModel::load(format!("{root}{name}").as_ref()).unwrap()
        };
        let own = model(crate::engine::SECOND_LM_FILE);
        let english = model(crate::ROLLING_LM_FILE);
        for talk in [false, true] {
            let opinion = SecondOpinion {
                lm_path: "<memory>".into(),
                at_once: 0,
                talk,
                in_parts: true,
                later_sound: false,
                one_station: true,
                foreign: None,
            };
            let reader = second_reader(
                &own,
                None,
                Some((&english, None)),
                &opinion,
                &ContextProfile::General,
            )
            .unwrap();
            assert!(!reader.knows_foreign() && !reader.wants_foreign());
            // any model will do here
            assert_eq!(learn_foreign(&reader, &own).unwrap(), talk);
            assert_eq!(reader.knows_foreign(), talk);
            assert!(!learn_foreign(&reader, &own).unwrap());
        }
    }
}
