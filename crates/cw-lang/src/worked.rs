//! The stations already worked, from the contacts N1MM reports (FUNC2.4, SPEC §14): a list by the identifier of the contact, asked by callsign,
//! band and kind of mode, and the rule that says whether a saved contact is the one an exchange card shows. The packets are untrusted: the list is
//! bounded, and it changes only what is shown.

use crate::bandplan::band_at;
use crate::calls::CallBook;
use crate::n1mm::{Contact, ContactDelete};
use crate::tunecheck::base;
use cw_core::score::{edit_distance, has_callsign_form};
use std::collections::{BTreeMap, VecDeque};

/// The most contacts kept; the oldest goes first.
pub const WORKED_KEPT: usize = 10_000;
/// A contact and a card are of the same station only this close in frequency, Hz.
pub const CLOSE_HZ: f64 = 1000.0;
/// A contact can be saved this long before the last word of the station (it is still sending its `TU`), seconds.
pub const CLOSE_BEFORE_S: f64 = 15.0;
/// A contact can be saved this long after the last word of the station, seconds.
pub const CLOSE_AFTER_S: f64 = 120.0;
/// How many letters of the callsign on a card may be others than in the log, when the log has what the card showed before the second opinion (T67.24).
pub const CHANGED_LETTERS: usize = 2;

/// The kind of mode a station is worked in: in most contests it can be worked again in another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeKind {
    /// Telegraphy.
    Cw,
    /// RTTY.
    Rtty,
    /// Anything else.
    Other,
}

impl ModeKind {
    /// The kind of a mode as N1MM writes it.
    pub fn of(mode: &str) -> Self {
        match mode.trim().to_ascii_uppercase().as_str() {
            "CW" | "CWR" | "CW-R" => Self::Cw,
            "RTTY" | "RTTY-R" | "FSK" | "AFSK" => Self::Rtty,
            _ => Self::Other,
        }
    }
}

/// A callsign without the ending that does not make it another station (`DL1ABC/P` is `DL1ABC`). A prefix of a country stays: `EA8/DL1ABC` can be a new
/// multiplier, and a station that is not marked costs less than one that is left out.
fn whole(call: &str) -> &str {
    ["/P", "/M", "/QRP"]
        .iter()
        .find_map(|e| call.strip_suffix(*e))
        .unwrap_or(call)
}

/// One contact of the list.
#[derive(Clone, Debug)]
struct Done {
    id: String,
    band: &'static str,
    mode: ModeKind,
    unix_s: i64,
}

/// The stations worked in the contest N1MM has open.
#[derive(Clone, Debug, Default)]
pub struct WorkedLog {
    contest: Option<String>,
    /// The contacts by the callsign as [`whole`] gives it.
    by_call: BTreeMap<String, Vec<Done>>,
    /// The callsign of each contact, by its identifier.
    ids: BTreeMap<String, String>,
    /// The identifiers in the order they came.
    order: VecDeque<String>,
}

impl WorkedLog {
    /// A list without contacts.
    pub fn new() -> Self {
        Self::default()
    }

    /// The contest of the list as N1MM names it.
    pub fn contest(&self) -> Option<&str> {
        self.contest.as_deref()
    }

    /// The number of contacts.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether the list has no contact.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// A new contact. One of another contest starts the list over.
    pub fn add(&mut self, c: &Contact) {
        if c.contest.is_some() && c.contest != self.contest {
            *self = Self {
                contest: c.contest.clone(),
                ..Self::default()
            };
        }
        self.put(c);
    }

    /// A contact was changed: it counts for the callsign, band and mode it has now. A change in the log of another contest changes nothing.
    pub fn replace(&mut self, c: &Contact) {
        if c.contest.is_none() || self.contest.is_none() || c.contest == self.contest {
            self.put(c);
        }
    }

    /// A contact was deleted.
    pub fn delete(&mut self, d: &ContactDelete) {
        self.remove(&d.id);
    }

