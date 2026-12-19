//! The state of the exchange card as the automaton of [`crate::qsofsm`] states it (T38.20 B1). The types are serializable so that
//! the program and the page can read the same structure (plan B, 2.7). Nothing here reads the audio or the old card: the
//! automaton builds a [`CardState`] from its own state; the old card ([`crate::qso::QsoBank`]) is unchanged until B6.

use crate::roles::Evidence;
use serde::{Deserialize, Serialize};

/// The operator's mode (plan B, 2.6): who runs the QSO the card follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The operator runs: his own callsign is the run station; every other station is a caller.
    Run,
    /// Search and pounce: the card follows the station that runs (its CQ, or the one the operator called).
    #[serde(rename = "snp")]
    SnP,
    /// The operator does not take part: the roles come from the text only, with the rule of strong evidence.
    #[default]
    Listen,
}

/// Where the QSO on the card stands (plan B, 2.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Nothing on the card.
    #[default]
    Empty,
    /// A CQ was heard and its station is not named yet.
    CqHeard,
    /// The station that runs is known.
    RunKnown,
    /// An exchange is on the card.
    InExchange,
    /// The QSO was closed (`TU`); its record stays on the card until the next QSO is transmitted.
    Closed,
}

/// Who an exchange belongs to: the station that runs, a caller, the operator, or nobody known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// The station that runs (its CQ, `TU <CALL>`, or the one the operator called in S&P).
    Run,
    /// A station that answers the one that runs.
    Caller,
    /// The operator himself.
    Own,
    /// Nothing is known of who it was.
    #[default]
    Unknown,
}

/// What a station's callsign on the card is known from (plan B, 2.5). The strong bases are [`Basis::is_strong`]; the others
/// give `?` with a reason. `Operator` and `Addressed` are new in B1: the operator sent the callsign himself (S&P, Run), or a
/// report is addressed to the operator's callsign in a running QSO (Run).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// Nothing names the station.
    #[default]
    None,
    /// `<to> DE <from>`: the text names the sender.
    Named,
    /// The callsign of a CQ station, heard within the window.
    RunCq,
    /// The run station named by `TU <CALL>` in two overs.
    RunTu,
    /// The operator sent the callsign himself (his call to a station, S&P or Run).
    Operator,
    /// The run station addressed this station (`<CALL> 5NN`) in the same QSO: its callsign is the caller's (strong, plan B 2.5).
    Addressed,
    /// The operator's mode (Run): the operator runs, a station that sent only its callsign or answered him is the caller (strong).
    Mode,
    /// The sender twice before the exchange (weak).
    Doubled,
    /// A caller answering the station that called him, heard at least twice (weak).
    Addressee,
    /// A caller answering the station that called him, heard once (weak).
    AddresseeOnce,
    /// The run station repeats its report after `AGN` or `?` (weak).
    RunAgn,
    /// The run station remembered from longer ago than the window (weak).
    RunStale,
}

impl Basis {
    /// True when the basis gives the callsign on the card (the strong bases, see the type's documentation).
    pub fn is_strong(self) -> bool {
        matches!(
            self,
            Basis::Named
                | Basis::RunCq
                | Basis::RunTu
                | Basis::Operator
                | Basis::Addressed
                | Basis::Mode
        )
    }

    /// The basis of a sender as the sender rule ([`crate::roles::Evidence`]) gives it.
    pub fn from_evidence(e: Evidence) -> Basis {
        match e {
            Evidence::None => Basis::None,
            Evidence::Named => Basis::Named,
            Evidence::Doubled => Basis::Doubled,
            Evidence::Addressee => Basis::Addressee,
            Evidence::AddresseeOnce => Basis::AddresseeOnce,
            Evidence::RunCq => Basis::RunCq,
            Evidence::RunTu => Basis::RunTu,
            Evidence::RunAgn => Basis::RunAgn,
            Evidence::RunStale => Basis::RunStale,
        }
    }
}

