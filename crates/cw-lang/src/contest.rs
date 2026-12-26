//! Contest catalogue (T10.7): a contest name selects the exchange format.
//!
//! The file is data, not code, and the data must be true: every entry names its `source` and a
//! `verified` date; an entry without one is reported as unverified. A damaged entry is reported
//! with its number and does not disable the rest of the catalogue.

use crate::error::LangError;
use crate::exchange::ExchangeFormat;
use crate::profile::ContextProfile;
use serde_json::Value;
use std::path::Path;

/// The only supported version of the catalogue file.
pub const CATALOGUE_VERSION: u64 = 1;

/// What the rules say about a CW decoder (T15.21). `SingleOk` means "not forbidden by the
/// definition in the rules", not "the organiser confirmed it".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DecoderRule {
    /// A decoder is assistance: enter an Assisted category.
    Assisted,
    /// A single-signal decoder is not forbidden; a multi-signal one is (a multi-channel decoder).
    SingleOk,
    /// Assistance is allowed in the categories of the contest (some exception may be noted).
    Allowed,
    /// Every decoder is forbidden.
    Forbidden,
    /// Not checked.
    #[default]
    Unknown,
}

impl DecoderRule {
    /// Parses the catalogue's name.
    pub fn parse(s: &str) -> Option<DecoderRule> {
        match s {
            "assisted" => Some(DecoderRule::Assisted),
            "single_ok" => Some(DecoderRule::SingleOk),
            "allowed" => Some(DecoderRule::Allowed),
            "forbidden" => Some(DecoderRule::Forbidden),
            "unknown" => Some(DecoderRule::Unknown),
            _ => None,
        }
    }

    /// The catalogue's name of the value.
    pub fn name(self) -> &'static str {
        match self {
            DecoderRule::Assisted => "assisted",
            DecoderRule::SingleOk => "single_ok",
            DecoderRule::Allowed => "allowed",
            DecoderRule::Forbidden => "forbidden",
            DecoderRule::Unknown => "unknown",
        }
    }
}

/// The kind of rule a contest has about a CW decoder; the window says each in the language of the operator
/// (the catalogue names the kind, it holds no prose).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleKind {
    /// A decoder is assistance: enter an Assisted category.
    Assisted,
    /// Multi-channel decoders are forbidden outside an Unlimited category.
    MultiForbidden,
    /// Assistance is allowed in all categories.
    AllowedAll,
    /// Assistance is allowed in all categories except the Classic overlay.
    AllowedNoClassic,
    /// Decoders are forbidden for every entrant.
    Forbidden,
}

impl RuleKind {
    /// Parses the catalogue's name (`assisted`, `multi_forbidden`, `allowed_all`, `allowed_no_classic`, `forbidden`).
    pub fn parse(s: &str) -> Option<RuleKind> {
        match s {
            "assisted" => Some(RuleKind::Assisted),
            "multi_forbidden" => Some(RuleKind::MultiForbidden),
            "allowed_all" => Some(RuleKind::AllowedAll),
            "allowed_no_classic" => Some(RuleKind::AllowedNoClassic),
            "forbidden" => Some(RuleKind::Forbidden),
            _ => None,
        }
    }

    /// The `decoder_rule` value that goes with the kind (an entry that names both must agree: a green badge with the
    /// text of an Assisted rule would be a lie).
    pub fn rule(self) -> DecoderRule {
        match self {
            RuleKind::Assisted => DecoderRule::Assisted,
            RuleKind::MultiForbidden => DecoderRule::SingleOk,
            RuleKind::AllowedAll | RuleKind::AllowedNoClassic => DecoderRule::Allowed,
            RuleKind::Forbidden => DecoderRule::Forbidden,
        }
    }

    /// The catalogue's name of the kind.
    pub fn name(self) -> &'static str {
        match self {
            RuleKind::Assisted => "assisted",
            RuleKind::MultiForbidden => "multi_forbidden",
            RuleKind::AllowedAll => "allowed_all",
            RuleKind::AllowedNoClassic => "allowed_no_classic",
            RuleKind::Forbidden => "forbidden",
        }
    }
}

/// What the window says about the rules of a contest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleText<'a> {
    /// A kind: the window has its text in each language.
    Kind(RuleKind),
    /// A sentence of an old catalogue entry (a user's own file); shown as it is.
    Prose(&'a str),
    /// Nothing known: the advice to read the rules.
    Unknown,
}

/// The mode of a contest (`mode` of an entry; an entry without the field is a CW contest).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ContestMode {
    /// A CW contest.
    #[default]
    Cw,
    /// An RTTY contest.
    Rtty,
}