    fn put(&mut self, c: &Contact) {
        self.remove(&c.id);
        let Some(band) = band_at(c.rx_freq_hz) else {
            return;
        };
        let call = whole(&c.call).to_string();
        self.by_call.entry(call.clone()).or_default().push(Done {
            id: c.id.clone(),
            band: band.name,
            mode: ModeKind::of(&c.mode),
            unix_s: c.unix_s,
        });
        self.ids.insert(c.id.clone(), call);
        self.order.push_back(c.id.clone());
        if self.order.len() > WORKED_KEPT {
            if let Some(old) = self.order.front().cloned() {
                self.remove(&old);
            }
        }
    }

    fn remove(&mut self, id: &str) {
        let Some(call) = self.ids.remove(id) else {
            return;
        };
        self.order.retain(|x| x != id);
        if let Some(v) = self.by_call.get_mut(&call) {
            v.retain(|d| d.id != id);
            if v.is_empty() {
                self.by_call.remove(&call);
            }
        }
    }

    /// When `call` was last worked on the band of `hz` in this kind of mode, Unix seconds; `None` when it was not, or outside the bands.
    pub fn worked_at(&self, call: &str, hz: f64, mode: ModeKind) -> Option<i64> {
        let done = self.by_call.get(whole(call))?;
        let band = band_at(hz)?.name;
        done.iter()
            .filter(|d| d.band == band && d.mode == mode)
            .map(|d| d.unix_s)
            .max()
    }
}

/// What an exchange card shows of one station, for [`is_contact_of`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardStation<'a> {
    /// Its callsign.
    pub call: &'a str,
    /// What the card had in the place of the callsign before the second opinion: it stands beside it ([`crate::firstwords::AreaFirst::call`]).
    pub before: Option<&'a str>,
    /// The stream time of its last word.
    pub t_last: f64,
    /// Its frequency, Hz.
    pub hz: f64,
}

/// Whether the contact saved at stream time `t_contact` is the one with the station of the card: the same callsign (without `/P` and the like),
/// the same band and frequency ([`CLOSE_HZ`]), and near its last word in time. The operator may have logged what the card had before the second opinion: that is
/// the same station when at most [`CHANGED_LETTERS`] of its callsign are other letters now (T67.24).
pub fn is_contact_of(c: &Contact, t_contact: f64, card: &CardStation) -> bool {
    let same_band = match (band_at(c.rx_freq_hz), band_at(card.hz)) {
        (Some(a), Some(b)) => a.name == b.name,
        _ => false,
    };
    let (logged, call) = (base(&c.call), base(card.call));
    let changed = || edit_distance(logged.as_bytes(), call.as_bytes());
    let before = card.before.is_some_and(|b| base(b) == logged) && changed() <= CHANGED_LETTERS;
    (logged == call || before)
        && same_band
        && (c.rx_freq_hz - card.hz).abs() <= CLOSE_HZ
        && (card.t_last - CLOSE_BEFORE_S..=card.t_last + CLOSE_AFTER_S).contains(&t_contact)
}

/// Whether the operator is told of `read`, the callsign that the second opinion has where the card had the station of a contact that is in the log as
/// `logged` (T67.22, [`crate::qso::QsoBank::logged_readings`]): the `book` has it, and it is one letter from the logged one, or two when the book does not
/// have that one. Without a book one letter is the limit. A reading that only lost the start or the end of the logged callsign is no other callsign.
pub fn speaks_against(logged: &str, read: &str, book: Option<&CallBook>) -> bool {
    let (logged, read) = (base(logged), base(read));
    let has = |call: &str| book.is_none_or(|b| b.contains(call));
    if !has_callsign_form(read) || !has(read) || logged.starts_with(read) || logged.ends_with(read)
    {
        return false;
    }
    match edit_distance(logged.as_bytes(), read.as_bytes()) {
        1 => true,
        2 => !has(logged),
        _ => false,
    }
}