/// Why a callsign is not on the card (plan B, 2.5). `CallDamaged` is not produced yet (see the SPEC §18 subsection). `NeedsMode` is
/// produced by the automaton from round 1 of B3 (`Słucham`: a named sender with no known run station, and the echo of the run station
/// with its own callsign, round 2 CRB3-12).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// No callsign was heard for the area.
    NoCallHeard,
    /// The report was not attributed to a station (nobody named, no evidence).
    SenderNotNamed,
    /// The sender is known only weakly (`basis`): an inference from the order of the overs.
    WeakEvidence { basis: Basis },
    /// The run station was known long ago and not heard since.
    StaleRun,
    /// The callsign was heard damaged; `alts` are the other readings (not produced in B1).
    CallDamaged { alts: Vec<String> },
    /// The role cannot be told without the operator's mode (produced by the automaton in `Słucham`, T38.20 B3).
    NeedsMode,
}

/// What an area shows for its station.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AreaCall {
    /// The station is known: its callsign and the basis it is known from.
    Known { call: String, evidence: Basis },
    /// The area has a station that is not known (shown as `?`), with the reason.
    Unknown { reason: Reason },
    /// Nothing in the area.
    Empty,
}

/// One area of the card (the run station's or the caller's), with its newest exchange when there is one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AreaView {
    /// The station of the area.
    pub call: AreaCall,
    /// The callsign in front of the report, when the report is addressed to one.
    pub to: Option<String>,
    /// The report as received.
    pub report: Option<String>,
    /// The field as received (the serial number, the zone, the name...).
    pub field: Option<String>,
    /// How many times the shown field was heard.
    pub field_seen: u32,
    /// The other readings of the field, most heard first (at most two; the old card's `field_alts`).
    pub field_alts: Vec<String>,
    /// Who the exchange belongs to.
    pub who: Who,
    /// Stream time of the first word of the exchange (0 when there is none).
    pub t_start: f64,
    /// Stream time of the last word of the exchange (0 when there is none).
    pub t_last: f64,
}

impl AreaView {
    /// An empty area.
    pub fn empty() -> Self {
        AreaView {
            call: AreaCall::Empty,
            to: None,
            report: None,
            field: None,
            field_seen: 0,
            field_alts: Vec::new(),
            who: Who::Unknown,
            t_start: 0.0,
            t_last: 0.0,
        }
    }
}

/// The swap the operator made on the card (plan B, 2.7): whether the roles are swapped, and whether a swap does anything now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapView {
    /// The areas are shown in the swapped order.
    pub swapped: bool,
    /// A swap would change the card now (there is an exchange on it).
    pub swappable: bool,
}

/// One part of the one-line form of the card: a key of a text (the program and the page translate it) and its arguments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinePart {
    /// The text key, for example `card.run`.
    pub key: String,
    /// The arguments of the text, in order (callsigns, reports, fields).
    pub args: Vec<String>,
}

/// The whole card: what both windows of the program and the page draw from (plan B, 2.7).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CardState {
    /// The mode the card is in.
    pub mode: Mode,
    /// Where the QSO stands.
    pub phase: Phase,
    /// The number of the QSO the card shows (it rises at every QSO start).
    pub qso_id: u64,
    /// The run station's area (in the displayed order).
    pub run: AreaView,
    /// The caller's area (in the displayed order).
    pub caller: AreaView,
    /// The swap state.
    pub swap: SwapView,
    /// The card is pinned to the run station's exchange: after the QSO closed, the run station (strongly known) is the current exchange
    /// (round 4, the old card's `pinned`).
    pub pinned: bool,
    /// The finished exchanges still on the card, oldest first.
    pub previous: Vec<AreaView>,
    /// The one-line form of the card.
    pub line: Vec<LinePart>,
}