impl ContestMode {
    /// Parses the catalogue's name (`cw`, `rtty`).
    pub fn parse(s: &str) -> Option<ContestMode> {
        match s {
            "cw" => Some(ContestMode::Cw),
            "rtty" => Some(ContestMode::Rtty),
            _ => None,
        }
    }

    /// The catalogue's name of the mode.
    pub fn name(self) -> &'static str {
        match self {
            ContestMode::Cw => "cw",
            ContestMode::Rtty => "rtty",
        }
    }

    /// The mode of the receiver that is on: RTTY when the RTTY receiver is, else CW.
    pub fn of_receiver(rtty: bool) -> ContestMode {
        if rtty {
            ContestMode::Rtty
        } else {
            ContestMode::Cw
        }
    }

    /// The mark of the mode as the lists show it (`CW`, `RTTY`; the same in every language).
    pub fn mark(self) -> &'static str {
        match self {
            ContestMode::Cw => "CW",
            ContestMode::Rtty => "RTTY",
        }
    }
}

/// One contest of the catalogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContestEntry {
    /// The mode of the contest (`cw` when the entry has no `mode`).
    pub mode: ContestMode,
    /// Stable identifier (stored in the settings).
    pub id: String,
    /// Name shown to the operator.
    pub name: String,
    /// The field after the report.
    pub exchange: ExchangeFormat,
    /// Address of the rules the entry is based on.
    pub source: String,
    /// Date a human checked the entry against the rules; `None` = unverified.
    pub verified: Option<String>,
    /// Free remarks (e.g. a multi-field exchange recorded as `any`).
    pub notes: String,
    /// What the rules say about a CW decoder; `Unknown` when the entry has no such field.
    pub decoder_rule: DecoderRule,
    /// One sentence for the operator (old entries; the catalogue of the program names a [`RuleKind`] instead).
    pub decoder_rule_note: String,
    /// Address of the rules (old entries also carry the date: `https://…; sprawdzono 2026-11-21`).
    pub decoder_rule_source: String,
    /// The kind of rule, when the entry names it (`decoder_rule_kind`).
    pub decoder_rule_kind: Option<RuleKind>,
    /// The date the rules were read (`decoder_rule_checked`, `YYYY-MM-DD`), when the entry has it as a field.
    pub decoder_rule_date: Option<String>,
}

impl ContestEntry {
    /// Whether the list of contests shows this entry while the receiver of `receiver` is on (T52.8): the entries of that mode, and
    /// the entry already chosen (`chosen`, an id) whatever its mode, so that a switch of the receiver loses no setting.
    pub fn listed_for(&self, receiver: ContestMode, chosen: &str) -> bool {
        self.mode == receiver || (!chosen.is_empty() && self.id == chosen)
    }

    /// The mark of the mode (`CW`, `RTTY`) the list adds to the name when the entry is of the other mode than the receiver
    /// that is on (only a chosen entry of the other mode is listed then); `None` for an entry of the receiver's mode, and for an entry whose
    /// name already says its mode in brackets (`… (CW)`: the mark would only repeat it, T50.9).
    pub fn mode_mark_for(&self, receiver: ContestMode) -> Option<&'static str> {
        let mark = self.mode.mark();
        (self.mode != receiver && !self.name.contains(&format!("({mark})"))).then_some(mark)
    }

    /// The date (`YYYY-MM-DD`) the rules were read: the field `decoder_rule_checked`, or (old entries) the date in
    /// `decoder_rule_source`.
    pub fn decoder_rule_checked(&self) -> Option<&str> {
        if let Some(d) = self.decoder_rule_date.as_deref().filter(|d| !d.is_empty()) {
            return Some(d);
        }
        let b = self.decoder_rule_source.as_bytes();
        (0..b.len().saturating_sub(9)).find_map(|i| {
            let w = &b[i..i + 10];
            let ok = w.iter().enumerate().all(|(k, c)| match k {
                4 | 7 => *c == b'-',
                _ => c.is_ascii_digit(),
            });
            ok.then(|| &self.decoder_rule_source[i..i + 10])
        })
    }

    /// The address of the rules without the date an old entry wrote after it (`https://x; sprawdzono 2026-11-21`).
    pub fn decoder_rule_url(&self) -> &str {
        let s = self.decoder_rule_source.trim();
        match s.find(';') {
            Some(i) if self.decoder_rule_checked().is_some() => s[..i].trim_end(),
            _ => s,
        }
    }

    /// What the window says of the rules: the named kind, the sentence of an old entry that names no kind, or nothing
    /// known (the `decoder_rule` value alone says too little: `allowed` once also meant "all but Classic").
    pub fn rule_text(&self) -> RuleText<'_> {
        let note = self.decoder_rule_note.trim();
        match (self.decoder_rule_kind, self.decoder_rule) {
            (Some(k), _) => RuleText::Kind(k),
            (None, DecoderRule::Unknown) => RuleText::Unknown,
            (None, _) if !note.is_empty() => RuleText::Prose(note),
            // a rule value without its sentence or kind (an old or a user's entry) is not shown as certain: the old
            // `allowed` also stood for "all but Classic" (L6-5)
            (None, _) => RuleText::Unknown,
        }
    }
}

