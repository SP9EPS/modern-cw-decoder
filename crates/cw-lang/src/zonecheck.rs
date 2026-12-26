//! Zone ↔ callsign consistency (T10.4): a warning when the CQ zone in a contest exchange is not a
//! zone of the sender's country. It never changes the text. Who sent the zone follows the QSO
//! pattern:
//! (the rule itself lives in [`crate::sender`], shared with the exchange card)
//! - `<CALL> 5NN ZZ` with CALL not the channel's CQ station: the CQ station sends, ZZ is its zone,
//!   CALL becomes the called station;
//! - `TU 5NN ZZ`, `R 5NN ZZ`, `5NN ZZ`, or `<CQ station> 5NN ZZ` in the next transmission: the called station sends, ZZ is its
//!   zone. In the same transmission ZZ tells which of the two sends.
//!
//! No callsign to attribute, a callsign with `/`, or one not in the country file: no warning.

use crate::cty::CtyTable;
use crate::exchange::{cut_number, is_report};
use crate::sender::SenderRule;
pub use crate::sender::{ADDRESSEE_MEMORY_S, CQ_CALL_MEMORY_S};
use std::sync::Arc;

/// A zone that does not fit the sender's country.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneWarning {
    /// Index of the zone word in the transmission's text (words split at spaces).
    pub word: usize,
    /// The callsign the zone was attributed to.
    pub call: String,
    /// The zone as sent (1-40).
    pub zone: u8,
    /// The zones of that callsign's country.
    pub allowed: Vec<u8>,
}

/// Follows the transmissions of one channel and checks every zone it can attribute. Who sent a zone is
/// decided by [`SenderRule`], the rule the exchange card uses too.
pub struct ZoneChecker {
    table: Arc<CtyTable>,
    rule: SenderRule,
}

fn zone_word(w: &str) -> Option<u8> {
    (w.len() <= 2)
        .then(|| cut_number(w))
        .flatten()
        .filter(|z| (1..=40).contains(z))
        .and_then(|z| u8::try_from(z).ok())
}

impl ZoneChecker {
    /// A checker for one channel.
    pub fn new(table: Arc<CtyTable>) -> Self {
        let mut rule = SenderRule::new();
        rule.set_zones(Some(Arc::clone(&table)));
        ZoneChecker { table, rule }
    }

    /// Forgets the CQ station and the sender named before (Clear, a retune, a new file): the next zone check names
    /// nobody until a new CQ (short round after loop 8, the engine's own checker too).
    pub fn forget_station(&mut self) {
        self.rule.reset();
    }

