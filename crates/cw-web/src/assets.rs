//! The data files a session needs, already read into memory by the page.

use crate::error::WebError;
use cw_core::limits::MAX_PAGE_TEXT_BYTES;
use cw_decode::second::Desk;
use cw_decode::Model;
use cw_lang::cty::CtyTable;
use cw_lang::{ActiveCalls, CallBook, ContextProfile, NgramModel};
use std::sync::Arc;

/// Bytes and text of the downloaded files. Nothing here touches a file system or a network.
#[derive(Clone, Debug, Default)]
pub struct Assets {
    /// Text of the model's `model.json`.
    pub model_meta: String,
    /// Bytes of the model's `model-stream.onnx` (the page loads the streaming form alone, T21.29).
    pub model_stream: Vec<u8>,
    /// Text of the n-gram model (`lm-v1.json`); needed for decoding with context.
    pub lm_json: Option<String>,
    /// Text of the character model of the second opinion (`lm-v1.json` whatever `lm_json` is, T67.7); needed only for it.
    pub second_lm_json: Option<String>,
    /// Text of the language model of the conversations that are not in English (`lm-ragchew-foreign-v2.json`, T74.5); optional: the page reads it when a
    /// station speaks such a language for the first time.
    pub foreign_lm_json: Option<String>,
    /// Bytes of a `MASTER.SCP` callsign book; optional.
    pub scp: Option<Vec<u8>>,
    /// The callsigns of ordinary traffic (`active-calls.txt`, T67.68) that go with the book; optional. A file that is no such list is not kept
    /// ([`Assets::set_active`]).
    pub active: Option<ActiveCalls>,
    /// Text of `cty.dat` for the zone check; optional.
    pub cty: Option<String>,
    /// Text of the English word list (`scowl-60.txt`) of the "revise as it goes" configuration (T48.10); optional.
    pub words: Option<String>,
    /// Text of the list of CW abbreviations (`cw-abbrev.txt`) of that configuration; optional, used only with `words`.
    pub abbrev: Option<String>,
    /// Where the sessions leave the orders of the second opinion while another worker of the page makes its readings (T67.27); closed at first.
    pub desk: Arc<Desk>,
}

impl Assets {
    /// Whether the model files were supplied (the classic decoder does not need them).
    pub fn has_model(&self) -> bool {
        !self.model_meta.is_empty() && !self.model_stream.is_empty()
    }

    /// Parses the model (`model.json` and `model-stream.onnx`).
    pub fn model(&self) -> Result<Model, WebError> {
        if !self.has_model() {
            return Err(WebError::Assets("the model files are missing".into()));
        }
        Model::from_stream_bytes(&self.model_meta, &self.model_stream)
            .map_err(|e| WebError::Assets(format!("model: {e}")))
    }

    /// Parses the n-gram model.
    pub fn lm(&self) -> Result<NgramModel, WebError> {
        parse_lm(self.lm_json.as_deref(), "language model")
    }

    /// Parses the character model of the second opinion.
    pub fn second_lm(&self) -> Result<NgramModel, WebError> {
        parse_lm(
            self.second_lm_json.as_deref(),
            "character model of the second opinion",
        )
    }

    /// The language model of the conversations that are not in English, if it was supplied.
    pub fn foreign_lm(&self) -> Result<Option<NgramModel>, WebError> {
        let json = self.foreign_lm_json.as_deref();
        json.map(parse_foreign_lm).transpose()
    }

    /// The callsign book, if one was supplied.
    pub fn book(&self) -> Option<CallBook> {
        self.scp.as_deref().map(CallBook::from_bytes)
    }

    /// Reads the callsigns of ordinary traffic; false when the file is no such list: everything works as without it.
    pub fn set_active(&mut self, bytes: &[u8]) -> bool {
        self.active = ActiveCalls::from_bytes(bytes).ok();
        self.active.is_some()
    }

    /// Whether a decoder with `profile` for one station or, with `many`, for many has these callsigns in its book.
    pub fn uses_active(&self, profile: &ContextProfile, many: bool) -> bool {
        self.active.is_some() && cw_engine::active_calls_wanted(profile, many)
    }

    /// The callsign book of such a decoder, if one was supplied.
    pub fn book_for(&self, profile: &ContextProfile, many: bool) -> Option<CallBook> {
        let list = (self.active.as_ref()).filter(|_| self.uses_active(profile, many));
        self.book().map(|b| match list {
            Some(list) => b.joined(list),
            None => b,
        })
    }

    /// The release of the callsign book (`# Release …` in its header), when a book was supplied and has one (T-R10).
    pub fn book_release(&self) -> Option<String> {
        self.scp.as_deref().and_then(cw_lang::calls::scp_release)
    }

    /// The word list of the word scorer (T48.10), when the word list was supplied (the abbreviations alone are not used, as in the
    /// program: the configuration was tuned with both).
    pub fn word_list(&self) -> Result<Option<cw_lang::WordList>, WebError> {
        match &self.words {
            Some(w) if w.len() > MAX_PAGE_TEXT_BYTES => {
                Err(WebError::Assets("the word list is too large".into()))
            }
            Some(w) => {
                let a = self.abbrev.as_deref().unwrap_or("");
                if a.len() > MAX_PAGE_TEXT_BYTES {
                    return Err(WebError::Assets(
                        "the abbreviation list is too large".into(),
                    ));
                }
                Ok(Some(cw_lang::WordList::from_bytes(
                    w.as_bytes(),
                    a.as_bytes(),
                )))
            }
            None => Ok(None),
        }
    }

