//! What the exchange card of M66 (T66.6) derives from the two fixed areas, shared by the program and the page (`web/exchcard.js` is the twin): the steps
//! of the QSO (facts), the state of a field, whether a previous exchange is complete, the role of a station for the label on the waterfall, and the
//! station whose end is supposed. Pure: nothing here guesses a role; an unknown role (`?`) or an unsure callsign has no role.

use crate::exchange::ExchangeFormat;
use crate::exchtracker::ExchangeView;
use crate::qso::{Area, Areas};
use crate::radar::{PhaseKind, RadarRow};

/// The steps of a QSO as far as the card shows them, each a fact read from the areas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Steps {
    /// A station that runs is on the card (a CQ was read).
    pub cq: bool,
    /// A caller is on the card.
    pub call: bool,
    /// An exchange (a report or a field) was read from either area.
    pub exchange: bool,
}

fn has_call(a: &Area) -> bool {
    a.call.as_deref().is_some_and(|c| c != "?")
}

/// Whether the station of `a` is the one with the callsign `call` in the Radar or in a label of the waterfall. They have what was read; the card shows that
/// too, or a callsign of the list, and then `read` is what it has read itself ([`crate::qso::QsoBank::read_on`], T67.20).
pub fn is_station(a: &Area, read: Option<&str>, call: &str) -> bool {
    has_call(a) && (a.call.as_deref() == Some(call) || read == Some(call))
}

/// A callsign of the list on the exchange card, and what the card itself has read there (T67.20).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedCall {
    /// The callsign the card shows.
    pub shown: String,
    /// What the card has read.
    pub read: String,
}

/// The callsigns of the list that the areas show, of the run station and of the caller; `read` is of [`crate::qso::QsoBank::read_on`].
pub fn listed_calls(areas: &Areas, read: &[Option<String>; 2]) -> [Option<ListedCall>; 2] {
    let of = |a: &Area, read: &Option<String>| {
        Some(ListedCall {
            shown: a.call.clone()?,
            read: read.clone()?,
        })
    };
    [of(&areas.run, &read[0]), of(&areas.caller, &read[1])]
}

/// The callsign of the list that the card shows for a station that the Radar calls `call`: the Radar keeps what was read, so the two differ. `?` is any
/// character. `None` where the card shows what the Radar does.
pub fn listed_instead<'a>(
    listed: &'a [Option<ListedCall>; 2],
    call: &str,
) -> Option<&'a ListedCall> {
    let same = |read: &str| {
        let any = |(a, b): (char, char)| a == b || a == '?' || b == '?';
        read.chars().count() == call.chars().count() && read.chars().zip(call.chars()).all(any)
    };
    let mut listed = listed.iter().flatten();
    listed.find(|l| l.shown != call && same(&l.read))
}

/// The steps of the QSO from the two areas.
pub fn qso_steps(areas: &Areas) -> Steps {
    let any = |a: &Area| {
        a.exchange
            .as_ref()
            .is_some_and(|e| e.report.is_some() || e.field.is_some())
    };
    Steps {
        cq: has_call(&areas.run),
        call: has_call(&areas.caller),
        exchange: any(&areas.run) || any(&areas.caller),
    }
}

/// The state of a field of the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldState {
    /// Read, with no other reading.
    Sure,
    /// Read with another reading beside it, or marked with `?`.
    Unsure,
    /// Not heard (a dash).
    Missing,
}

impl FieldState {
    /// The shape that goes with the state (never the colour alone).
    pub fn glyph(self) -> char {
        match self {
            Self::Sure => '\u{2713}',
            Self::Unsure => '?',
            Self::Missing => '\u{2013}',
        }
    }
}

/// The state of a field from its shown value and the other readings of it.
pub fn field_state(value: &str, alts: usize) -> FieldState {
    let v = value.trim();
    if v.is_empty() || v == "-" || v == "\u{2013}" {
        FieldState::Missing
    } else if alts > 0 || v.contains('?') {
        FieldState::Unsure
    } else {
        FieldState::Sure
    }
}