/// Builds the one-line form of the card from its areas (keys and arguments; the text is the program's and the page's).
pub fn line_of(mode: Mode, run: &AreaView, caller: &AreaView) -> Vec<LinePart> {
    let mut out = vec![LinePart {
        key: match mode {
            Mode::Run => "card.mode.run",
            Mode::SnP => "card.mode.snp",
            Mode::Listen => "card.mode.listen",
        }
        .to_string(),
        args: Vec::new(),
    }];
    for (key, a) in [("card.run", run), ("card.caller", caller)] {
        if let AreaCall::Empty = a.call {
            continue;
        }
        let mut args = vec![call_text(&a.call)];
        args.push(a.report.clone().unwrap_or_default());
        args.push(a.field.clone().unwrap_or_default());
        out.push(LinePart {
            key: key.to_string(),
            args,
        });
    }
    out
}

/// The callsign an area shows: the callsign, `?` when unknown, empty text when the area is empty.
pub fn call_text(c: &AreaCall) -> String {
    match c {
        AreaCall::Known { call, .. } => call.clone(),
        AreaCall::Unknown { .. } => "?".to_string(),
        AreaCall::Empty => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_run_and_operator_bases_are_strong() {
        assert!(Basis::Named.is_strong());
        assert!(Basis::RunCq.is_strong());
        assert!(Basis::RunTu.is_strong());
        assert!(Basis::Operator.is_strong());
        assert!(Basis::Addressed.is_strong());
        for weak in [
            Basis::None,
            Basis::Doubled,
            Basis::Addressee,
            Basis::AddresseeOnce,
            Basis::RunAgn,
            Basis::RunStale,
        ] {
            assert!(!weak.is_strong(), "{weak:?} must be weak");
        }
    }

    #[test]
    fn every_sender_evidence_has_a_basis() {
        assert_eq!(Basis::from_evidence(Evidence::RunStale), Basis::RunStale);
        assert_eq!(Basis::from_evidence(Evidence::Named), Basis::Named);
        assert_eq!(Basis::from_evidence(Evidence::None), Basis::None);
        // the strong evidence of the sender rule stays strong after the mapping
        for e in [Evidence::Named, Evidence::RunCq, Evidence::RunTu] {
            assert!(Basis::from_evidence(e).is_strong());
        }
    }

    #[test]
    fn an_unknown_area_shows_a_question_mark_and_an_empty_one_nothing() {
        let unknown = AreaCall::Unknown {
            reason: Reason::SenderNotNamed,
        };
        assert_eq!(call_text(&unknown), "?");
        assert_eq!(call_text(&AreaCall::Empty), "");
        let known = AreaCall::Known {
            call: "DL1ABC".into(),
            evidence: Basis::RunCq,
        };
        assert_eq!(call_text(&known), "DL1ABC");
    }

    #[test]
    fn the_line_skips_an_empty_area() {
        let run = AreaView::empty();
        let caller = AreaView {
            call: AreaCall::Known {
                call: "S52AB".into(),
                evidence: Basis::Named,
            },
            report: Some("5NN".into()),
            field: Some("15".into()),
            ..AreaView::empty()
        };
        let line = line_of(Mode::Listen, &run, &caller);
        let keys: Vec<&str> = line.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["card.mode.listen", "card.caller"]);
        assert_eq!(line[1].args, ["S52AB", "5NN", "15"]);
    }

    #[test]
    fn the_card_serializes_with_snake_case_tags() {
        let state = CardState {
            mode: Mode::SnP,
            phase: Phase::RunKnown,
            qso_id: 1,
            run: AreaView {
                call: AreaCall::Known {
                    call: "DL1ABC".into(),
                    evidence: Basis::RunCq,
                },
                ..AreaView::empty()
            },
            caller: AreaView::empty(),
            swap: SwapView::default(),
            pinned: false,
            previous: Vec::new(),
            line: Vec::new(),
        };
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(json["mode"], "snp");
        assert_eq!(json["phase"], "run_known");
        assert_eq!(json["run"]["call"]["state"], "known");
        assert_eq!(json["run"]["call"]["evidence"], "run_cq");
        assert_eq!(json["caller"]["call"]["state"], "empty");
    }
}