/// The identifier in the catalogue (`contests/contests.json`) of a contest as N1MM names it; `None` for one the catalogue does not have. The names
/// are from the list of contests in the manual of N1MM (read 2026-12-23), not from the sample: that one only has `DX`.
pub fn catalogue_id(n1mm_name: &str) -> Option<&'static str> {
    Some(match n1mm_name.trim().to_ascii_uppercase().as_str() {
        "CQWWCW" => "cqww-cw",
        "CQWPXCW" => "cqwpx-cw",
        "ARRLDXCW" => "arrl-dx-cw",
        "IARU" => "iaru-hf",
        "SPDX" => "spdx",
        "ALLASIACW" => "aadx-cw",
        "ARRLRTTY" => "arrl-rtty-ru",
        "CQWWRTTY" => "cqww-rtty",
        "CQWPXRTTY" => "cqwpx-rtty",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn contact(id: &str, call: &str, hz: f64) -> Contact {
        Contact {
            id: id.into(),
            unix_s: 1000,
            contest: Some("CQWWCW".into()),
            my_call: None,
            call: call.into(),
            old_call: None,
            rx_freq_hz: hz,
            mode: "CW".into(),
            radio_nr: 1,
            is_original: true,
        }
    }

    #[test]
    fn a_station_is_worked_on_its_band_and_in_its_mode_only() {
        let mut w = WorkedLog::new();
        assert!(w.is_empty() && w.contest().is_none());
        w.add(&contact("1", "DL1ABC/P", 14_030_000.0));
        assert_eq!((w.len(), w.contest()), (1, Some("CQWWCW")));
        let at = |c: &str, hz, m| w.worked_at(c, hz, m);
        assert_eq!(at("DL1ABC", 14_050_000.0, ModeKind::Cw), Some(1000));
        assert_eq!(at("DL1ABC", 7_010_000.0, ModeKind::Cw), None);
        assert_eq!(at("DL1ABC/QRP", 14_050_000.0, ModeKind::Cw), Some(1000));
        assert_eq!(at("EA8/DL1ABC", 14_050_000.0, ModeKind::Cw), None);
        assert_eq!(at("DL1ABC", 14_050_000.0, ModeKind::Rtty), None);
        assert_eq!(at("DL1ABD", 14_050_000.0, ModeKind::Cw), None);
        assert_eq!(at("DL1ABC", 12_000_000.0, ModeKind::Cw), None);
    }

    #[test]
    fn a_change_moves_the_contact_and_a_deletion_takes_it_back() {
        let mut w = WorkedLog::new();
        w.add(&contact("1", "K9TST", 14_030_000.0));
        w.replace(&contact("1", "K11TST", 14_030_000.0));
        let at = |w: &WorkedLog, c: &str| w.worked_at(c, 14_030_000.0, ModeKind::Cw).is_some();
        assert!(!at(&w, "K9TST") && at(&w, "K11TST") && w.len() == 1);
        let mut other = contact("1", "K5TST", 14_030_000.0);
        other.contest = Some("DX".into());
        w.replace(&other);
        assert!(at(&w, "K11TST"), "a change in another log");
        w.delete(&ContactDelete {
            id: "1".into(),
            unix_s: 1000,
            call: "K11TST".into(),
        });
        assert!(w.is_empty() && !at(&w, "K11TST"));
    }

    #[test]
    fn another_contest_starts_over_and_the_list_is_bounded() {
        let mut w = WorkedLog::new();
        for i in 0..WORKED_KEPT + 5 {
            w.put(&contact(&i.to_string(), "DL1ABC", 14_030_000.0));
        }
        assert_eq!((w.len(), w.order.len()), (WORKED_KEPT, WORKED_KEPT));
        assert_eq!(w.by_call["DL1ABC"].len(), WORKED_KEPT);
        let mut c = contact("x", "SP9XYZ", 14_030_000.0);
        c.contest = Some("DX".into());
        w.add(&c);
        assert_eq!((w.len(), w.contest()), (1, Some("DX")));
    }

    #[test]
    fn a_contact_belongs_to_the_card_by_callsign_band_frequency_and_time() {
        let c = contact("1", "DL1ABC", 14_030_000.0);
        let card = CardStation {
            call: "DL1ABC/P",
            before: None,
            t_last: 100.0,
            hz: 14_030_400.0,
        };
        assert!(is_contact_of(&c, 100.0, &card));
        assert!(is_contact_of(&c, 86.0, &card) && is_contact_of(&c, 219.0, &card));
        assert!(!is_contact_of(&c, 84.0, &card) && !is_contact_of(&c, 221.0, &card));
        let with = |f: &dyn Fn(&mut CardStation<'static>)| {
            let mut x = card;
            f(&mut x);
            is_contact_of(&c, 100.0, &x)
        };
        assert!(!with(&|x| x.call = "DL1ABD"), "another callsign");
        assert!(!with(&|x| x.hz = 7_030_000.0), "another band");
        assert!(!with(&|x| x.hz = 14_031_100.0), "another frequency");
        // the second opinion has other letters than the first reading that is in the log (T67.24)
        let logged = |before: &'static str, call: &'static str, t: f64| {
            let before = Some(before);
            is_contact_of(
                &c,
                t,
                &CardStation {
                    call,
                    before,
                    ..card
                },
            )
        };
        assert!(logged("DL1ABC", "DL1ABD", 100.0) && logged("DL1ABC/P", "DL1AXX", 100.0));
        assert!(!logged("DL1ABC", "DL1XXX", 100.0), "three letters");
        assert!(!logged("DL1ABC", "DL1ABD", 221.0), "too late");
        assert!(!logged("DL1ABK", "DL1ABD", 100.0), "another first reading");
    }

    /// T67.22: which other callsign of the second opinion is worth a word beside the contact that is in the log.
    #[test]
    fn a_reading_speaks_against_a_logged_callsign_one_letter_away_that_the_book_has() {
        let calls = ["G4XYZ", "DL1ABC", "DL1ABD", "DL2ABD", "OH2XY"];
        let book = CallBook::from_calls(calls.map(String::from));
        for (logged, read, want, alone) in [
            ("G4XYA", "G4XYZ", true, true),
            ("G4XYA/P", "G4XYZ/QRP", true, true),
            // the first letter was missing when it was logged
            ("4XYZ", "G4XYZ", true, true),
            // both are in the book: one letter only
            ("DL1ABC", "DL1ABD", true, true),
            ("DL1ABC", "DL2ABD", false, false),
            ("DL1AAA", "DL1ABC", true, false),
            ("DL9XYZ", "DL1ABC", false, false),
            // the book has the logged one, or none of the two
            ("G4XYZ", "G4XYA", false, true),
            ("SP9AAA", "SP9AAB", false, true),
            // the same station, and one that only lost its start or its end
            ("G4XYZ/P", "G4XYZ", false, false),
            ("SG4XYZ", "G4XYZ", false, false),
            ("OH2XYA", "OH2XY", false, false),
            ("5NNA", "5NNB", false, true),
            ("TEST", "TESTA", false, false),
        ] {
            let what = format!("{logged} {read}");
            assert_eq!(speaks_against(logged, read, Some(&book)), want, "{what}");
            assert_eq!(speaks_against(logged, read, None), alone, "{what}");
        }
    }

    #[test]
    fn the_contests_of_the_catalogue_have_a_name_in_n1mm() {
        let names = [
            "CQWWCW",
            "CQWPXCW",
            "ARRLDXCW",
            "IARU",
            "SPDX",
            "ALLASIACW",
            "ARRLRTTY",
            "CQWWRTTY",
            "CQWPXRTTY",
        ];
        let ids: Vec<&str> = names.iter().filter_map(|n| catalogue_id(n)).collect();
        let text = include_str!("../../../contests/contests.json");
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        for id in &ids {
            assert!(v.to_string().contains(&format!("\"id\":\"{id}\"")), "{id}");
        }
        assert_eq!(ids.len(), 9);
        assert_eq!(catalogue_id("DX"), None);
    }

    #[test]
    fn the_modes_of_n1mm_fall_into_three_kinds() {
        assert_eq!(ModeKind::of("cw"), ModeKind::Cw);
        assert_eq!(ModeKind::of("RTTY"), ModeKind::Rtty);
        assert_eq!(ModeKind::of("USB"), ModeKind::Other);
    }
}