/// Whether the operator should check the field of the caller by ear (T67.45): it was read in one transmission only. A zone that fits the country of its
/// sender is checked already.
pub fn check_by_ear(v: &ExchangeView, format: &ExchangeFormat) -> bool {
    let checked =
        matches!(format, ExchangeFormat::RstZone) && v.call_is_sender && v.zone_note.is_none();
    v.field.is_some() && !v.field_again && !checked
}

/// Whether a previous exchange is complete: it has a report and a field.
pub fn exchange_complete(v: &ExchangeView) -> bool {
    v.report.is_some() && v.field.is_some()
}

/// The role of a station on the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StationRole {
    /// The station that runs (CQ).
    Cq,
    /// The station called.
    Caller,
}

/// The role of the station with this callsign: only for a callsign that is sure and is the callsign of one of the areas (an area with `?` has no role) or
/// what the card has read there ([`is_station`]).
pub fn role_of(
    areas: &Areas,
    read: &[Option<String>; 2],
    call: &str,
    call_is_unsure: bool,
) -> Option<StationRole> {
    if call_is_unsure || call.is_empty() || call == "?" {
        return None;
    }
    if is_station(&areas.run, read[0].as_deref(), call) {
        Some(StationRole::Cq)
    } else if is_station(&areas.caller, read[1].as_deref(), call) {
        Some(StationRole::Caller)
    } else {
        None
    }
}

/// The channel of the station of the area `run` whose newest phase is the closing (a supposition): the card names it on its line of the end.
/// `read` is what the card has read itself where it shows a callsign of the list ([`is_station`]).
pub fn ending_channel(rows: &[RadarRow], areas: &Areas, read: &[Option<String>; 2]) -> Option<u32> {
    let run = |call: &str| is_station(&areas.run, read[0].as_deref(), call);
    rows.iter()
        .find(|r| {
            r.call
                .as_ref()
                .is_some_and(|c| !c.uncertain && run(&c.text))
                && r.phase
                    .as_ref()
                    .is_some_and(|p| p.kind == PhaseKind::Closing)
        })
        .map(|r| r.channel)
}

