//! Reader of the UDP packets of N1MM Logger+ (FUNC2.2, SPEC §14).
//!
//! One datagram is one small XML document. Any program on the machine can send one, so all of it is untrusted: the size, the depth
//! and the number of tags have fixed limits, every value is checked before it is returned, and nothing here panics. There is no
//! socket here and nothing is sent to N1MM.
//!
//! The field names and units come from `testdata/n1mm-udp/` (N1MM 1.0.11118.0).

use crate::chase::Worth;
use crate::profile::valid_call;
use std::borrow::Cow;
use thiserror::Error;

/// The longest datagram that is read, bytes; the largest one of the sample has under 2 KB.
pub const MAX_DATAGRAM: usize = 16 * 1024;
/// The deepest nesting of tags.
pub const MAX_DEPTH: usize = 8;
/// The most opening tags in one datagram.
pub const MAX_TAGS: usize = 256;
/// The most characters kept of a text field; the rest is cut off.
pub const MAX_TEXT: usize = 64;
/// The lowest frequency accepted, Hz (as in `cw-rig`).
pub const FREQ_MIN_HZ: f64 = 100_000.0;
/// The highest frequency accepted, Hz (as in `cw-rig`).
pub const FREQ_MAX_HZ: f64 = 60_000_000.0;

/// Why a datagram was refused.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum N1mmError {
    /// Longer than [`MAX_DATAGRAM`].
    #[error("the datagram has {0} bytes, more than {MAX_DATAGRAM}")]
    TooLong(usize),
    /// Not UTF-8.
    #[error("the datagram is not UTF-8")]
    NotUtf8,
    /// Not the XML that N1MM sends; the text says what is wrong.
    #[error("damaged XML: {0}")]
    Xml(&'static str),
    /// A field that the message needs is not there or is empty.
    #[error("no field {0}")]
    Missing(&'static str),
    /// A field has a value that cannot be right.
    #[error("bad value of the field {0}")]
    BadValue(&'static str),
}

/// The state of a radio (`<RadioInfo>`): sent about every 10 s and at once after a change.
#[derive(Clone, Debug, PartialEq)]
pub struct RadioInfo {
    /// The name of the station (computer) that sent it.
    pub station: Option<String>,
    /// The radio the packet is about.
    pub radio_nr: u8,
    /// The radio that is active in N1MM.
    pub active_radio_nr: u8,
    /// The receive frequency, Hz.
    pub freq_hz: f64,
    /// The transmit frequency, Hz.
    pub tx_freq_hz: f64,
    /// The mode as N1MM writes it, e.g. `CW`.
    pub mode: String,
    /// The callsign of the station in the log, when it has the form of one.
    pub my_call: Option<String>,
    /// The callsign of the operator, when it has the form of one.
    pub op_call: Option<String>,
    /// Run (`true`) or search and pounce.
    pub is_running: bool,
    /// Whether the radio works split.
    pub is_split: bool,
    /// Whether N1MM is sending. This field is the only sign of it: `FunctionKeyCaption` stays filled after the message has ended.
    pub is_transmitting: bool,
    /// Whether N1MM has a link to the radio; without one the frequency is what the operator typed there. `None` when the packet does not say.
    pub is_connected: Option<bool>,
}

/// A contact written to the log (`<contactinfo>`) or changed in it (`<contactreplace>`).
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    /// The identifier of the contact; a change and a deletion carry the same one.
    pub id: String,
    /// The time of the contact, Unix seconds (UTC); a change keeps the first time.
    pub unix_s: i64,
    /// The contest as N1MM names it.
    pub contest: Option<String>,
    /// The own callsign, when it has the form of one.
    pub my_call: Option<String>,
    /// The callsign worked.
    pub call: String,
    /// The callsign before a change; in a new contact it equals [`Contact::call`].
    pub old_call: Option<String>,
    /// The receive frequency, Hz.
    pub rx_freq_hz: f64,
    /// The mode as N1MM writes it.
    pub mode: String,
    /// The radio it was made with.
    pub radio_nr: u8,
    /// Whether it was logged on the computer that sent the packet and not passed on from another one of the contest network; a packet that does
    /// not say counts as such.
    pub is_original: bool,
}

/// A contact removed from the log (`<contactdelete>`).
#[derive(Clone, Debug, PartialEq)]
pub struct ContactDelete {
    /// The identifier of the contact.
    pub id: String,
    /// The time of the contact, Unix seconds (UTC).
    pub unix_s: i64,
    /// The callsign of the contact.
    pub call: String,
}

/// What N1MM says of a spotted station against its log (`status`). The sample has `single mult` and `cq`; the other names are from the
/// documentation of N1MM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotStatus {
    /// `double mult`
    DoubleMult,
    /// `single mult`
    SingleMult,
    /// `new qso`
    NewQso,
    /// `dupe`
    Dupe,
    /// `cq`: the own CQ frequency.
    Cq,
    /// `busy`
    Busy,
    /// `bust`: a busted callsign.
    Bust,
    /// `qtc`
    Qtc,
    /// Another name.
    Unknown,
}