    /// Checks one finished transmission (its revised text) at stream time `t_s`; returns the
    /// warnings and updates who is who on the channel.
    pub fn check(&mut self, text: &str, t_s: f64) -> Vec<ZoneWarning> {
        let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
        let mut out = Vec::new();
        self.rule.new_over();
        for (i, w) in words.iter().enumerate() {
            if w.starts_with('<') && w.ends_with('>') {
                self.rule.prosign();
                continue;
            }
            let report = is_report(w);
            // the zone of a report is the word after it
            let word = if report { words.get(i + 1) } else { Some(w) };
            let zone = word.and_then(|z| Some((*z, zone_word(z)?)));
            let number = zone.map(|(z, _)| z);
            let Some(att) = self.rule.feed_with(w, t_s, t_s, report, number) else {
                continue;
            };
            let Some((_, zone)) = zone else {
                continue;
            };
            let Some(call) = att.sender else {
                continue;
            };
            if let Some(allowed) = self.table.allowed_zones(&call) {
                if !allowed.contains(&zone) {
                    out.push(ZoneWarning {
                        word: i + 1,
                        call,
                        zone,
                        allowed: allowed.to_vec(),
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: &str = "Poland: 15: 28: EU: 52.28: -18.67: -1.0: SP:\n    SP,SQ;\nFed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nUnited States: 05: 08: NA: 37.6: 91.8: 5.0: K:\n    K,W,N,=W6XX(3),W6Q(4);\n";

    #[test]
    fn forgetting_the_station_names_nobody_until_a_new_cq() {
        // L8-a15: Clear forgets the CQ station of the engine's own checker too
        let mut z = checker();
        assert!(z.check("CQ TEST SP9ABC", 0.0).is_empty());
        assert_eq!(z.check("DL1XYZ 5NN 14", 3.0).len(), 1, "SP9ABC sends 14");
        z.forget_station();
        assert!(z.check("DL1XYZ 5NN 14", 10.0).is_empty(), "no CQ station");
    }

    fn checker() -> ZoneChecker {
        ZoneChecker::new(Arc::new(CtyTable::parse(MINI).unwrap()))
    }

    #[test]
    fn the_cq_station_and_the_caller_get_their_own_zones() {
        let mut c = checker();
        assert!(c.check("CQ TEST SP9ABC SP9ABC TEST", 0.0).is_empty());
        assert!(c.check("DL1XYZ", 2.0).is_empty());
        // SP9ABC (zone 15) answers DL1XYZ: 15 is right
        assert!(c.check("DL1XYZ 5NN 15", 4.0).is_empty());
        // DL1XYZ (zone 14) answers: 14 is right
        assert!(c.check("TU 5NN 14", 6.0).is_empty());
        // next QSO, with the zones swapped: both flagged, each for the right callsign
        assert!(c.check("DK2AB", 10.0).is_empty());
        let w = c.check("DK2AB 5NN 14", 12.0);
        assert_eq!(w.len(), 1);
        assert_eq!(
            (w[0].word, w[0].call.as_str(), w[0].zone),
            (2, "SP9ABC", 14)
        );
        assert_eq!(w[0].allowed, vec![15]);
        let w = c.check("R 5NN 15", 14.0);
        assert_eq!((w[0].call.as_str(), w[0].zone), ("DK2AB", 15));
    }

    #[test]
    fn the_other_stations_bare_report_is_not_put_on_the_de_sender() {
        // L7-3: `SP9ABC DE DL1XYZ 5NN 14`, then SP9ABC answers `5NN 15` or `5NN 15 TU` in the next transmission
        for answer in ["5NN 15", "5NN 15 TU"] {
            let mut c = checker();
            assert!(c.check("SP9ABC DE DL1XYZ 5NN 14", 0.0).is_empty());
            assert!(c.check(answer, 8.0).is_empty(), "{answer}");
        }
        // a wrong zone of the DE sender in its own transmission is still found
        let mut c = checker();
        assert_eq!(c.check("SP9ABC DE DL1XYZ 5NN 15", 0.0).len(), 1);
    }

    #[test]
    fn caller_forms_and_cut_numbers() {
        let mut c = checker();
        c.check("CQ TEST SP9ABC", 0.0);
        c.check("W1AW 5NN 15", 3.0);
        // the caller repeats the CQ station's call before the report: still the caller's zone
        assert!(c.check("SP9ABC 5NN 5", 5.0).is_empty(), "W1AW zone 5");
        c.check("W6QAB 5NN 15", 20.0);
        assert!(
            c.check("5NN T4", 22.0).is_empty(),
            "W6Q.. is zone 4; T4 = 04"
        );
        c.check("W6QAB 5NN 15", 30.0);
        assert_eq!(c.check("5NN 14", 32.0).len(), 1, "14 is not a US zone");
    }

    #[test]
    fn nothing_to_attribute_means_no_warning() {
        let mut c = checker();
        // no CQ call known: the CQ station's zone cannot be checked ...
        assert!(c.check("DL1XYZ 5NN 33", 0.0).is_empty());
        // ... but the addressee is known: DL1XYZ sending 33 (Germany is zone 14) is flagged
        let w = c.check("TU 5NN 33", 1.0);
        assert_eq!((w.len(), w[0].call.as_str()), (1, "DL1XYZ"));
        let mut c = checker();
        c.check("CQ TEST SP9ABC", 0.0);
        c.check("DL1XYZ 5NN 15", 1.0);
        assert!(c.check("TU 5NN 14", 2.0).is_empty());
        assert!(
            c.check("TU 5NN 33", 3.0).is_empty(),
            "no addressee any more"
        );
        // too old
        c.check("DL1XYZ 5NN 15", 10.0);
        assert!(c
            .check("TU 5NN 33", 10.0 + ADDRESSEE_MEMORY_S + 1.0)
            .is_empty());
        assert!(c
            .check("DK1AB 5NN 33", 10.0 + CQ_CALL_MEMORY_S + 1.0)
            .is_empty());
        // callsigns with / and unknown countries
        let mut c = checker();
        c.check("CQ TEST SP9ABC", 0.0);
        c.check("DL1XYZ/P 5NN 15", 1.0);
        assert!(c.check("TU 5NN 33", 2.0).is_empty());
        c.check("JA1ABC 5NN 15", 3.0);
        assert!(c.check("TU 5NN 33", 4.0).is_empty(), "JA not in the file");
        // not a zone word
        c.check("DL1XYZ 5NN 15", 5.0);
        assert!(c.check("TU 5NN 41", 6.0).is_empty());
    }

    #[test]
    fn a_caller_who_corrects_his_callsign_is_not_taken_for_the_cq_station() {
        // L8-d2: the runner busts the call, the caller sends his own callsign twice and his zone (SP is 15)
        let mut c = checker();
        assert!(c.check("CQ TEST DL1XYZ TEST", 0.0).is_empty());
        assert!(c.check("SP9ABD 5NN 14", 4.0).is_empty(), "DL1XYZ sends 14");
        assert!(c.check("SP9ABC SP9ABC 5NN 15", 8.0).is_empty());
        // a caller with a wrong zone is still found
        assert_eq!(c.check("SP9ABC SP9ABC 5NN 14", 12.0).len(), 1);
    }

    #[test]
    fn both_reports_of_one_transmission_are_checked_each_against_its_own_station() {
        // T67.18: SP9ABC (zone 15) runs and DL1XYZ (zone 14) calls it on the same tone
        let mut c = checker();
        assert!(c.check("CQ TEST SP9ABC", 0.0).is_empty());
        let mut warned = |text: &str, t_s: f64| -> Vec<(usize, String, u8)> {
            let all = c.check(text, t_s).into_iter();
            all.map(|w| (w.word, w.call, w.zone)).collect()
        };
        assert!(warned("DL1XYZ DL1XYZ 5NN 15 5NN 14 TU", 4.0).is_empty());
        assert!(warned("DL1XYZ 5NN 15 DL1XYZ 5NN 14 TU", 8.0).is_empty());
        // the CQ station sends its zone again
        assert!(warned("DL1XYZ 5NN 15 5NN 15", 12.0).is_empty());
        assert!(warned("TU 5NN 14", 16.0).is_empty());
        // a wrong zone of either is found
        let text = "DL1XYZ DL1XYZ 5NN 16 5NN 17 TU";
        let want = [(3, "SP9ABC".to_string(), 16), (5, "DL1XYZ".to_string(), 17)];
        assert_eq!(warned(text, 60.0), want);
        // the zone of a report that ended the transmission before
        assert!(warned("DL1XYZ 5NN", 100.0).is_empty());
        assert!(warned("15 5NN 14 5NN 15", 104.0).is_empty());
        // the report of the CQ station was not read: the zone is that of the caller's country
        let mut c = checker();
        assert!(c.check("CQ TEST SP9ABC", 0.0).is_empty());
        assert!(c.check("DL1XYZ DL1XYZ 5NN 14", 4.0).is_empty());
    }

    #[test]
    fn a_cq_without_a_callsign_in_the_same_transmission_names_nobody() {
        // L8-a4
        let mut c = checker();
        assert!(c.check("CQ TEST", 0.0).is_empty());
        assert!(c.check("SP9ABC", 3.0).is_empty());
        assert!(
            c.check("SP9ABC 5NN 14", 5.0).is_empty(),
            "no CQ station: nothing to check"
        );
    }

    #[test]
    fn the_sender_named_by_de_is_the_one_the_zone_is_checked_against() {
        // `W1AW DE DL1XYZ 599 15`: DL1XYZ (Germany, zone 14) sent the 15, whoever called CQ before
        let mut c = checker();
        c.check("CQ TEST SP9ABC", 0.0);
        let w = c.check("SP9ABC DE DL1XYZ 5NN 15", 20.0);
        assert_eq!((w.len(), w[0].call.as_str(), w[0].zone), (1, "DL1XYZ", 15));
    }

    #[test]
    fn the_end_of_a_qso_with_de_does_not_flag_the_next_qso() {
        // L6-3: DL1ABC (zone 14) runs; `TU DE DL1ABC` ends a QSO, then OK-style SP1AA (zone 15) answers
        let mut c = checker();
        assert!(c.check("CQ TEST DL1ABC", 0.0).is_empty());
        assert!(c.check("TU DE DL1ABC", 5.0).is_empty());
        assert!(c.check("SP1AA", 7.0).is_empty());
        assert!(
            c.check("SP1AA 5NN 14", 9.0).is_empty(),
            "DL1ABC sends 14: right"
        );
        assert!(
            c.check("TU 5NN 15", 12.0).is_empty(),
            "SP1AA sends 15: right, not flagged as DL1ABC's"
        );
        // the second case: the exchange of the earlier QSO ends and the next caller's zone is checked against itself
        let mut c = checker();
        assert_eq!(c.check("SP9ABC DE DL1XYZ 5NN 14", 0.0).len(), 0);
        c.check("SP9ABC", 10.0);
        assert!(
            c.check("SP9ABC 5NN 15", 12.0).is_empty(),
            "no CQ station known: nothing to attribute"
        );
    }
}
