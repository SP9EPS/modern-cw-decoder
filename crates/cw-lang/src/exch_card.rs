//! What the exchange card of M66 (T66.6) derives from the two fixed areas, shared by the program and the page (`web/exchcard.js` is the twin): the steps
//! of the QSO (facts), the state of a field, whether a previous exchange is complete, the role of a station for the label on the waterfall, and the
//! station whose end is supposed. Pure: nothing here guesses a role; an unknown role (`?`) or an unsure callsign has no role.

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

/// The role of the station with this callsign: only for a callsign that is sure and is the callsign of one of the areas (an area with `?` has no role).
pub fn role_of(areas: &Areas, call: &str, call_is_unsure: bool) -> Option<StationRole> {
    if call_is_unsure || call.is_empty() || call == "?" {
        return None;
    }
    if areas.run.call.as_deref() == Some(call) {
        Some(StationRole::Cq)
    } else if areas.caller.call.as_deref() == Some(call) {
        Some(StationRole::Caller)
    } else {
        None
    }
}

/// The channel of the station of the area `run` whose newest phase is the closing (a supposition): the card names it on its line of the end.
pub fn ending_channel(rows: &[RadarRow], areas: &Areas) -> Option<u32> {
    let call = areas.run.call.as_deref().filter(|c| *c != "?")?;
    rows.iter()
        .find(|r| {
            r.call
                .as_ref()
                .is_some_and(|c| !c.uncertain && c.text == call)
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
        assert_eq!(role_of(&a, "DL1ABC", false), Some(StationRole::Cq));
        assert_eq!(
            role_of(&a, "DL1ABC", true),
            None,
            "an unsure callsign has no role"
        );
        assert_eq!(role_of(&a, "?", false), None);
        assert_eq!(role_of(&a, "K1A", false), None);
        let b = Areas {
            run: area(Some("DL1ABC"), None),
            caller: area(Some("OK1ABC"), None),
        };
        assert_eq!(role_of(&b, "OK1ABC", false), Some(StationRole::Caller));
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
        use crate::radar::RadarCall;
        let row = |channel: u32, text: &str, uncertain: bool| RadarRow {
            call: Some(RadarCall {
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
            baud: None,
            shift_hz: None,
            snr_db: None,
            doubt: None,
            tail: String::new(),
            phase: None,
            cq_count: 0,
            events: Vec::new(),
        };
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
}