impl SpotStatus {
    fn parse(s: &str) -> Self {
        match s {
            "double mult" => Self::DoubleMult,
            "single mult" => Self::SingleMult,
            "new qso" => Self::NewQso,
            "dupe" => Self::Dupe,
            "cq" => Self::Cq,
            "busy" => Self::Busy,
            "bust" => Self::Bust,
            "qtc" => Self::Qtc,
            _ => Self::Unknown,
        }
    }

    /// What a contact with the station is worth to the Chaser.
    pub fn worth(self) -> Worth {
        match self {
            Self::DoubleMult => Worth::DoubleMult,
            Self::SingleMult => Worth::Mult,
            Self::NewQso => Worth::NewStation,
            Self::Unknown => Worth::Unknown,
            Self::Dupe | Self::Cq | Self::Busy | Self::Bust | Self::Qtc => Worth::NotWanted,
        }
    }
}

/// What to do with a spot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotAction {
    /// It appeared; its worth.
    Add(SpotStatus),
    /// It is gone. N1MM gives no status then.
    Delete,
}

/// A spot on the Bandmap (`<spot>`).
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// The callsign spotted.
    pub call: String,
    /// Its frequency, Hz.
    pub freq_hz: f64,
    /// Who spotted it; a skimmer ends with `-#`.
    pub spotter: Option<String>,
    /// The time of the spot, Unix seconds (UTC).
    pub unix_s: i64,
    /// The mode as N1MM writes it.
    pub mode: String,
    /// Added or deleted.
    pub action: SpotAction,
}

/// One message of N1MM.
#[derive(Clone, Debug, PartialEq)]
pub enum N1mmMessage {
    /// The state of a radio.
    Radio(RadioInfo),
    /// A new contact.
    Contact(Contact),
    /// A contact was changed.
    Replace(Contact),
    /// A contact was deleted.
    Delete(ContactDelete),
    /// A spot was added or deleted.
    Spot(Spot),
    /// A packet this program has no use for (`dynamicresults`, `lookupinfo`, …); its inside is not checked.
    Other,
}

/// The packets that are read.
const KNOWN: [&str; 5] = [
    "RadioInfo",
    "contactinfo",
    "contactreplace",
    "contactdelete",
    "spot",
];