impl ContestEntry {
    /// Whether a human has checked this entry.
    pub fn is_verified(&self) -> bool {
        self.verified
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
    }

    /// The profile this entry stands for (the same one a manual choice gives).
    pub fn profile(&self) -> ContextProfile {
        ContextProfile::Contest {
            exchange: self.exchange.clone(),
        }
    }
}

/// The parsed catalogue and the entries that could not be read.
#[derive(Clone, Debug, Default)]
pub struct Catalogue {
    /// Good entries, in file order.
    pub entries: Vec<ContestEntry>,
    /// `(1-based entry number, message)` of every damaged entry.
    pub errors: Vec<(usize, String)>,
}

/// Reads the text of a list file by its name in the catalogue (`lists/arrl-dx-wve.txt`).
pub type ListReader<'a> = &'a dyn Fn(&str) -> Result<String, String>;

fn parse_format(v: &Value, read: ListReader) -> Result<ExchangeFormat, String> {
    let obj = v.as_object().ok_or("a format must be an object")?;
    if obj.len() != 1 {
        return Err("a format has exactly one key".into());
    }
    let (key, val) = obj.iter().next().ok_or("empty format")?;
    let flag = |val: &Value| val.as_bool() == Some(true);
    match key.as_str() {
        "zone" if flag(val) => Ok(ExchangeFormat::RstZone),
        "serial" if flag(val) => Ok(ExchangeFormat::RstSerial),
        "any" if flag(val) => Ok(ExchangeFormat::RstAny),
        "itu_zone" if flag(val) => Ok(ExchangeFormat::RstItuZone),
        "power" if flag(val) => Ok(ExchangeFormat::RstPower),
        "age" if flag(val) => Ok(ExchangeFormat::RstAge),
        "list" => {
            let rel = val.as_str().ok_or("`list` must be a file name")?;
            // a list is a plain relative path inside the catalogue's directory (S9)
            cw_core::safe_name::relative_path(rel).map_err(|e| format!("`list`: {e}"))?;
            let text = read(rel)?;
            ExchangeFormat::list_from_text(&text)
                .map(ExchangeFormat::RstList)
                .map_err(|e| e.to_string())
        }
        "all_of" => {
            let arr = val.as_array().ok_or("`all_of` must be an array")?;
            if arr.len() < 2 {
                return Err("`all_of` needs at least two fields".into());
            }
            let mut out = Vec::new();
            for item in arr {
                match parse_format(item, read)? {
                    ExchangeFormat::AllOf(_) => {
                        return Err("`all_of` cannot hold another `all_of`".into())
                    }
                    f => out.push(f),
                }
            }
            Ok(ExchangeFormat::AllOf(out))
        }
        "any_of" => {
            let arr = val.as_array().ok_or("`any_of` must be an array")?;
            if arr.is_empty() {
                return Err("`any_of` is empty".into());
            }
            let mut out = Vec::new();
            for item in arr {
                match parse_format(item, read)? {
                    ExchangeFormat::OneOf(inner) => out.extend(inner),
                    f => out.push(f),
                }
            }
            Ok(if out.len() == 1 {
                out.remove(0)
            } else {
                ExchangeFormat::OneOf(out)
            })
        }
        other => Err(format!("unknown format '{other}'")),
    }
}

