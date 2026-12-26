//! The contest catalogue for the page (T18.6): the entries of `contests.json` with what the
//! rules say about a CW decoder (T15.21). The page fetches the file and the list files it names
//! and hands them over as text; nothing is read from a file system.

use crate::error::WebError;
use cw_lang::contest::{Catalogue, DecoderRule, RuleText};
use serde::Serialize;
use std::collections::BTreeMap;

/// One contest as the page lists it.
#[derive(Serialize)]
struct Entry {
    id: String,
    name: String,
    /// `cw` or `rtty` (an entry without `mode` is CW).
    mode: &'static str,
    /// The exchange in the serde form of `cw_lang::ExchangeFormat` (the page hands it back).
    exchange: serde_json::Value,
    /// `assisted`, `single_ok`, `allowed`, `forbidden` or `unknown`.
    rule: &'static str,
    /// The kind of rule (`assisted`, `multi_forbidden`, `allowed_all`, `allowed_no_classic`, `forbidden`): the page says it in the
    /// language of the operator; `None` when the rules are not known or an old entry has its own sentence.
    kind: Option<&'static str>,
    /// The sentence of an old entry that names no kind (shown as it is); empty otherwise.
    note: String,
    /// The day the rules were read (`YYYY-MM-DD`), if the source says.
    checked: Option<String>,
    verified: bool,
    source: String,
    /// Where the rule about decoders was read (the link only; the day is `checked`), for the line under the rule.
    rule_source: String,
}

fn rule_name(r: DecoderRule) -> &'static str {
    match r {
        DecoderRule::Assisted => "assisted",
        DecoderRule::SingleOk => "single_ok",
        DecoderRule::Allowed => "allowed",
        DecoderRule::Forbidden => "forbidden",
        DecoderRule::Unknown => "unknown",
    }
}

/// The names of the list files a catalogue refers to (`lists/arrl-dx-wve.txt`), so that the page
/// can fetch them.
pub fn list_names(json: &str) -> Vec<String> {
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m {
                    match (k.as_str(), x.as_str()) {
                        ("list", Some(name)) => {
                            if !out.iter().any(|n| n == name) {
                                out.push(name.to_string());
                            }
                        }
                        _ => walk(x, out),
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
        walk(&v, &mut out);
    }
    out
}

/// The catalogue as a JSON array. `lists` maps the names of list files to their text; an entry
/// whose list is missing is left out (like a damaged entry in the window).
pub fn catalogue_json(json: &str, lists: &BTreeMap<String, String>) -> Result<String, WebError> {
    let read = |rel: &str| {
        lists
            .get(rel)
            .cloned()
            .ok_or_else(|| format!("list file {rel} is missing"))
    };
    let cat = Catalogue::from_json_with(json, &read)
        .map_err(|e| WebError::Assets(format!("contest catalogue: {e}")))?;
    let entries: Vec<Entry> = cat
        .entries
        .iter()
        .map(|e| Entry {
            id: e.id.clone(),
            name: e.name.clone(),
            mode: e.mode.name(),
            exchange: serde_json::to_value(&e.exchange).unwrap_or(serde_json::Value::Null),
            rule: rule_name(e.decoder_rule),
            kind: match e.rule_text() {
                RuleText::Kind(k) => Some(k.name()),
                _ => None,
            },
            note: match e.rule_text() {
                RuleText::Prose(p) => p.to_string(),
                _ => String::new(),
            },
            checked: e.decoder_rule_checked().map(str::to_string),
            verified: e.is_verified(),
            source: e.source.clone(),
            rule_source: e.decoder_rule_url().to_string(),
        })
        .collect();
    serde_json::to_string(&entries).map_err(|e| WebError::Assets(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"version":1,"contests":[
      {"id":"cqww-cw","name":"CQ WW","exchange":{"zone":true},"source":"https://x","verified":"2026-11-21",
       "decoder_rule":"assisted","decoder_rule_kind":"assisted","decoder_rule_source":"https://r","decoder_rule_checked":"2026-11-21"},
      {"id":"arrl","name":"ARRL DX","exchange":{"any_of":[{"list":"lists/w.txt"},{"power":true}]},"source":"https://y",
       "decoder_rule":"single_ok","decoder_rule_note":"Tylko jeden sygnał.","decoder_rule_source":"https://s; sprawdzono 2026-11-20"},
      {"id":"plain","name":"Plain","mode":"rtty","exchange":{"any":true},"source":"https://z"},
      {"id":"qrp","name":"QRP","exchange":{"serial":true},"source":"https://q","decoder_rule":"forbidden","decoder_rule_kind":"forbidden",
       "decoder_rule_source":"https://q","decoder_rule_checked":"2026-12-23"}]}"#;

    #[test]
    fn the_names_of_the_lists_are_found_once() {
        assert_eq!(list_names(JSON), ["lists/w.txt"]);
        assert!(list_names("not json").is_empty());
    }

    #[test]
    fn entries_carry_the_rule_and_the_date_of_the_check() {
        let lists = BTreeMap::from([("lists/w.txt".to_string(), "# w\nMA\nNY\n".to_string())]);
        let v: serde_json::Value =
            serde_json::from_str(&catalogue_json(JSON, &lists).unwrap()).unwrap();
        let a = v.as_array().unwrap();
        assert_eq!(a.len(), 4);
        assert_eq!(a[3]["rule"], "forbidden");
        assert_eq!(a[3]["kind"], "forbidden");
        assert_eq!(a[0]["rule"], "assisted");
        assert_eq!(a[0]["kind"], "assisted");
        assert_eq!(
            a[0]["note"], "",
            "a kind has no prose: the page has the text"
        );
        assert_eq!(a[0]["checked"], "2026-11-21");
        assert_eq!(a[0]["rule_source"], "https://r");
        // an old entry: its own sentence, the date inside the source, the link without it
        assert_eq!(a[1]["kind"], serde_json::Value::Null);
        assert_eq!(a[1]["note"], "Tylko jeden sygnał.");
        assert_eq!(a[1]["rule_source"], "https://s");
        assert_eq!(a[1]["checked"], "2026-11-20");
        assert_eq!(a[0]["verified"], true);
        assert_eq!(a[0]["exchange"], serde_json::json!("RstZone"));
        assert_eq!(a[1]["rule"], "single_ok");
        assert_eq!(a[2]["rule"], "unknown");
        assert_eq!(a[2]["note"], "");
        assert_eq!(a[0]["mode"], "cw", "no `mode` means CW");
        assert_eq!(a[2]["mode"], "rtty");
    }

    #[test]
    fn an_entry_with_a_missing_list_is_left_out_and_bad_json_is_an_error() {
        let v: serde_json::Value =
            serde_json::from_str(&catalogue_json(JSON, &BTreeMap::new()).unwrap()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 3);
        assert!(catalogue_json("{", &BTreeMap::new()).is_err());
    }
}