/// Reads one datagram.
pub fn parse_datagram(datagram: &[u8]) -> Result<N1mmMessage, N1mmError> {
    if datagram.len() > MAX_DATAGRAM {
        return Err(N1mmError::TooLong(datagram.len()));
    }
    let text = std::str::from_utf8(datagram).map_err(|_| N1mmError::NotUtf8)?;
    let mut xml = Xml::new(text);
    let root = match xml.next_tag()? {
        Some(Tag::Open(name) | Tag::Empty(name)) if !KNOWN.contains(&name) => {
            return Ok(N1mmMessage::Other)
        }
        Some(Tag::Open(name)) => name,
        Some(_) => return Err(N1mmError::Xml("no opening tag")),
        None => return Err(N1mmError::Xml("no tag")),
    };
    let f = Fields(xml.fields_of(root)?);
    Ok(match root {
        "RadioInfo" => N1mmMessage::Radio(RadioInfo {
            station: f.text("StationName"),
            radio_nr: f.radio("RadioNr")?,
            active_radio_nr: f.radio("ActiveRadioNr")?,
            freq_hz: f.freq("Freq", 10.0)?,
            tx_freq_hz: f.freq("TXFreq", 10.0)?,
            mode: f.need_text("Mode")?,
            my_call: f.call_if_any("mycall"),
            op_call: f.call_if_any("OpCall"),
            is_running: f.flag("IsRunning")?,
            is_split: f.flag("IsSplit")?,
            is_transmitting: f.flag("IsTransmitting")?,
            is_connected: f.flag("IsConnected").ok(),
        }),
        "contactinfo" => N1mmMessage::Contact(f.contact()?),
        "contactreplace" => N1mmMessage::Replace(f.contact()?),
        "contactdelete" => N1mmMessage::Delete(ContactDelete {
            id: f.id()?,
            unix_s: f.time("timestamp")?,
            call: f.call("call")?,
        }),
        _ => N1mmMessage::Spot(Spot {
            call: f.call("dxcall")?,
            freq_hz: f.freq("frequency", 1000.0)?,
            spotter: f.text("spottercall"),
            unix_s: f.time("timestamp")?,
            mode: f.need_text("mode")?,
            action: match f.need("action")? {
                "add" => SpotAction::Add(SpotStatus::parse(f.need("status")?)),
                "delete" => SpotAction::Delete,
                _ => return Err(N1mmError::BadValue("action")),
            },
        }),
    })
}

/// The fields directly under the root, in their order.
struct Fields<'a>(Vec<(&'a str, Cow<'a, str>)>);

impl Fields<'_> {
    /// The value without the spaces around it; `None` when the field is absent or empty.
    fn get(&self, name: &str) -> Option<&str> {
        let (_, v) = self.0.iter().find(|(n, _)| *n == name)?;
        Some(v.trim()).filter(|v| !v.is_empty())
    }

    fn need(&self, name: &'static str) -> Result<&str, N1mmError> {
        self.get(name).ok_or(N1mmError::Missing(name))
    }

    /// Text for the screen: no control characters, at most [`MAX_TEXT`] characters.
    fn text(&self, name: &str) -> Option<String> {
        let t: String = self
            .get(name)?
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_TEXT)
            .collect();
        Some(t).filter(|t| !t.is_empty())
    }

    fn need_text(&self, name: &'static str) -> Result<String, N1mmError> {
        self.text(name).ok_or(N1mmError::Missing(name))
    }

    /// An identifier is compared, so a long one is refused and not cut.
    fn id(&self) -> Result<String, N1mmError> {
        let v = self.need("ID")?;
        if v.len() > MAX_TEXT || !v.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(N1mmError::BadValue("ID"));
        }
        Ok(v.to_owned())
    }

    fn call(&self, name: &'static str) -> Result<String, N1mmError> {
        self.need(name)?;
        self.call_if_any(name).ok_or(N1mmError::BadValue(name))
    }

    fn call_if_any(&self, name: &str) -> Option<String> {
        let v = self.get(name).filter(|v| v.len() <= MAX_TEXT)?;
        Some(v.to_ascii_uppercase()).filter(|c| valid_call(c))
    }

    fn flag(&self, name: &'static str) -> Result<bool, N1mmError> {
        match self.need(name)? {
            "True" => Ok(true),
            "False" => Ok(false),
            _ => Err(N1mmError::BadValue(name)),
        }
    }

    fn radio(&self, name: &'static str) -> Result<u8, N1mmError> {
        match self.need(name)? {
            "1" => Ok(1),
            "2" => Ok(2),
            _ => Err(N1mmError::BadValue(name)),
        }
    }

    /// A frequency in units of `unit_hz`, as Hz. The decimal sign may be a comma: Windows can be set so.
    fn freq(&self, name: &'static str, unit_hz: f64) -> Result<f64, N1mmError> {
        let bad = N1mmError::BadValue(name);
        let v = self.need(name)?;
        let plain = |b: u8| b.is_ascii_digit() || b == b'.' || b == b',';
        if v.len() > 16 || !v.bytes().all(plain) {
            return Err(bad);
        }
        let hz = v
            .replace(',', ".")
            .parse::<f64>()
            .map_err(|_| bad.clone())?
            * unit_hz;
        if (FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&hz) {
            Ok(hz)
        } else {
            Err(bad)
        }
    }

    fn time(&self, name: &'static str) -> Result<i64, N1mmError> {
        unix_of(self.need(name)?).ok_or(N1mmError::BadValue(name))
    }

    fn contact(&self) -> Result<Contact, N1mmError> {
        Ok(Contact {
            id: self.id()?,
            unix_s: self.time("timestamp")?,
            contest: self.text("contestname"),
            my_call: self.call_if_any("mycall"),
            call: self.call("call")?,
            old_call: self.call_if_any("oldcall"),
            rx_freq_hz: self.freq("rxfreq", 10.0)?,
            mode: self.need_text("mode")?,
            radio_nr: self.radio("radionr")?,
            is_original: self.get("IsOriginal") != Some("False"),
        })
    }
}