/// One source of the certainty of a callsign: a row of the Radar whose callsign stands on an exchange
/// card (one of `cards`: the run station or the caller) is as sure as the card shows it, by the card's rule ([`field_state`]: sure unless the text has a
/// `?`), not by the tracker's (heard once, other readings). The other rows keep the tracker's rule. Call before the scoring, so that its caveat agrees.
pub fn card_certainty(rows: &mut [RadarRow], cards: &[&Areas]) {
    for r in rows {
        let Some(c) = r.call.as_mut() else { continue };
        let on_card = cards.iter().any(|a| {
            [&a.run, &a.caller]
                .iter()
                .any(|x| has_call(x) && x.call.as_deref() == Some(c.text.as_str()))
        });
        if on_card {
            c.uncertain = field_state(&c.text, 0) != FieldState::Sure;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(call: Option<&str>, report: Option<&str>) -> Area {
        Area {
            call: call.map(str::to_string),
            to: None,
            exchange: report.map(|r| ExchangeView {
                report: Some(r.to_string()),
                ..ExchangeView::default()
            }),
        }
    }

    fn row(channel: u32, text: &str, uncertain: bool) -> RadarRow {
        RadarRow {
            call: Some(crate::radar::RadarCall {
                text: text.into(),
                uncertain,
                in_book: true,
            }),
            first_call: false,
            mode: crate::radar::RadarMode::Cw,
            channel,
            freq_hz: 700.0,
            last_read_s: None,
            age_s: None,
            freshness: crate::radar::Freshness::Live,
            closed_for_s: None,
            wpm: None,
            last_wpm: None,
            baud: None,
            shift_hz: None,
            snr_db: None,
            doubt: None,
            tail: String::new(),
            phase: None,
            cq_count: 0,
            events: Vec::new(),
        }
    }

    #[test]
    fn the_steps_are_facts_of_the_areas_and_an_unknown_role_is_no_step() {
        let mut a = Areas::default();
        assert_eq!(qso_steps(&a), Steps::default());
        a.run = area(Some("DL1ABC"), None);
        assert_eq!(
            qso_steps(&a),
            Steps {
                cq: true,
                call: false,
                exchange: false
            }
        );
        a.caller = area(Some("?"), Some("5NN"));
        assert_eq!(
            qso_steps(&a),
            Steps {
                cq: true,
                call: false,
                exchange: true
            }
        );
        a.caller.call = Some("OK1ABC".into());
        assert_eq!(
            qso_steps(&a),
            Steps {
                cq: true,
                call: true,
                exchange: true
            }
        );
    }

    #[test]
    fn a_field_is_sure_unsure_or_missing() {
        assert_eq!(field_state("5NN", 0), FieldState::Sure);
        assert_eq!(field_state("5NN", 1), FieldState::Unsure);
        assert_eq!(field_state("D?1ABC", 0), FieldState::Unsure);
        assert_eq!(field_state("\u{2013}", 0), FieldState::Missing);
        assert_eq!(field_state("-", 2), FieldState::Missing);
        let shapes =
            [FieldState::Sure, FieldState::Unsure, FieldState::Missing].map(FieldState::glyph);
        assert!(shapes[0] != shapes[1] && shapes[1] != shapes[2] && shapes[0] != shapes[2]);
    }

    #[test]
    fn a_role_needs_a_sure_callsign_of_an_area() {
        let a = Areas {
            run: area(Some("DL1ABC"), None),
            caller: area(Some("?"), None),
        };
        let none = [None, None];
        assert_eq!(role_of(&a, &none, "DL1ABC", false), Some(StationRole::Cq));
        assert_eq!(
            role_of(&a, &none, "DL1ABC", true),
            None,
            "an unsure callsign has no role"
        );
        assert_eq!(role_of(&a, &none, "?", false), None);
        assert_eq!(role_of(&a, &none, "K1A", false), None);
        let b = Areas {
            run: area(Some("DL1ABC"), None),
            caller: area(Some("OK1ABC"), None),
        };
        assert_eq!(
            role_of(&b, &none, "OK1ABC", false),
            Some(StationRole::Caller)
        );
    }

    /// T67.20: the Radar and the labels keep the callsign that was read where the card shows one of the list; it is the same station.
    #[test]
    fn t6720_a_station_with_a_callsign_of_the_list_is_found_by_the_one_that_was_read_too() {
        let areas = Areas {
            run: area(Some("DL1ABC"), None),
            caller: area(Some("OK1ABC"), None),
        };
        let read = [Some("DK1AXC".to_string()), Some("OK1AEC".to_string())];
        let none = [None, None];
        for (call, role) in [
            ("DL1ABC", Some(StationRole::Cq)),
            ("DK1AXC", Some(StationRole::Cq)),
            ("OK1AEC", Some(StationRole::Caller)),
            ("SP9XYZ", None),
        ] {
            assert_eq!(role_of(&areas, &read, call, false), role, "{call}");
            assert_eq!(role_of(&areas, &read, call, true), None, "{call}");
        }
        assert_eq!(role_of(&areas, &none, "DK1AXC", false), None);
        assert!(!is_station(
            &area(Some("?"), None),
            Some("DK1AXC"),
            "DK1AXC"
        ));
        // the end of the contact: the run station by either callsign, a caller by none
        let ends = |call: &str, read: &[Option<String>; 2]| {
            let mut row = row(3, call, false);
            row.phase = Some(crate::radar::RadarPhase {
                kind: PhaseKind::Closing,
                source: crate::radar::PhaseSource::Words,
                t_end: 1.0,
                ongoing: false,
                quote: "TU".into(),
            });
            ending_channel(&[row], &areas, read)
        };
        assert_eq!(ends("DL1ABC", &read), Some(3));
        assert_eq!(ends("DK1AXC", &read), Some(3));
        assert_eq!(ends("DK1AXC", &none), None);
        assert_eq!(ends("OK1AEC", &read), None);
    }

    #[test]
    fn t6745_the_number_to_check_by_ear_was_read_once_and_is_no_checked_zone() {
        let zone = ExchangeFormat::RstZone;
        let serial = ExchangeFormat::RstSerial;
        let once = ExchangeView {
            field: Some("15".into()),
            ..ExchangeView::default()
        };
        assert!(check_by_ear(&once, &serial) && check_by_ear(&once, &zone));
        assert!(!check_by_ear(&ExchangeView::default(), &serial));
        let again = ExchangeView {
            field_again: true,
            ..once.clone()
        };
        assert!(!check_by_ear(&again, &serial));
        // the zone of a station whose callsign is known: checked with its country, unless it does not fit; a serial number is not
        let mut sender = ExchangeView {
            call_is_sender: true,
            ..once
        };
        assert!(!check_by_ear(&sender, &zone) && check_by_ear(&sender, &serial));
        sender.zone_note = Some(crate::exchtracker::ZoneNote {
            zone: 15,
            call: "DL1ABC".into(),
            allowed: vec![14],
        });
        assert!(check_by_ear(&sender, &zone));
    }

    #[test]
    fn a_complete_exchange_has_a_report_and_a_field() {
        let mut v = ExchangeView::default();
        assert!(!exchange_complete(&v));
        v.report = Some("5NN".into());
        assert!(!exchange_complete(&v));
        v.field = Some("14".into());
        assert!(exchange_complete(&v));
    }

    #[test]
    fn t6612_a_callsign_on_the_card_is_as_sure_as_the_card_shows_it() {
        let mut rows = vec![
            row(1, "DL1ABC", true),
            row(2, "OK1A?C", false),
            row(3, "SP9XYZ", true),
            row(4, "G4AAA", false),
        ];
        let card = Areas {
            run: Area {
                call: Some("DL1ABC".into()),
                ..Area::default()
            },
            caller: Area {
                call: Some("OK1A?C".into()),
                ..Area::default()
            },
        };
        let other = Areas {
            run: Area {
                call: Some("?".into()),
                ..Area::default()
            },
            ..Areas::default()
        };
        card_certainty(&mut rows, &[&card, &other]);
        let got: Vec<bool> = rows
            .iter()
            .map(|r| r.call.as_ref().is_some_and(|c| c.uncertain))
            .collect();
        // on the card: sure without `?`, unsure with one; off the card: the tracker's flag stays
        assert_eq!(got, [false, true, true, false]);
    }

    /// T67.20: the Radar has what was read, the card the callsign of the list; only a station whose two differ is named.
    #[test]
    fn t6720_the_card_names_its_callsign_for_the_station_of_the_radar() {
        let area = |c: &str| Area {
            call: Some(c.into()),
            ..Area::default()
        };
        let areas = Areas {
            run: area("DL1ABC"),
            caller: area("SP8ABC"),
        };
        let listed = listed_calls(&areas, &[Some("DL1A?D".into()), None]);
        assert_eq!(listed[1], None);
        let of = |call: &str| listed_instead(&listed, call).map(|l| l.shown.as_str());
        assert_eq!(of("DL1ABD"), Some("DL1ABC"));
        assert_eq!(of("DL1A?D"), Some("DL1ABC"));
        // what the card shows, another station, and one that it has read as it shows it
        for call in ["DL1ABC", "DL1ABDX", "OK1ABD", "SP8ABC"] {
            assert_eq!(of(call), None, "{call}");
        }
    }
}
