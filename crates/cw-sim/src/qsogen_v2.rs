//! `qso-gen-v2-draft` (T38.20, krok B0a): the frequency sessions of `qso-gen-v1-draft` with the forms of the band, the truth of the
//! operator's mode (run, S&P, listen), the retunes (I4) and the swaps of the operator (X, I5), and situation (j) (the operator runs
//! with his own free CQ). v1 stays as it is: this module is the draft that the plan B asks for beside it.
//!
//! What changes against v1:
//! - a caller sends only his own callsign (`{c}`, `{c} {c}`), never the run station's before it;
//! - the run station closes with `TU {r} TEST`, `TU` or `TU {r}` (not `TU {c}`);
//! - `TEST {r}` as a CQ is rare (1 of 20 CQ forms of the contest sessions);
//! - a retune between two QSOs (20 % of the gaps, not in ragchew): the card forgets the stations (I4);
//! - the operator presses X in a pounce (situations (c) and (d): no CQ is heard, so the card can have the roles reversed), with a
//!   probability of 1/2 per QSO, after the run station's reply and before the caller's report; the run station's report after it
//!   is read with the swap (no second flip), and the roles stay swapped until the QSO ends (I5).
//!
//! The ragchew sessions keep the forms of v1 (they are the control of the card: 100 % right). A DRAFT, not a frozen set (see
//! `qsogen`): it tests the logic of the card.

use crate::qsogen::{
    mark_ambiguous, Exchange, OperatorMode, Qso, Role, Session, SessionEvent, Situation, Speaker,
    Transmission, FORMAT, TAIL_S,
};
use crate::textgen::gen_callsign;
use cw_core::morse;
use cw_core::rng::Rng;
use cw_core::token::{encode_lossy, SPACE};
use std::collections::BTreeSet;

/// The name of the generator in the results.
pub const GENERATOR: &str = "qso-gen-v2-draft";
/// The report of the contest sessions.
const ZONE_REPORT: &str = "5NN";
/// The report of the ragchew sessions.
const RST_REPORT: &str = "599";
/// Seconds between the QSOs of a session.
const QSO_GAP_S: (f64, f64) = (8.0, 14.0);
/// Seconds between the transmissions of a QSO.
const TX_GAP_S: (f64, f64) = (1.0, 2.0);
/// Seconds between the transmissions of a QSO in situation (i).
const PAUSE_GAP_S: (f64, f64) = (0.5, 3.0);
/// Probability of a retune before a QSO (not in ragchew).
const RETUNE_P: f64 = 0.2;
/// Probability of a swap in a QSO of a pounce (situations (c) and (d)).
const SWAP_P: f64 = 0.5;
/// Seconds after the end of the last transmission of a QSO at which a retune happens: after the QSO's reading at its end
/// (`TAIL_S`), before the next QSO (at least 8 s later).
const RETUNE_AFTER_S: f64 = TAIL_S + 1.0;
/// Seconds after the end of the run station's reply at which the operator presses X: before the caller's report is keyed.
const SWAP_AFTER_S: f64 = 0.2;

/// The kinds of the v2 sessions, in the order they cycle: the fifteen of v1 and situation (j).
pub const KINDS: [Situation; 16] = [
    Situation::RunBoth,
    Situation::RunRxOnly,
    Situation::Pounce,
    Situation::PounceNoCall,
    Situation::Pileup,
    Situation::AgnRepeat,
    Situation::Corrupted,
    Situation::Lost,
    Situation::Speed(14),
    Situation::Speed(18),
    Situation::Speed(22),
    Situation::Speed(28),
    Situation::Speed(35),
    Situation::Pauses,
    Situation::Ragchew,
    Situation::OwnFreeCq,
];

/// The kinds of the v2 sessions (the cycle of [`generate`]).
pub fn kinds() -> &'static [Situation] {
    &KINDS
}