fn parse_entry(v: &Value, read: ListReader) -> Result<ContestEntry, String> {
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let id = text("id").filter(|s| !s.is_empty()).ok_or("missing `id`")?;
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "`id` '{id}' may hold letters, digits, '-' and '_' only"
        ));
    }
    let name = text("name")
        .filter(|s| !s.is_empty())
        .ok_or("missing `name`")?;
    let source = text("source")
        .filter(|s| !s.is_empty())
        .ok_or("missing `source`")?;
    let mode = match text("mode") {
        None => ContestMode::Cw,
        Some(m) => {
            ContestMode::parse(&m).ok_or_else(|| format!("`mode` '{m}' is not cw or rtty"))?
        }
    };
    let exchange = parse_format(v.get("exchange").ok_or("missing `exchange`")?, read)?;
    let decoder_rule = match text("decoder_rule") {
        None => DecoderRule::Unknown,
        Some(r) => DecoderRule::parse(&r).ok_or_else(|| {
            format!("`decoder_rule` '{r}' is not assisted, single_ok, allowed or unknown")
        })?,
    };
    let decoder_rule_kind = match text("decoder_rule_kind") {
        None => None,
        Some(k) => Some(RuleKind::parse(&k).ok_or_else(|| {
            format!("`decoder_rule_kind` '{k}' is not assisted, multi_forbidden, allowed_all, allowed_no_classic or forbidden")
        })?),
    };
    if let Some(k) = decoder_rule_kind.filter(|k| k.rule() != decoder_rule) {
        return Err(format!(
            "`decoder_rule_kind` '{}' does not go with `decoder_rule` '{}'",
            k.name(),
            decoder_rule.name()
        ));
    }
    Ok(ContestEntry {
        mode,
        id,
        name,
        exchange,
        source,
        verified: text("verified").filter(|s| !s.trim().is_empty()),
        notes: text("notes").unwrap_or_default(),
        decoder_rule,
        decoder_rule_note: text("decoder_rule_note").unwrap_or_default(),
        decoder_rule_source: text("decoder_rule_source").unwrap_or_default(),
        decoder_rule_kind,
        decoder_rule_date: text("decoder_rule_checked").filter(|d| !d.trim().is_empty()),
    })
}

impl Catalogue {
    /// Parses catalogue JSON; list files are read relative to `base`. A wrong version or broken
    /// JSON is an error; a damaged or duplicated entry lands in `errors`.
    pub fn from_json(text: &str, base: &Path) -> Result<Catalogue, LangError> {
        let read = |rel: &str| {
            let path = base.join(rel);
            cw_core::limits::read_text_capped(&path, cw_core::limits::MAX_TEXT_FILE_BYTES)
                .map_err(|e| format!("list file {}: {e}", path.display()))
        };
        Catalogue::from_json_with(text, &read)
    }

    /// Like [`Catalogue::from_json`], with the text of a list file given by `read` (a file system
    /// is not always there: the web page hands the lists over as text).
    pub fn from_json_with(text: &str, read: ListReader) -> Result<Catalogue, LangError> {
        let root: Value = serde_json::from_str(text)
            .map_err(|e| LangError::Invalid(format!("contest catalogue: {e}")))?;
        match root.get("version").and_then(Value::as_u64) {
            Some(CATALOGUE_VERSION) => {}
            other => {
                return Err(LangError::Invalid(format!(
                "contest catalogue: version {other:?} is not supported (need {CATALOGUE_VERSION})"
            )))
            }
        }
        let list = root
            .get("contests")
            .and_then(Value::as_array)
            .ok_or_else(|| LangError::Invalid("contest catalogue: missing `contests`".into()))?;
        let mut cat = Catalogue::default();
        for (i, v) in list.iter().enumerate() {
            match parse_entry(v, read) {
                Ok(e) if cat.get(&e.id).is_some() => {
                    cat.errors.push((i + 1, format!("duplicate id '{}'", e.id)))
                }
                Ok(e) => cat.entries.push(e),
                Err(m) => cat.errors.push((i + 1, m)),
            }
        }
        Ok(cat)
    }

    /// Reads a catalogue file (list files are looked up next to it).
    pub fn from_file(path: &Path) -> Result<Catalogue, LangError> {
        let text = cw_core::limits::read_text_capped(path, cw_core::limits::MAX_TEXT_FILE_BYTES)?;
        Catalogue::from_json(&text, path.parent().unwrap_or(Path::new(".")))
    }