    /// The country table, if `cty.dat` was supplied.
    pub fn cty_table(&self) -> Result<Option<CtyTable>, WebError> {
        match &self.cty {
            Some(t) if t.len() > MAX_PAGE_TEXT_BYTES => {
                Err(WebError::Assets("cty.dat is too large".into()))
            }
            Some(t) => CtyTable::parse(t)
                .map(Some)
                .map_err(|e| WebError::Assets(format!("cty.dat: {e}"))),
            None => Ok(None),
        }
    }
}

/// Parses the language model of the conversations that are not in English.
pub fn parse_foreign_lm(json: &str) -> Result<NgramModel, WebError> {
    parse_lm(Some(json), "model of foreign conversations")
}

fn parse_lm(json: Option<&str>, what: &str) -> Result<NgramModel, WebError> {
    let text = json.ok_or_else(|| WebError::Assets(format!("the {what} is missing")))?;
    if text.len() > MAX_PAGE_TEXT_BYTES {
        return Err(WebError::Assets(format!("the {what} is too large")));
    }
    NgramModel::from_json(text).map_err(|e| WebError::Assets(format!("{what}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_damaged_assets_are_errors() {
        let a = Assets::default();
        assert!(!a.has_model());
        assert!(matches!(a.model(), Err(WebError::Assets(_))));
        assert!(matches!(a.lm(), Err(WebError::Assets(_))));
        let e = a.second_lm().unwrap_err().to_string();
        assert!(
            e.contains("the character model of the second opinion is missing"),
            "{e}"
        );
        assert!(a.book().is_none());
        assert!(a.cty_table().unwrap().is_none());
        let bad = Assets {
            model_meta: "{".into(),
            model_stream: vec![1, 2, 3],
            lm_json: Some("not json".into()),
            second_lm_json: Some("[1, 2]".into()),
            cty: Some("garbage".into()),
            ..Default::default()
        };
        assert!(matches!(bad.model(), Err(WebError::Assets(_))));
        assert!(matches!(bad.lm(), Err(WebError::Assets(_))));
        assert!(matches!(bad.second_lm(), Err(WebError::Assets(_))));
        assert!(matches!(bad.cty_table(), Err(WebError::Assets(_))));
    }

    #[test]
    fn the_word_list_needs_the_main_list_and_takes_the_abbreviations_with_it() {
        assert!(Assets::default().word_list().unwrap().is_none());
        let only_abbrev = Assets {
            abbrev: Some("CQ\nA\n".into()),
            ..Default::default()
        };
        assert!(only_abbrev.word_list().unwrap().is_none());
        let a = Assets {
            words: Some("hello\nworld\nx\n".into()),
            abbrev: Some("A\n".into()),
            ..Default::default()
        };
        let l = a.word_list().unwrap().unwrap();
        assert!(l.contains("HELLO") && l.contains("A") && !l.contains("X"));
    }

    #[test]
    fn the_release_of_a_supplied_book_is_read_from_its_bytes() {
        let a = Assets {
            scp: Some(b"# Release 2026.12.04\nSP9ABC\n".to_vec()),
            ..Default::default()
        };
        assert_eq!(a.book_release().as_deref(), Some("2026.12.04"));
        assert_eq!(Assets::default().book_release(), None);
    }

    #[test]
    fn the_callsigns_of_ordinary_traffic_are_in_the_book_of_ordinary_traffic() {
        let mut a = Assets {
            scp: Some(b"SP9ABC\nW1AW\n".to_vec()),
            ..Default::default()
        };
        let (general, dx) = (
            ContextProfile::General,
            ContextProfile::Dx { dx_call: None },
        );
        let without = a.book();
        assert!(a.set_active(b"* 2\nK1ABC 7\nSP9ABC 3\n"));
        let b = a.book_for(&general, false).unwrap();
        assert!(b.contains("K1ABC") && b.weights() == Some(&[7, 3, 2][..]));
        assert_eq!(a.book_for(&dx, false), without);
        let many = cw_engine::ACTIVE_CALLS_FOR_MANY;
        assert_eq!(a.uses_active(&general, true), many);
        assert_eq!(a.book_for(&general, true).unwrap().contains("K1ABC"), many);
        for bad in [&b""[..], b"* 2\nK1ABC\n", b"K1ABC\nSP9ABC\n", &[0xff; 9]] {
            assert!(!a.set_active(bad) && !a.uses_active(&general, false));
            assert_eq!(a.book_for(&general, false), without);
        }
        // a callsign with a stroke of the list is in the book whole (T67.81)
        assert!(a.set_active(b"* 2\nDL/K1ABC 7\nSP9ABC/P 3\n"));
        let b = a.book_for(&general, false).unwrap();
        assert!(b.contains("DL/K1ABC") && b.contains("SP9ABC/P") && !b.contains("K1ABC"));
        // the list alone is no book
        a.scp = None;
        assert!(a.set_active(b"* 2\nK1ABC 7\n") && a.book_for(&general, false).is_none());
    }

    #[test]
    fn a_callsign_book_is_read_from_bytes() {
        let a = Assets {
            scp: Some(b"# c\nSP9ABC\nw1aw\n".to_vec()),
            ..Default::default()
        };
        let b = a.book().unwrap();
        assert!(b.contains("SP9ABC") && b.contains("W1AW"));
    }
}