/// The operator's mode in the truth of a kind: he runs in (b) and (j), he calls in the others, he listens in the pile-up (e), where
/// he is not in any QSO.
pub fn mode_of(situation: Situation) -> OperatorMode {
    match situation {
        Situation::RunRxOnly | Situation::OwnFreeCq => OperatorMode::Run,
        Situation::Pileup => OperatorMode::Listen,
        _ => OperatorMode::SnP,
    }
}

// The forms of v2 (weights as in v1; the changes are those of the module's note).
const CQ_CONTEST: &[(f64, &str)] = &[
    (9.0, "CQ TEST {r}"),
    (9.0, "CQ {r} TEST"),
    (1.0, "TEST {r}"),
];
const CQ_RAGCHEW: &[(f64, &str)] = &[(2.0, "CQ DX DE {r} K"), (1.0, "CQ CQ DE {r} {r} K")];
const CQ_PILEUP: &[(f64, &str)] = &[(3.0, "CQ UP {r}"), (1.0, "{r} UP"), (1.0, "CQ DX UP {r}")];
const CALL_CONTEST: &[(f64, &str)] = &[(3.0, "{c}"), (1.0, "{c} {c}")];
const CALL_RAGCHEW: &[(f64, &str)] = &[(1.0, "{r} DE {c} K")];
const CALL_PILEUP: &[(f64, &str)] = &[(2.0, "{c}"), (1.0, "{c} {c}")];
const REPLY_CONTEST: &[(f64, &str)] = &[
    (3.0, "{c} 5NN {zr}"),
    (1.0, "{c} DE {r} 5NN {zr}"),
    (1.0, "{c} 5NN {zr} {zr}"),
];
const REPLY_RAGCHEW: &[(f64, &str)] = &[(1.0, "{c} DE {r} GM OM UR RST 599 BK")];
const REPORT_CONTEST: &[(f64, &str)] = &[
    (3.0, "{r} 5NN {zc}"),
    (2.0, "R 5NN {zc}"),
    (2.0, "5NN {zc}"),
    (1.0, "R {r} 5NN {zc}"),
];
const REPORT_RAGCHEW: &[(f64, &str)] = &[(1.0, "{r} DE {c} GM TNX UR RST 599 BK")];
const CLOSE_CONTEST: &[(f64, &str)] = &[(2.0, "TU {r} TEST"), (1.0, "TU"), (1.0, "TU {r}")];
const CLOSE_RAGCHEW: &[(f64, &str)] = &[(1.0, "TNX QSO {c} 73 DE {r} SK")];

/// Fills a template: `{r}` the run station, `{c}` the caller, `{zr}` and `{zc}` their fields.
fn fill(template: &str, r: &str, c: &str, zr: &str, zc: &str) -> String {
    template
        .replace("{r}", r)
        .replace("{c}", c)
        .replace("{zr}", zr)
        .replace("{zc}", zc)
}

/// Generates session number `index` of the run with `seed` (`qso-gen-v2-draft`). The same `(seed, index)` gives the same session.
pub fn generate(seed: u64, index: usize) -> Session {
    let situation = KINDS[index % KINDS.len()];
    let mut rng = Rng::from_seed(seed).fork(index as u64);
    let mut b = Builder {
        rng: &mut rng,
        situation,
        wpm: situation.wpm(),
        hand: situation == Situation::Speed(14),
        now: 0.0,
        qso_gap: 1.0,
        used: BTreeSet::new(),
        txs: Vec::new(),
        exchanges: Vec::new(),
        qsos: Vec::new(),
        events: Vec::new(),
    };
    let operator = b.new_call();
    let own_call = match situation {
        Situation::Pileup | Situation::PounceNoCall => String::new(),
        _ => operator.clone(),
    };
    let dx = b.new_call();
    let n_qso = b.rng.int_range(6, 11) as usize;
    for q in 0..n_qso {
        b.qso_gap = if q == 0 {
            1.0
        } else {
            b.rng.range(QSO_GAP_S.0, QSO_GAP_S.1)
        };
        if q > 0 && situation != Situation::Ragchew && b.rng.bool(RETUNE_P) {
            // between two QSOs: after the reading at the end of the previous one (its last transmission ends at `now`)
            b.events.push(SessionEvent::Retune {
                at: b.now + RETUNE_AFTER_S,
            });
        }
        let setup = b.setup(&operator, &dx);
        b.qso(q, &setup);
    }
    let last_end = b.txs.iter().map(|t| t.t_end).fold(0.0, f64::max);
    let mut exchanges = b.exchanges;
    mark_ambiguous(&mut exchanges, &b.txs, situation);
    let mut events = b.events;
    events.sort_by(|a, c| event_at(a).total_cmp(&event_at(c)));
    Session {
        index,
        seed,
        situation,
        operator,
        own_call,
        format: FORMAT,
        transmissions: b.txs,
        exchanges,
        qsos: b.qsos,
        duration_s: last_end + TAIL_S,
        mode: Some(mode_of(situation)),
        events,
    }
}