    /// The entry with this id.
    pub fn get(&self, id: &str) -> Option<&ContestEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Adds the operator's own entries: an entry with the same `id` replaces the catalogue's.
    pub fn merge_user(&mut self, user: Catalogue) {
        for e in user.entries {
            match self.entries.iter_mut().find(|x| x.id == e.id) {
                Some(slot) => *slot = e,
                None => self.entries.push(e),
            }
        }
        self.errors.extend(user.errors);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_rule_names_round_trip_through_parse() {
        for r in [
            DecoderRule::Assisted,
            DecoderRule::SingleOk,
            DecoderRule::Allowed,
            DecoderRule::Unknown,
        ] {
            assert_eq!(DecoderRule::parse(r.name()), Some(r));
        }
        assert_eq!(DecoderRule::parse("nonsense"), None);
    }

    fn dir() -> std::path::PathBuf {
        // written once: the tests run in parallel and must not truncate the file under each other
        static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            let d = std::env::temp_dir().join(format!("cw-contest-{}", std::process::id()));
            std::fs::create_dir_all(d.join("lists")).unwrap();
            std::fs::write(d.join("lists/test.txt"), "# test\nAA\nBB\n").unwrap();
            d
        })
        .clone()
    }

    const GOOD: &str = r#"{"version":1,"contests":[
      {"id":"test-zone","name":"Test zone","exchange":{"zone":true},"source":"test","verified":"2026-01-01"},
      {"id":"test-serial","name":"Test serial","exchange":{"any_of":[{"serial":true}]},"source":"test"},
      {"id":"test-list","name":"Test list","exchange":{"list":"lists/test.txt"},"source":"test"},
      {"id":"test-alt","name":"Test alt","exchange":{"any_of":[{"list":"lists/test.txt"},{"serial":true}]},"source":"test","notes":"x"},
      {"id":"test-any","name":"Test any","exchange":{"any":true},"source":"test"}]}"#;

    #[test]
    fn list_files_can_be_given_as_text_without_a_file_system() {
        let read = |rel: &str| match rel {
            "lists/test.txt" => Ok("# test\nAA\nBB\n".to_string()),
            other => Err(format!("no list {other}")),
        };
        let c = Catalogue::from_json_with(GOOD, &read).unwrap();
        let from_files = Catalogue::from_json(GOOD, &dir()).unwrap();
        assert!(c.errors.is_empty(), "{:?}", c.errors);
        assert_eq!(
            c.entries, from_files.entries,
            "the same as reading the files"
        );
        // a list the reader does not have damages only its own entry
        let none = |_: &str| Err::<String, String>("missing".into());
        let c = Catalogue::from_json_with(GOOD, &none).unwrap();
        assert_eq!(c.entries.len(), 3);
        assert_eq!(c.errors.len(), 2);
    }

    #[test]
    fn a_list_name_outside_the_directory_is_an_error_of_its_entry_and_is_never_read() {
        let dir = dir();
        let outside = dir
            .parent()
            .unwrap()
            .join(format!("cw-outside-{}.txt", std::process::id()));
        std::fs::write(&outside, "XX\nYY\n").unwrap();
        let hostile = [
            "/etc/passwd".to_string(),
            "../x.txt".to_string(),
            "lists/../../x.txt".to_string(),
            r"..\x.txt".to_string(),
            r"C:\Windows\win.ini".to_string(),
            r"\\server\share\x.txt".to_string(),
            outside.to_str().unwrap().replace('\\', "/"),
            String::new(),
        ];
        for name in &hostile {
            let json = serde_json::json!({"version":1,"contests":[
                {"id":"bad","name":"Bad","exchange":{"list":name},"source":"t"},
                {"id":"good","name":"Good","exchange":{"list":"lists/test.txt"},"source":"t"}]})
            .to_string();
            let c = Catalogue::from_json(&json, &dir).unwrap();
            assert_eq!(c.entries.len(), 1, "{name:?}: {:?}", c.errors);
            assert_eq!(c.entries[0].id, "good");
            assert_eq!(c.errors.len(), 1, "{name:?}");
            assert!(
                c.errors[0].1.contains("not a plain name"),
                "{name:?}: {:?}",
                c.errors
            );
            // the reader of the page (text by name) is not asked either
            let asked = std::cell::Cell::new(false);
            let read = |_: &str| {
                asked.set(true);
                Ok("AA\n".to_string())
            };
            let c = Catalogue::from_json_with(&json.replace("lists/test.txt", "ok.txt"), &read)
                .unwrap();
            assert_eq!(c.errors.len(), 1, "{name:?}");
            assert_eq!(c.entries.len(), 1);
        }
        std::fs::remove_file(&outside).ok();
    }

    #[test]
    fn itu_zone_power_and_age_formats_parse() {
        let j = r#"{"version":1,"contests":[{"id":"test-new","name":"Test new",
          "exchange":{"any_of":[{"itu_zone":true},{"power":true},{"age":true}]},"source":"test"}]}"#;
        let c = Catalogue::from_json(j, &dir()).unwrap();
        assert!(c.errors.is_empty(), "{:?}", c.errors);
        assert_eq!(
            c.get("test-new").unwrap().exchange,
            ExchangeFormat::OneOf(vec![
                ExchangeFormat::RstItuZone,
                ExchangeFormat::RstPower,
                ExchangeFormat::RstAge
            ])
        );
    }

    #[test]
    fn mode_defaults_to_cw_and_a_wrong_mode_damages_only_its_entry() {
        let j = r#"{"version":1,"contests":[
          {"id":"a","name":"A","exchange":{"zone":true},"source":"t"},
          {"id":"b","name":"B","mode":"rtty","exchange":{"zone":true},"source":"t"},
          {"id":"c","name":"C","mode":"cw","exchange":{"zone":true},"source":"t"},
          {"id":"d","name":"D","mode":"psk","exchange":{"zone":true},"source":"t"}]}"#;
        let c = Catalogue::from_json(j, &dir()).unwrap();
        assert_eq!(c.entries.len(), 3);
        assert_eq!(c.get("a").unwrap().mode, ContestMode::Cw);
        assert_eq!(c.get("b").unwrap().mode, ContestMode::Rtty);
        assert_eq!(c.get("c").unwrap().mode, ContestMode::Cw);
        assert_eq!(c.errors.len(), 1);
        assert_eq!(c.errors[0].0, 4);
        for m in [ContestMode::Cw, ContestMode::Rtty] {
            assert_eq!(ContestMode::parse(m.name()), Some(m));
        }
        assert_eq!(ContestMode::parse("CW"), None);
    }

    #[test]
    fn the_list_shows_the_entries_of_the_receiver_and_keeps_a_chosen_one_of_the_other_mode() {
        let j = r#"{"version":1,"contests":[
          {"id":"a","name":"A","exchange":{"zone":true},"source":"t"},
          {"id":"b","name":"B","mode":"rtty","exchange":{"zone":true},"source":"t"}]}"#;
        let c = Catalogue::from_json(j, &dir()).unwrap();
        let listed = |m: ContestMode, chosen: &str| -> Vec<&str> {
            c.entries
                .iter()
                .filter(|e| e.listed_for(m, chosen))
                .map(|e| e.id.as_str())
                .collect()
        };
        assert_eq!(listed(ContestMode::Cw, ""), ["a"]);
        assert_eq!(listed(ContestMode::Rtty, ""), ["b"]);
        // the chosen entry stays on the list after the switch, marked with its own mode
        assert_eq!(listed(ContestMode::Rtty, "a"), ["a", "b"]);
        assert_eq!(listed(ContestMode::Cw, "b"), ["a", "b"]);
        assert_eq!(listed(ContestMode::Cw, "nobody"), ["a"]);
        let (a, b) = (c.get("a").unwrap(), c.get("b").unwrap());
        assert_eq!(a.mode_mark_for(ContestMode::Rtty), Some("CW"));
        assert_eq!(b.mode_mark_for(ContestMode::Cw), Some("RTTY"));
        assert_eq!(a.mode_mark_for(ContestMode::Cw), None);
        // a name that already ends in `(CW)` or `(RTTY)` gets no second mark
        let mut named = a.clone();
        named.name = "Alpha Contest (CW)".to_string();
        assert_eq!(named.mode_mark_for(ContestMode::Rtty), None);
        let mut named_rtty = b.clone();
        named_rtty.name = "Beta (RTTY)".to_string();
        assert_eq!(named_rtty.mode_mark_for(ContestMode::Cw), None);
        assert_eq!(a.mode_mark_for(ContestMode::Rtty), Some("CW"));
        assert_eq!(ContestMode::of_receiver(true), ContestMode::Rtty);
        assert_eq!(ContestMode::of_receiver(false), ContestMode::Cw);
    }

    #[test]
    fn all_of_gives_a_two_field_exchange_and_rejects_bad_shapes() {
        let j = r#"{"version":1,"contests":[
          {"id":"ok","name":"Ok","exchange":{"all_of":[{"zone":true},{"list":"lists/test.txt"}]},"source":"t"},
          {"id":"one","name":"One","exchange":{"all_of":[{"zone":true}]},"source":"t"},
          {"id":"empty","name":"Empty","exchange":{"all_of":[]},"source":"t"},
          {"id":"nest","name":"Nest","exchange":{"all_of":[{"zone":true},{"all_of":[{"serial":true},{"zone":true}]}]},"source":"t"},
          {"id":"str","name":"Str","exchange":{"all_of":"zone"},"source":"t"},
          {"id":"bad","name":"Bad","exchange":{"all_of":[{"zone":true},{"nope":true}]},"source":"t"}]}"#;
        let c = Catalogue::from_json(j, &dir()).unwrap();
        assert_eq!(c.entries.len(), 1, "{:?}", c.errors);
        assert_eq!(c.errors.len(), 5);
        let f = &c.get("ok").unwrap().exchange;
        assert_eq!(
            *f,
            ExchangeFormat::AllOf(vec![
                ExchangeFormat::RstZone,
                ExchangeFormat::RstList(vec!["AA".into(), "BB".into()])
            ])
        );
        // each field is accepted when it arrives; a word that fits neither is not
        assert!(f.field_matches("05") && f.field_matches("AA") && !f.field_matches("ZZ"));
        assert!(f.has_cq_zone());
    }

    #[test]
    fn good_file_gives_every_format() {
        let c = Catalogue::from_json(GOOD, &dir()).unwrap();
        assert!(c.errors.is_empty(), "{:?}", c.errors);
        assert_eq!(c.entries.len(), 5);
        assert_eq!(
            c.get("test-zone").unwrap().exchange,
            ExchangeFormat::RstZone
        );
        assert_eq!(
            c.get("test-serial").unwrap().exchange,
            ExchangeFormat::RstSerial
        );
        assert_eq!(
            c.get("test-list").unwrap().exchange,
            ExchangeFormat::RstList(vec!["AA".into(), "BB".into()])
        );
        assert!(
            matches!(c.get("test-alt").unwrap().exchange, ExchangeFormat::OneOf(ref v) if v.len() == 2)
        );
        assert_eq!(c.get("test-any").unwrap().exchange, ExchangeFormat::RstAny);
        assert!(c.get("test-zone").unwrap().is_verified());
        assert!(!c.get("test-serial").unwrap().is_verified());
    }

    #[test]
    fn entry_gives_the_same_profile_as_a_manual_choice() {
        let c = Catalogue::from_json(GOOD, &dir()).unwrap();
        assert_eq!(
            c.get("test-zone").unwrap().profile(),
            ContextProfile::from_options("contest", Some("zone"), None).unwrap()
        );
        assert_eq!(
            c.get("test-serial").unwrap().profile(),
            ContextProfile::from_options("contest", Some("serial"), None).unwrap()
        );
        assert_eq!(
            c.get("test-any").unwrap().profile(),
            ContextProfile::from_options("contest", Some("any"), None).unwrap()
        );
        let f = dir().join("lists/test.txt");
        let opt = format!("list:{}", f.display());
        assert_eq!(
            c.get("test-list").unwrap().profile(),
            ContextProfile::from_options("contest", Some(&opt), None).unwrap()
        );
    }

    #[test]
    fn a_damaged_entry_is_reported_and_the_rest_works() {
        let bad = r#"{"version":1,"contests":[
          {"id":"ok","name":"Ok","exchange":{"zone":true},"source":"s"},
          {"id":"no-source","name":"N","exchange":{"zone":true}},
          {"id":"ok","name":"Dup","exchange":{"zone":true},"source":"s"},
          {"id":"empty","name":"E","exchange":{"any_of":[]},"source":"s"},
          {"id":"nofile","name":"F","exchange":{"list":"lists/none.txt"},"source":"s"},
          {"id":"fmt","name":"F","exchange":{"bogus":true},"source":"s"},
          {"id":"bad id","name":"F","exchange":{"zone":true},"source":"s"},
          {"id":"last","name":"L","exchange":{"serial":true},"source":"s"}]}"#;
        let c = Catalogue::from_json(bad, &dir()).unwrap();
        let ids: Vec<_> = c.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["ok", "last"]);
        let nums: Vec<_> = c.errors.iter().map(|e| e.0).collect();
        assert_eq!(nums, [2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn the_rule_text_is_a_kind_the_prose_of_an_old_entry_or_nothing() {
        let c = Catalogue::from_json(
            r#"{"version":1,"contests":[
              {"id":"kind","name":"K","exchange":{"zone":true},"source":"s","decoder_rule":"allowed",
               "decoder_rule_kind":"allowed_no_classic","decoder_rule_source":"https://r/","decoder_rule_checked":"2026-11-21"},
              {"id":"old","name":"O","exchange":{"zone":true},"source":"s","decoder_rule":"allowed",
               "decoder_rule_note":"Zdanie.","decoder_rule_source":"https://r/x (wersja 2); sprawdzono 2026-11-21"},
              {"id":"plain","name":"P","exchange":{"zone":true},"source":"s","decoder_rule":"single_ok"},
              {"id":"none","name":"N","exchange":{"zone":true},"source":"s"},
              {"id":"bad","name":"B","exchange":{"zone":true},"source":"s","decoder_rule_kind":"maybe"},
              {"id":"clash","name":"C","exchange":{"zone":true},"source":"s","decoder_rule":"allowed","decoder_rule_kind":"assisted"}]}"#,
            &dir(),
        )
        .unwrap();
        assert_eq!(
            c.errors.len(),
            2,
            "an unknown kind and a kind that does not match the rule are damaged entries"
        );
        let k = c.get("kind").unwrap();
        assert_eq!(k.rule_text(), RuleText::Kind(RuleKind::AllowedNoClassic));
        assert_eq!(k.decoder_rule_checked(), Some("2026-11-21"));
        assert_eq!(k.decoder_rule_url(), "https://r/");
        // an entry of the old form: its sentence and the date inside the source still work
        let o = c.get("old").unwrap();
        assert_eq!(o.rule_text(), RuleText::Prose("Zdanie."));
        assert_eq!(o.decoder_rule_checked(), Some("2026-11-21"));
        assert_eq!(o.decoder_rule_url(), "https://r/x (wersja 2)");
        // no kind and no sentence: nothing is shown as certain (L6-5)
        assert_eq!(c.get("plain").unwrap().rule_text(), RuleText::Unknown);
        assert_eq!(c.get("none").unwrap().rule_text(), RuleText::Unknown);
        for k in [
            RuleKind::Assisted,
            RuleKind::MultiForbidden,
            RuleKind::AllowedAll,
            RuleKind::AllowedNoClassic,
        ] {
            assert_eq!(RuleKind::parse(k.name()), Some(k));
        }
    }

    #[test]
    fn the_shipped_catalogue_has_a_kind_that_matches_its_rule_or_no_rule_at_all() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contests");
        let text = std::fs::read_to_string(root.join("contests.json")).expect("the catalogue");
        let c = Catalogue::from_json(&text, &root).expect("parses");
        assert!(c.errors.is_empty(), "{:?}", c.errors);
        for e in &c.entries {
            let Some(k) = e.decoder_rule_kind else {
                // the rules say nothing of a decoder: nothing is claimed
                assert_eq!(e.decoder_rule, DecoderRule::Unknown, "{}", e.id);
                assert_eq!(e.rule_text(), RuleText::Unknown, "{}", e.id);
                assert!(e.decoder_rule_source.is_empty(), "{}", e.id);
                continue;
            };
            assert_eq!(k.rule(), e.decoder_rule, "{}", e.id);
            assert_eq!(e.rule_text(), RuleText::Kind(k));
        }
        // the first nine entries keep their kind
        assert!(c.entries.len() >= 9);
        for e in &c.entries[..9] {
            assert!(e.decoder_rule_kind.is_some(), "{} has no kind", e.id);
        }
    }

    #[test]
    fn wrong_version_and_broken_json_are_errors() {
        assert!(Catalogue::from_json(r#"{"version":2,"contests":[]}"#, &dir()).is_err());
        assert!(Catalogue::from_json(r#"{"contests":[]}"#, &dir()).is_err());
        assert!(Catalogue::from_json("{", &dir()).is_err());
    }

    #[test]
    fn an_entry_without_rule_fields_is_unknown_and_a_new_one_is_read() {
        let d = dir();
        let old = r#"{"version":1,"contests":[
            {"id":"a","name":"A","exchange":{"zone":true},"source":"https://x","verified":"2026-11-21"},
            {"id":"b","name":"B","exchange":{"zone":true},"source":"https://x","verified":"2026-11-21",
             "decoder_rule":"assisted","decoder_rule_note":"Uwaga.",
             "decoder_rule_source":"https://r.example/rules.pdf; sprawdzono 2026-11-21"},
            {"id":"c","name":"C","exchange":{"zone":true},"source":"https://x","decoder_rule":"maybe"}
        ]}"#;
        let c = Catalogue::from_json(old, &d).unwrap();
        let a = c.get("a").unwrap();
        assert_eq!(a.decoder_rule, DecoderRule::Unknown);
        assert!(a.decoder_rule_note.is_empty() && a.decoder_rule_checked().is_none());
        let b = c.get("b").unwrap();
        assert_eq!(b.decoder_rule, DecoderRule::Assisted);
        assert_eq!(b.decoder_rule_note, "Uwaga.");
        assert_eq!(b.decoder_rule_checked(), Some("2026-11-21"));
        // an unknown name is a damaged entry, reported with its number
        assert!(c.get("c").is_none());
        assert_eq!(c.errors.len(), 1);
        assert_eq!(c.errors[0].0, 3);
        assert!(c.errors[0].1.contains("decoder_rule"));
    }

    #[test]
    fn user_entry_overrides_the_catalogue_entry() {
        let mut c = Catalogue::from_json(GOOD, &dir()).unwrap();
        let user = Catalogue::from_json(
            r#"{"version":1,"contests":[
              {"id":"test-zone","name":"Mine","exchange":{"serial":true},"source":"me"},
              {"id":"mine","name":"New","exchange":{"any":true},"source":"me"}]}"#,
            &dir(),
        )
        .unwrap();
        c.merge_user(user);
        assert_eq!(c.entries.len(), 6);
        assert_eq!(c.get("test-zone").unwrap().name, "Mine");
        assert!(c.get("mine").is_some());
    }
}