/// Unix seconds of `2026-12-23 18:02:15` (UTC), for the years 2000-2099.
fn unix_of(s: &str) -> Option<i64> {
    let b: &[u8; 19] = s.as_bytes().try_into().ok()?;
    let shape = b"dddd-dd-dd dd:dd:dd";
    let fits = |(c, p): (&u8, &u8)| {
        if *p == b'd' {
            c.is_ascii_digit()
        } else {
            c == p
        }
    };
    if !b.iter().zip(shape).all(fits) {
        return None;
    }
    let n = |from: usize, to: usize| s.get(from..to)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, sec) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let leap = i64::from(y % 4 == 0); // right for 2000-2099
    let days_in = match mo {
        2 => 28 + leap,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(2000..2100).contains(&y) || !(1..=days_in).contains(&d) || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    // days from 1970-01-01; March is the first month, so the leap day is the last of its year
    let (y, m) = if mo > 2 { (y, mo - 3) } else { (y - 1, mo + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + sec)
}

enum Tag<'a> {
    Open(&'a str),
    Close(&'a str),
    /// `<name/>`
    Empty(&'a str),
}

/// A reader of the plain XML of N1MM: tags, attributes (skipped), text and the declaration. Comments, `DOCTYPE` and `CDATA` are refused.
struct Xml<'a> {
    rest: &'a str,
    /// The raw text in front of the last tag.
    before: &'a str,
    opened: usize,
}

impl<'a> Xml<'a> {
    fn new(text: &'a str) -> Self {
        let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text).trim_start();
        if let Some((_, after)) = rest.strip_prefix("<?xml").and_then(|r| r.split_once("?>")) {
            rest = after;
        }
        Self {
            rest: rest.trim_start(),
            before: "",
            opened: 0,
        }
    }

    fn next_tag(&mut self) -> Result<Option<Tag<'a>>, N1mmError> {
        let Some((before, after)) = self.rest.split_once('<') else {
            self.before = self.rest;
            self.rest = "";
            return Ok(None);
        };
        // the end of the tag, not counting a `>` inside a quoted attribute
        let mut quote = None;
        let end = after
            .bytes()
            .position(|b| {
                match quote {
                    Some(q) if q == b => quote = None,
                    Some(_) => {}
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    None => return b == b'>',
                }
                false
            })
            .ok_or(N1mmError::Xml("a tag without an end"))?;
        let (inside, rest) = after.split_at(end);
        self.before = before;
        self.rest = rest.get(1..).unwrap_or("");
        let (inside, closing) = match inside.strip_prefix('/') {
            Some(i) => (i, true),
            None => (inside, false),
        };
        let (inside, empty) = match inside.strip_suffix('/') {
            Some(i) if !closing => (i, true),
            _ => (inside, false),
        };
        let name = inside
            .split(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or("");
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(N1mmError::Xml("a tag without a plain name"));
        }
        if closing {
            return Ok(Some(Tag::Close(name)));
        }
        self.opened += 1;
        if self.opened > MAX_TAGS {
            return Err(N1mmError::Xml("too many tags"));
        }
        Ok(Some(if empty {
            Tag::Empty(name)
        } else {
            Tag::Open(name)
        }))
    }

    /// The text fields directly under the open tag `root`, up to its end, which must be the end of the datagram too. What is nested
    /// deeper is checked for its form and skipped.
    fn fields_of(&mut self, root: &'a str) -> Result<Vec<(&'a str, Cow<'a, str>)>, N1mmError> {
        let mut open = vec![root];
        let mut fields: Vec<(&str, Cow<str>)> = Vec::new();
        let mut leaf = false; // the tag opened last has had no tag inside
        while !open.is_empty() {
            match self.next_tag()?.ok_or(N1mmError::Xml("cut off"))? {
                Tag::Open(name) => {
                    if open.len() >= MAX_DEPTH {
                        return Err(N1mmError::Xml("nested too deep"));
                    }
                    open.push(name);
                    leaf = true;
                }
                Tag::Empty(_) => leaf = false,
                Tag::Close(name) => {
                    if open.pop() != Some(name) {
                        return Err(N1mmError::Xml("tags that do not match"));
                    }
                    if leaf && open.len() == 1 {
                        if fields.iter().any(|(n, _)| *n == name) {
                            return Err(N1mmError::Xml("a field given twice"));
                        }
                        fields.push((name, unescape(self.before)?));
                    }
                    leaf = false;
                }
            }
        }
        if !self.rest.trim().is_empty() {
            return Err(N1mmError::Xml("text after the end"));
        }
        Ok(fields)
    }
}