/// The ideal time of an event.
fn event_at(e: &SessionEvent) -> f64 {
    match e {
        SessionEvent::Retune { at } | SessionEvent::Swap { at, .. } => *at,
    }
}

/// The parties of one QSO and how they are heard.
struct Setup {
    run: Speaker,
    run_heard: bool,
    caller: Speaker,
    caller_heard: bool,
    cq: bool,
    pileup: bool,
    agn: bool,
    no_call: bool,
    ragchew: bool,
    zone_run: String,
    zone_caller: String,
}

struct Builder<'a> {
    rng: &'a mut Rng,
    situation: Situation,
    wpm: f64,
    /// Hand keying: a speed and a gap jitter per transmission and per character.
    hand: bool,
    /// The ideal end of the last transmission (the start of the next one is later).
    now: f64,
    /// The gap before the first transmission of the next QSO.
    qso_gap: f64,
    used: BTreeSet<String>,
    txs: Vec<Transmission>,
    exchanges: Vec<Exchange>,
    qsos: Vec<Qso>,
    events: Vec<SessionEvent>,
}

impl Builder<'_> {
    /// A callsign no other station of the session has.
    fn new_call(&mut self) -> String {
        loop {
            let c = gen_callsign(self.rng);
            if self.used.insert(c.clone()) {
                return c;
            }
        }
    }

    /// A CQ zone, 1 to 40.
    fn zone(&mut self) -> String {
        self.rng.int_range(1, 41).to_string()
    }

    /// The parties of the next QSO for the situation (the same parties as v1; situation (j) has the operator running).
    fn setup(&mut self, operator: &str, dx: &str) -> Setup {
        let op = |role| Speaker {
            role,
            call: operator.to_string(),
        };
        let zone_run = self.zone();
        let zone_caller = self.zone();
        let other_run = self.new_call();
        let other_caller = self.new_call();
        let ragchew = self.situation == Situation::Ragchew;
        let base = |run: Speaker, caller: Speaker, run_heard: bool, caller_heard: bool| Setup {
            run,
            run_heard,
            caller,
            caller_heard,
            cq: true,
            pileup: false,
            agn: false,
            no_call: false,
            ragchew,
            zone_run: zone_run.clone(),
            zone_caller: zone_caller.clone(),
        };
        let run_stn = |call: String| Speaker {
            role: Role::Run,
            call,
        };
        let caller_stn = |call: String| Speaker {
            role: Role::Caller,
            call,
        };
        match self.situation {
            Situation::RunRxOnly => base(op(Role::Operator), caller_stn(other_caller), false, true),
            Situation::OwnFreeCq => base(op(Role::Operator), caller_stn(other_caller), true, true),
            Situation::Pileup => {
                let mut s = base(
                    run_stn(dx.to_string()),
                    caller_stn(other_caller),
                    true,
                    true,
                );
                s.pileup = true;
                s.caller_heard = self.rng.bool(0.6);
                s
            }
            Situation::Pounce | Situation::PounceNoCall => {
                let mut s = base(run_stn(other_run), op(Role::Operator), true, true);
                s.cq = false;
                s.no_call = self.situation == Situation::PounceNoCall;
                s
            }
            Situation::AgnRepeat => {
                let mut s = base(run_stn(other_run), op(Role::Operator), true, true);
                s.agn = true;
                s
            }
            _ => base(run_stn(other_run), op(Role::Operator), true, true),
        }
    }

    /// The gap before the next transmission: the gap between QSOs for the first one of a QSO, then the gap of a QSO.
    fn gap_for(&mut self, first: &mut bool) -> f64 {
        if *first {
            *first = false;
            self.qso_gap
        } else {
            self.tx_gap()
        }
    }

    /// The gap before the next transmission of a QSO (a pause in situation (i)).
    fn tx_gap(&mut self) -> f64 {
        let (a, b) = if self.situation == Situation::Pauses {
            PAUSE_GAP_S
        } else {
            TX_GAP_S
        };
        self.rng.range(a, b)
    }

    /// Possibly a letter of the callsign changed (corrupt) or lost (lost) on the air; `(keyed, damage)`.
    fn damage(&mut self, text: &str, call: &str) -> (String, Option<&'static str>) {
        let kind = match self.situation {
            Situation::Corrupted => "corrupt",
            Situation::Lost => "lost",
            _ => return (text.to_string(), None),
        };
        if call.is_empty() || !text.contains(call) || !self.rng.bool(0.3) {
            return (text.to_string(), None);
        }
        let letters: Vec<usize> = call
            .char_indices()
            .filter(|(_, ch)| ch.is_ascii_alphabetic())
            .map(|(i, _)| i)
            .collect();
        if letters.is_empty() {
            return (text.to_string(), None);
        }
        let at = letters[self.rng.int_range(0, letters.len() as i64) as usize];
        let original = call[at..].chars().next().unwrap_or('A');
        let damaged = if kind == "lost" {
            let mut s = call.to_string();
            s.remove(at);
            s
        } else {
            let mut new = (b'A' + self.rng.int_range(0, 26) as u8) as char;
            if new == original {
                new = if original == 'Z' {
                    'A'
                } else {
                    (original as u8 + 1) as char
                };
            }
            let mut s = call.to_string();
            s.replace_range(at..at + 1, &new.to_string());
            s
        };
        (text.replacen(call, &damaged, 1), Some(kind))
    }

    /// Keys `text` from `start`: the stamp of each character is its end; a word gap is seven dits; hand keying jitters the gaps.
    fn key(&mut self, text: &str, start: f64) -> Vec<(u8, f64)> {
        let wpm = if self.hand {
            self.wpm * self.rng.range(0.9, 1.1)
        } else {
            self.wpm
        };
        let dit = morse::dit_seconds(wpm);
        let mut stamps = Vec::new();
        let mut c = start;
        for tok in encode_lossy(text.trim_end()) {
            if tok == SPACE {
                c += 4.0 * dit;
                stamps.push((tok, c));
                continue;
            }
            let pattern = morse::pattern(tok).unwrap_or("");
            let units: usize = pattern
                .chars()
                .map(|e| if e == '-' { 3 } else { 1 })
                .sum::<usize>()
                + pattern.len().saturating_sub(1);
            c += units as f64 * dit;
            stamps.push((tok, c));
            let gap = if self.hand {
                3.0 * dit * self.rng.range(0.6, 1.5)
            } else {
                3.0 * dit
            };
            c += gap;
        }
        if let Some(&(_, last)) = stamps.last() {
            let end = last + 4.0 * dit;
            stamps.push((SPACE, end));
        }
        stamps
    }

    /// Adds one transmission; `exchange` is the report and the field of the sender when the transmission carries one.
    fn tx(
        &mut self,
        qso: usize,
        sender: &Speaker,
        text: String,
        heard: bool,
        gap: f64,
        exchange: Option<(&str, Option<String>)>,
    ) {
        let t_start = self.now + gap;
        let (keyed, damage) = self.damage(&text, &sender.call);
        let stamps = self.key(&keyed, t_start);
        let t_end = stamps.last().map_or(t_start, |s| s.1);
        let index = self.txs.len();
        let bare = !text.contains(&sender.call);
        self.txs.push(Transmission {
            qso: Some(qso),
            sender: sender.clone(),
            text,
            keyed,
            damage,
            heard,
            t_start,
            t_end,
            stamps,
        });
        self.now = t_end;
        if let Some((report, field)) = exchange {
            self.exchanges.push(Exchange {
                tx: index,
                qso,
                sender: sender.clone(),
                report: report.to_string(),
                field,
                bare,
                ambiguous_sender: false,
                ambiguous_role: false,
            });
        }
    }

    /// Whether the operator presses X in this session: only in a pounce (situations (c) and (d)), where the card has no CQ to read the
    /// roles from (the card can misread them, so the press is a correction).
    fn swap_wanted(&self) -> bool {
        matches!(self.situation, Situation::Pounce | Situation::PounceNoCall)
    }

    /// One QSO of the setup: the CQ calls, the pile-up callers, the caller's call, the run's reply, the reports (with AGN repeats in
    /// situation (f)), the operator's possible swap, and the closing.
    fn qso(&mut self, q: usize, s: &Setup) {
        let (r, c) = (s.run.call.clone(), s.caller.call.clone());
        let (zr, zc) = (s.zone_run.clone(), s.zone_caller.clone());
        let mut first = true;
        let (cq_forms, call_forms, reply_forms, report_forms, close_forms, report, zone_r, zone_c) =
            if s.ragchew {
                (
                    CQ_RAGCHEW,
                    CALL_RAGCHEW,
                    REPLY_RAGCHEW,
                    REPORT_RAGCHEW,
                    CLOSE_RAGCHEW,
                    RST_REPORT,
                    None,
                    None,
                )
            } else if s.pileup {
                (
                    CQ_PILEUP,
                    CALL_PILEUP,
                    REPLY_CONTEST,
                    REPORT_CONTEST,
                    CLOSE_CONTEST,
                    ZONE_REPORT,
                    Some(zr.clone()),
                    Some(zc.clone()),
                )
            } else {
                (
                    CQ_CONTEST,
                    CALL_CONTEST,
                    REPLY_CONTEST,
                    REPORT_CONTEST,
                    CLOSE_CONTEST,
                    ZONE_REPORT,
                    Some(zr.clone()),
                    Some(zc.clone()),
                )
            };
        if s.cq {
            let n = if s.pileup {
                1 + self.rng.int_range(0, 3)
            } else {
                1 + i64::from(self.rng.bool(0.3))
            };
            for _ in 0..n {
                let text = fill(self.rng.pick_weighted(cq_forms), &r, &c, "", "");
                let g = self.gap_for(&mut first);
                self.tx(q, &s.run, text, s.run_heard, g, None);
            }
        }
        if s.pileup {
            // other callers before the one the DX answers: heard or not
            let others = self.rng.int_range(1, 4);
            for _ in 0..others {
                let x = self.new_call();
                let speaker = Speaker {
                    role: Role::Caller,
                    call: x.clone(),
                };
                let heard = self.rng.bool(0.6);
                let g = self.gap_for(&mut first);
                self.tx(q, &speaker, x, heard, g, None);
            }
        }
        // the caller's call: his own callsign only
        let call_text = fill(self.rng.pick_weighted(call_forms), &r, &c, "", "");
        let g = self.gap_for(&mut first);
        self.tx(q, &s.caller, call_text, s.caller_heard, g, None);
        // the run's reply, with the report and the field of the run station
        let reply = fill(self.rng.pick_weighted(reply_forms), &r, &c, &zr, &zc);
        let g = self.gap_for(&mut first);
        let run_field = zone_r.clone();
        self.tx(
            q,
            &s.run,
            reply,
            s.run_heard,
            g,
            Some((report, run_field.clone())),
        );
        // the operator presses X in a pounce, after the reply and before the caller's report (see the module note)
        let swapped = self.swap_wanted() && self.rng.bool(SWAP_P);
        if swapped {
            self.events.push(SessionEvent::Swap {
                at: self.now + SWAP_AFTER_S,
                qso: q,
            });
        }
        if s.agn && self.rng.bool(0.5) {
            // the caller asks again; the run repeats its report, sometimes without its callsign (the report alone)
            let g = self.gap_for(&mut first);
            self.tx(q, &s.caller, "AGN".to_string(), s.caller_heard, g, None);
            let text = if self.rng.bool(0.5) {
                format!("5NN {zr}")
            } else {
                format!("{c} 5NN {zr}")
            };
            let g = self.tx_gap();
            self.tx(
                q,
                &s.run,
                text,
                s.run_heard,
                g,
                Some((report, run_field.clone())),
            );
        }
        // the caller's report, with its field
        let report_text = fill(self.rng.pick_weighted(report_forms), &r, &c, &zr, &zc);
        let g = self.tx_gap();
        self.tx(
            q,
            &s.caller,
            report_text,
            s.caller_heard,
            g,
            Some((report, zone_c.clone())),
        );
        if swapped {
            // the run station gives its report again with its callsign: an exchange after the press, read with the swap
            let text = fill("{r} 5NN {zr}", &r, &c, &zr, &zc);
            let g = self.tx_gap();
            self.tx(
                q,
                &s.run,
                text,
                s.run_heard,
                g,
                Some((report, run_field.clone())),
            );
        }
        if s.agn && self.rng.bool(0.4) {
            let g = self.tx_gap();
            self.tx(q, &s.run, "AGN".to_string(), s.run_heard, g, None);
            let text = if self.rng.bool(0.5) {
                format!("5NN {zc}")
            } else {
                format!("{r} 5NN {zc}")
            };
            let g = self.tx_gap();
            self.tx(
                q,
                &s.caller,
                text,
                s.caller_heard,
                g,
                Some((report, zone_c.clone())),
            );
        }
        let close = fill(self.rng.pick_weighted(close_forms), &r, &c, "", "");
        let g = self.tx_gap();
        self.tx(q, &s.run, close, s.run_heard, g, None);
        let last_end = self.txs.last().map_or(self.now, |t| t.t_end);
        self.qsos.push(Qso {
            index: q,
            run_station: r,
            caller: c,
            run_field,
            caller_field: zone_c,
            report: report.to_string(),
            last_end,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn sessions(seed: u64, n: usize) -> Vec<Session> {
        (0..n).map(|i| generate(seed, i)).collect()
    }

    #[test]
    fn the_same_seed_gives_the_same_sessions() {
        assert_eq!(sessions(7, 32), sessions(7, 32));
        assert_ne!(
            sessions(8, 32),
            sessions(7, 32),
            "another seed, other sessions"
        );
    }

    #[test]
    fn the_kinds_are_sixteen_and_the_operator_mode_follows_them() {
        assert_eq!(KINDS.len(), 16);
        assert_eq!(KINDS[15], Situation::OwnFreeCq);
        assert_eq!(KINDS[15].name(), "j-own-free-cq");
        assert_eq!(mode_of(Situation::RunRxOnly), OperatorMode::Run);
        assert_eq!(mode_of(Situation::OwnFreeCq), OperatorMode::Run);
        assert_eq!(mode_of(Situation::Pileup), OperatorMode::Listen);
        assert_eq!(mode_of(Situation::Pounce), OperatorMode::SnP);
        for s in sessions(3, 16) {
            assert_eq!(s.mode, Some(mode_of(s.situation)));
        }
    }

    #[test]
    fn every_exchange_is_in_the_text_it_belongs_to() {
        for s in sessions(3, 64) {
            for e in &s.exchanges {
                let t = &s.transmissions[e.tx];
                let words: Vec<&str> = t.text.split_whitespace().collect();
                assert!(words.contains(&e.report.as_str()), "report in {:?}", t.text);
                if let Some(f) = &e.field {
                    assert!(words.contains(&f.as_str()), "field {f} in {:?}", t.text);
                }
                assert_eq!(t.text.contains(&e.sender.call), !e.bare);
                assert_eq!(t.sender, e.sender);
            }
        }
    }

    #[test]
    fn the_keying_is_in_order_and_has_a_stamp_per_character() {
        for s in sessions(5, 48) {
            let mut last = 0.0;
            for t in &s.transmissions {
                assert!(
                    t.t_start >= last,
                    "a transmission starts after the previous one"
                );
                let tokens = encode(&t.keyed).unwrap_or_default();
                assert_eq!(t.stamps.len(), tokens.len() + 1, "{:?}", t.keyed);
                assert_eq!(t.stamps.last().map(|s| s.0), Some(SPACE));
                last = t.t_end;
            }
        }
    }

    #[test]
    fn a_caller_sends_only_his_own_callsign_when_he_gives_his_call() {
        // the first transmission of a caller in a QSO that is not a report, an AGN or a ragchew: his callsign and nothing else
        for s in sessions(11, 64) {
            if matches!(s.situation, Situation::Ragchew) {
                continue;
            }
            for q in &s.qsos {
                let first_call = s.transmissions.iter().find(|t| {
                    t.qso == Some(q.index)
                        && t.sender.role == Role::Caller
                        && t.sender.call == q.caller
                });
                if let Some(t) = first_call {
                    assert!(
                        t.text == q.caller || t.text == format!("{0} {0}", q.caller),
                        "{:?} is the caller's own call",
                        t.text
                    );
                }
            }
        }
    }

    #[test]
    fn the_run_closes_with_one_of_the_band_forms_and_test_as_a_cq_is_rare() {
        let all = sessions(13, 160);
        let mut cq_forms = 0usize;
        let mut test_only = 0usize;
        for s in all
            .iter()
            .filter(|s| !matches!(s.situation, Situation::Ragchew))
        {
            for q in &s.qsos {
                // the run station's last transmission of the QSO (the operator's own in (b) and (j): his role is `Operator`)
                let close = s
                    .transmissions
                    .iter()
                    .rev()
                    .find(|t| t.qso == Some(q.index) && t.sender.call == q.run_station)
                    .expect("the run closes every QSO");
                let r = &q.run_station;
                assert!(
                    [format!("TU {r} TEST"), "TU".to_string(), format!("TU {r}"),]
                        .contains(&close.text),
                    "the close {:?}",
                    close.text
                );
            }
            for t in &s.transmissions {
                if t.text.starts_with("CQ ") || t.text.starts_with("TEST ") {
                    cq_forms += 1;
                    if t.text.starts_with("TEST ") {
                        test_only += 1;
                    }
                }
            }
        }
        assert!(test_only > 0, "TEST {{r}} occurs");
        assert!(
            test_only * 10 < cq_forms,
            "TEST {{r}} is rare: {test_only} of {cq_forms}"
        );
    }

    #[test]
    fn the_events_are_placed_inside_the_session_and_both_kinds_occur() {
        let all = sessions(17, 160);
        let mut retunes = 0;
        let mut swaps = 0;
        for s in &all {
            let mut last = f64::NEG_INFINITY;
            for e in &s.events {
                assert!(event_at(e) >= last, "events in time order");
                last = event_at(e);
                match *e {
                    SessionEvent::Retune { at } => {
                        retunes += 1;
                        assert!(
                            s.qsos
                                .iter()
                                .any(|q| (at - (q.last_end + RETUNE_AFTER_S)).abs() < 1e-9),
                            "a retune follows the end of a QSO"
                        );
                        assert!(s.situation != Situation::Ragchew);
                    }
                    SessionEvent::Swap { at, qso } => {
                        swaps += 1;
                        let q = &s.qsos[qso];
                        let first = s
                            .transmissions
                            .iter()
                            .find(|t| t.qso == Some(qso))
                            .map_or(0.0, |t| t.t_start);
                        assert!(at > first && at <= q.last_end, "a swap inside its QSO");
                        assert!(matches!(
                            s.situation,
                            Situation::Pounce | Situation::PounceNoCall
                        ));
                        // an exchange follows the press in its QSO: it is read with the swap, not flipped again
                        assert!(
                            s.exchanges
                                .iter()
                                .any(|x| { x.qso == qso && s.transmissions[x.tx].t_start > at }),
                            "an exchange after the press"
                        );
                    }
                }
            }
        }
        assert!(retunes > 0 && swaps > 0, "retunes {retunes}, swaps {swaps}");
        assert!(all
            .iter()
            .filter(|s| s.situation == Situation::Ragchew)
            .all(|s| s.events.is_empty()));
        assert!(all
            .iter()
            .filter(|s| s.situation == Situation::Pileup)
            .all(|s| s
                .events
                .iter()
                .all(|e| matches!(e, SessionEvent::Retune { .. }))));
    }

    #[test]
    fn the_ceiling_is_only_where_the_heard_words_cannot_tell_the_sender_or_the_role() {
        let all = sessions(19, 320);
        let (mut sender_n, mut role_n) = (0, 0);
        for s in &all {
            for e in &s.exchanges {
                let tx = &s.transmissions[e.tx];
                let named = tx.keyed.split_whitespace().any(|w| w == e.sender.call);
                match s.situation {
                    // (b): the operator runs unheard; every caller's exchange is on the ceiling
                    Situation::RunRxOnly => {
                        assert_eq!(e.ambiguous_sender, e.sender.role == Role::Caller);
                        assert!(!e.ambiguous_role);
                    }
                    // (c) and (d): the run station's exchange is on the ceiling, by sender when it does not name it and by role
                    // when it does (no CQ is heard)
                    Situation::Pounce | Situation::PounceNoCall => {
                        let run = e.sender.role == Role::Run;
                        assert_eq!(e.ambiguous_sender, run && !named);
                        assert_eq!(e.ambiguous_role, run && named);
                        sender_n += usize::from(e.ambiguous_sender);
                        role_n += usize::from(e.ambiguous_role);
                    }
                    // every other kind has a heard CQ or the caller's call before its report: decidable
                    _ => assert!(!e.ambiguous(), "{:?}: {:?}", s.situation, tx.text),
                }
            }
        }
        assert!(
            sender_n > 0 && role_n > 0,
            "sender {sender_n}, role {role_n}"
        );
    }

    #[test]
    fn a_bare_report_after_a_repeat_and_an_addressed_report_are_decidable() {
        // the repeat after AGN and the bare report of the caller are not on the ceiling (the pair is established)
        for s in sessions(29, 320)
            .iter()
            .filter(|s| s.situation == Situation::AgnRepeat)
        {
            for e in s.exchanges.iter().filter(|e| e.bare) {
                assert!(
                    !e.ambiguous(),
                    "bare report of {:?}",
                    s.transmissions[e.tx].text
                );
            }
        }
    }

    #[test]
    fn the_own_free_cq_has_the_operator_running_and_heard() {
        for s in sessions(23, 32)
            .iter()
            .filter(|s| s.situation == Situation::OwnFreeCq)
        {
            assert!(s
                .transmissions
                .iter()
                .any(|t| t.sender.role == Role::Operator && t.heard));
            // his own CQ: the operator's callsign is in the first transmission of the session
            assert!(s.transmissions[0].text.contains(&s.operator));
            assert_eq!(s.transmissions[0].sender.role, Role::Operator);
        }
    }
}