/// Replaces the five entities of XML and the numbered ones.
fn unescape(s: &str) -> Result<Cow<'_, str>, N1mmError> {
    if !s.contains('&') {
        return Ok(Cow::Borrowed(s));
    }
    let bad = || N1mmError::Xml("an unknown entity");
    let mut parts = s.split('&');
    let mut out = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let (name, text) = part.split_once(';').ok_or_else(bad)?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = name.strip_prefix('#').ok_or_else(bad)?;
                let code = match n.strip_prefix('x') {
                    Some(h) => u32::from_str_radix(h, 16),
                    None => n.parse(),
                };
                code.ok().and_then(char::from_u32).ok_or_else(bad)?
            }
        });
        out.push_str(text);
    }
    Ok(Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOT: &str = "<spot><dxcall>K2TST</dxcall><frequency>14025.3</frequency><spottercall>K3TST-#</spottercall>\
        <timestamp>2026-12-23 18:00:31</timestamp><action>add</action><mode>CW</mode><status>new qso</status></spot>";

    fn spot(from: &str, to: &str) -> Result<N1mmMessage, N1mmError> {
        assert!(SPOT.contains(from), "{from}");
        parse_datagram(SPOT.replace(from, to).as_bytes())
    }

    fn spot_hz(freq: &str) -> Option<f64> {
        match spot("14025.3", freq) {
            Ok(N1mmMessage::Spot(s)) => Some(s.freq_hz),
            _ => None,
        }
    }

    #[test]
    fn times_are_utc_and_checked() {
        assert_eq!(unix_of("2000-01-01 00:00:00"), Some(946_684_800));
        assert_eq!(unix_of("2024-02-29 12:00:00"), Some(1_709_208_000));
        assert_eq!(unix_of("2024-03-01 00:00:00"), Some(1_709_251_200));
        for bad in [
            "1900-01-01 00:00:00",
            "2026-02-29 00:00:00",
            "2026-13-01 00:00:00",
            "2026-00-01 00:00:00",
            "2026-12-00 00:00:00",
            "2026-12-23 24:00:00",
            "2026-12-23T18:00:00",
            "2026-12-23 18:00",
            "+026-12-23 18:00:00",
            "żż26-12-23 18:00:0",
        ] {
            assert_eq!(unix_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn frequencies_keep_their_tenths_and_stay_in_range() {
        for (text, hz) in [
            ("14025.3", 14_025_300.0),
            ("14025,3", 14_025_300.0),
            ("7003", 7_003_000.0),
        ] {
            assert!((spot_hz(text).unwrap() - hz).abs() < 1e-3, "{text}");
        }
        for bad in [
            "0", "99", "60001", "-7003", "1e4", "NaN", "inf", "14.025.3", "14,025.3", ".",
            "7003 kHz",
        ] {
            assert_eq!(spot_hz(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_status_has_its_worth() {
        for (name, worth) in [
            ("double mult", Worth::DoubleMult),
            ("single mult", Worth::Mult),
            ("new qso", Worth::NewStation),
            ("dupe", Worth::NotWanted),
            ("cq", Worth::NotWanted),
            ("busy", Worth::NotWanted),
            ("bust", Worth::NotWanted),
            ("qtc", Worth::NotWanted),
            ("something else", Worth::Unknown),
        ] {
            let Ok(N1mmMessage::Spot(Spot {
                action: SpotAction::Add(s),
                ..
            })) = spot("new qso", name)
            else {
                panic!("{name}");
            };
            assert_eq!(s.worth(), worth, "{name}");
        }
    }

    #[test]
    fn a_missing_or_wrong_field_is_named() {
        assert_eq!(spot("K2TST", " "), Err(N1mmError::Missing("dxcall")));
        assert_eq!(spot("K2TST", "../../x"), Err(N1mmError::BadValue("dxcall")));
        assert_eq!(spot("new qso", ""), Err(N1mmError::Missing("status")));
        assert_eq!(spot("add", "explode"), Err(N1mmError::BadValue("action")));
        assert!(spot("add</action>", "delete</action>").is_ok());
    }

    #[test]
    fn text_is_unescaped_cleaned_and_cut() {
        let spotter = |v: &str| match spot("K3TST-#", v) {
            Ok(N1mmMessage::Spot(s)) => s.spotter,
            other => panic!("{other:?}"),
        };
        assert_eq!(spotter("A&amp;B &#60;&#x3e;").as_deref(), Some("A&B <>"));
        assert_eq!(spotter("A&#10;B\u{7}C").as_deref(), Some("ABC"));
        assert_eq!(spotter(&"ż".repeat(500)).unwrap().chars().count(), MAX_TEXT);
        assert_eq!(spotter(""), None);
        for bad in ["&nbsp;", "&", "&#xD800;", "&#99999999999;"] {
            assert!(spot("K3TST-#", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_form_of_the_xml_is_checked() {
        assert!(spot("<mode>", "<mode a=\"x > y\" b='\"'>").is_ok());
        assert!(
            spot("<mode>", "<new/><deep><mode>SSB</mode></deep><mode>").is_ok(),
            "unknown fields are skipped"
        );
        for (from, to) in [
            ("</spot>", ""),
            ("</spot>", "</spot><spot>"),
            ("</mode>", "</Mode>"),
            ("<mode>", "<mode>CW</mode><mode>"),
            ("<mode>", "<!-- x --><mode>"),
            ("<mode>", "<mode a=\">"),
            ("<mode>", "< mode>"),
        ] {
            assert!(
                matches!(spot(from, to), Err(N1mmError::Xml(_))),
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn packets_of_other_kinds_are_no_error() {
        assert_eq!(
            parse_datagram(b"<AppInfo></AppInfo>"),
            Ok(N1mmMessage::Other)
        );
        assert_eq!(parse_datagram(b"<lookupinfo/>"), Ok(N1mmMessage::Other));
        assert!(parse_datagram(b"<spot/>").is_err());
    }
}
