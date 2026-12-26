//! The roles of the stations in a QSO and the evidence for them (R4-A3): who runs (the CQ station), who calls, who is the
//! operator himself, who is not known. The sender rule ([`crate::sender`]) says which station sent an exchange and, with
//! that, by what [`Evidence`] it knows it; the card shows a callsign only when it has some, shows `?` when it has none, and
//! marks a wrong zone with a warning only on strong evidence (decision 2026-11-30, review rebuild: "not sure → `?`
//! and no warning").
//!
//! [`RunStation`] is the memory of the station that runs: the callsign after `CQ`, or the callsign that follows `TU` in at
//! least two separate overs when no `CQ` was heard.

use crate::sender::{
    is_operator_call, same_station, CQ_CALL_MEMORY_S, CQ_LOOK_S, EXCHANGE_WINDOW_S, RUN_KEEP_GAP_S,
};

/// What a station does in the QSO the card follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Role {
    /// The station that runs: the one that sent `CQ` (or `TU <CALL>` over and over) and answers the callers.
    Run,
    /// A station that answers the one that runs.
    Caller,
    /// The operator himself (his own callsign): his overs are not on the card.
    Own,
    /// Nothing is known of who it was.
    #[default]
    Unknown,
}

/// What the sender of an exchange is known from. Strong evidence ([`Evidence::is_strong`]) is the sender who gave his callsign
/// after `DE`, or the run station known from its `CQ` or the `TU` rule and heard within [`EXCHANGE_WINDOW_S`] seconds (
/// decision 2026-12-01, narrower than before); every other attribution (a doubled callsign, a caller heard twice, the addressee,
/// a near-miss callsign) is an inference from the order and the numbers of the reports and gets a quiet note, never a warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Evidence {
    /// No station is named: the sender is not known.
    #[default]
    None,
    /// `<to> DE <from> ... <report>`: the text names the sender (strong).
    Named,
    /// The caller sent his own callsign twice before the exchange, and it is not the answer of the run station to him ([`crate::sender`], rule 7; an
    /// inference: weak).
    Doubled,
    /// A caller answers the station that called him by name, and his callsign was heard at least twice in the last
    /// [`EXCHANGE_WINDOW_S`] seconds (an inference: weak).
    Addressee,
    /// A caller answers the station that called him, and his callsign was heard once (weak).
    AddresseeOnce,
    /// The run station named by a `CQ`, heard within [`EXCHANGE_WINDOW_S`] seconds of the exchange (strong).
    RunCq,
    /// The run station named by `TU <CALL>` in two overs, heard within [`EXCHANGE_WINDOW_S`] seconds (strong).
    RunTu,
    /// The run station repeats its report after an `AGN` or `?` (rule 6, a guess about who asked: weak).
    RunAgn,
    /// The run station remembered from longer ago than [`EXCHANGE_WINDOW_S`] seconds without hearing it again (weak).
    RunStale,
}

impl Evidence {
    /// True when the evidence is strong enough to mark a wrong zone with a warning: the sender gave his callsign after `DE`, or
    /// he is the run station known from `CQ` or `TU <CALL>` and heard within [`EXCHANGE_WINDOW_S`] seconds. With weak or none the
    /// card says it quietly (or not at all).
    pub fn is_strong(self) -> bool {
        matches!(self, Evidence::Named | Evidence::RunCq | Evidence::RunTu)
    }
}

/// How the run station became known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Cq,
    Tu,
}

/// The memory of the station that runs.
#[derive(Clone, Debug)]
pub struct RunStation {
    /// The callsign, when it was last heard (stream seconds) and how it became known.
    call: Option<(String, f64, Origin)>,
    /// Words left in which a callsign is taken as the CQ station.
    look: u8,
    /// Stream time until which the callsign after `CQ` is taken as the CQ station.
    look_until: f64,
    /// Words since the last `CQ` (saturating).
    since_cq: u8,
    /// Rule 5: the callsign that followed `TU` with no CQ station heard, the over it last followed `TU` in, and in how many
    /// separate overs it did so.
    tu: Option<(String, u32, u8)>,
    /// The operator's own callsign (configuration, kept by [`crate::sender::SenderRule::reset`]): his own callsign is not taken from the
    /// window after `CQ` when an over began between them (T38.6b review 2).
    own: Option<String>,
    /// An over began since the last `CQ`.
    over_after_cq: bool,
    /// The last word heard was `UP` or `QRZ` while the window was open (T38.12, T38.6b-style review): the window closes at the
    /// end of the over, so `CQ UP DL1ABC` and `CQ UP DE DL1ABC` in one over keep the callsign as the run station.
    up_last: bool,
    /// No word of the current over has been heard yet (the next word begins an over). A `TEST` that begins an over opens the
    /// window of the run station as a `CQ` does (T38.20 step A1): `TEST <CALL>` is the run station's over without the `CQ`.
    over_first: bool,
    /// The window was opened by a `TEST` that begins an over (see [`RunStation::word`]) and no word came after it yet: a `DE` right after
    /// it cancels the window (`TEST DE S52AB`), and the callsign after it opens the QSO on the tracker's side (T38.20 CRA-2).
    test_open: bool,
    /// The QSO of the run station ended with a `TU` and no station has been taken since (the `TU` closes it, T38.20 CRA-2).
    closed: bool,
    /// No word has been heard at all: what was sent before is not known.
    first: bool,
    /// The callsign after a `TEST` that was the first word heard, until a word other than it comes. It may be the end of an over that nobody
    /// heard the start of (`(SP5QTH) TEST`, then `DL5QSL 5NN`): a report right after says that it was only called ([`RunStation::report`]).
    after_first_test: Option<String>,
}

impl Default for RunStation {
    fn default() -> Self {
        RunStation::new()
    }
}

impl RunStation {
    /// Nobody runs yet.
    pub fn new() -> Self {
        RunStation {
            call: None,
            look: 0,
            look_until: 0.0,
            since_cq: u8::MAX,
            tu: None,
            own: None,
            over_after_cq: false,
            up_last: false,
            over_first: true,
            test_open: false,
            closed: false,
            first: true,
            after_first_test: None,
        }
    }

    /// Whether `text` would open the window of the run station as a `TEST` that begins an over: a `TEST` that is the first word of its
    /// over. Whether the callsign after it is taken is decided by [`RunStation::test_refused`]. Read before the word is fed.
    pub fn test_would_open(&self, text: &str) -> bool {
        text == "TEST" && self.over_first
    }

    /// Whether the callsign `text` at `t_start` is refused as the run station of a `TEST` that began an over, because another station is
    /// running: one heard within [`EXCHANGE_WINDOW_S`] seconds and not closed by a `TU`, and not `text` itself (T38.20 CRA-2). A `TEST`
    /// after a `TU` (a new QSO) is not refused by the station that ended. Read before the word is fed.
    pub fn test_refused(&self, text: &str, t_start: f64) -> bool {
        self.test_open && self.other_station_live(text, t_start)
    }

    /// Whether a station other than `text` is running at `t_start`: heard within [`EXCHANGE_WINDOW_S`] and not closed by a `TU`.
    fn other_station_live(&self, text: &str, t_start: f64) -> bool {
        !self.closed
            && self.fresh_station(t_start)
            && self
                .call
                .as_ref()
                .is_some_and(|(c, _, _)| !same_station(c, text))
    }

    /// Whether the window of a `TEST` that began an over is still open for the next word (the tracker counts the QSO when a callsign
    /// comes in it). Read before the next word is fed.
    pub fn test_window_pending(&self) -> bool {
        self.test_open
    }

    /// Whether a station is running that was heard within [`EXCHANGE_WINDOW_S`] seconds of `t_s`.
    fn fresh_station(&self, t_s: f64) -> bool {
        matches!(self.evidence(t_s), Some(e) if e != Evidence::RunStale)
    }

    /// Replaces the callsign of the run station by another reading of the same station (one letter more or less, the same
    /// station, T38.20 step A2), keeping its time and how it became known. Nothing changes when nobody runs.
    pub fn respell(&mut self, new: &str) {
        if let Some((c, _, _)) = self.call.as_mut() {
            *c = new.to_string();
        }
    }

    /// The operator's own callsign (empty or `None`: none), as the tracker knows it.
    pub fn set_own(&mut self, own: Option<String>) {
        self.own = own;
    }

    /// The operator's own callsign, if one was set.
    pub fn own(&self) -> Option<&str> {
        self.own.as_deref()
    }

    /// The run station at stream time `t_s` (the first callsign after `CQ`, or the `TU <CALL>` of rule 5, within
    /// [`CQ_CALL_MEMORY_S`] of hearing it), `None` when nobody is known or it is too old.
    pub fn station(&self, t_s: f64) -> Option<&str> {
        self.call
            .as_ref()
            .filter(|(_, t, _)| t_s >= *t && t_s - t <= CQ_CALL_MEMORY_S)
            .map(|(c, _, _)| c.as_str())
    }

    /// Whether the run station at stream time `t_s` is known only from the `TU <CALL>` of rule 5: nobody heard its `CQ`.
    pub fn known_by_tu(&self, t_s: f64) -> bool {
        self.station(t_s).is_some() && matches!(self.call, Some((_, _, Origin::Tu)))
    }

    /// The evidence for the run station as the sender of an exchange that begins at `t_s`: how it became known, and whether it
    /// was heard lately. `None` when nobody is known at `t_s`.
    pub fn evidence(&self, t_s: f64) -> Option<Evidence> {
        let (_, t, origin) = self
            .call
            .as_ref()
            .filter(|(_, t, _)| t_s >= *t && t_s - t <= CQ_CALL_MEMORY_S)?;
        Some(if t_s - t > EXCHANGE_WINDOW_S {
            Evidence::RunStale
        } else if *origin == Origin::Tu {
            Evidence::RunTu
        } else {
            Evidence::RunCq
        })
    }

    /// A transmission ends after a pause of `gap` seconds: a `CQ` at its end names nobody in the next one (L8-a4). The
    /// window of the callsign after `CQ` closes when the `CQ` was the last word (`since_cq == 0`), when `UP` or `QRZ` was the
    /// last word (T38.12: the pile-up's `CQ UP` names nobody in the next over), when the window is used up
    /// (`look == 0`: its callsign was heard, or three words passed; then a `DE` in the next over must not reopen it, T38.6b
    /// review 1), or when the pause is longer than [`RUN_KEEP_GAP_S`]. A `CQ` followed by a word (`CQ TEST`) and a shorter pause
    /// with the window still open keeps it open (T38.6b).
    pub fn end_over(&mut self, gap: f64) {
        self.over_after_cq = true;
        self.over_first = true;
        self.test_open = false;
        if gap > RUN_KEEP_GAP_S {
            // what comes after so long a pause is no answer to the callsign (a bare `5NN 15` of a station that called unread)
            self.after_first_test = None;
        }
        if self.since_cq == 0 || self.up_last || self.look == 0 || gap > RUN_KEEP_GAP_S {
            self.look = 0;
            self.since_cq = u8::MAX;
        }
    }

    /// A report comes next. The callsign right before it that was taken after a `TEST`, the first word heard, does not run: it was called.
    /// Call before [`RunStation::word`] takes the report.
    pub fn report(&mut self) {
        let called = self.after_first_test.take().filter(|c| !c.is_empty());
        if called.is_some_and(|c| self.call.as_ref().is_some_and(|(r, _, _)| *r == c)) {
            self.call = None;
        }
    }

    /// One word. `call` says it is a callsign; `after_tu_free` says it follows `TU` and no caller waits for an answer (the
    /// `TU` of rule 5 counts only then); `over_no` numbers the overs.
    pub fn word(
        &mut self,
        text: &str,
        t_start: f64,
        t_end: f64,
        call: bool,
        after_tu_free: bool,
        over_no: u32,
    ) {
        let after_test = std::mem::take(&mut self.test_open);
        let first = std::mem::take(&mut self.first);
        // empty: the `TEST` itself was the last word
        self.after_first_test = match self.after_first_test.take() {
            Some(c) if call && (c.is_empty() || c == text) => Some(text.to_string()),
            _ if first && text == "TEST" => Some(String::new()),
            _ => None,
        };
        if text == "TU" {
            self.closed = true;
        }
        // rule 5: `TU <CALL>` with no run station heard
        if call && after_tu_free && self.station(t_end).is_none() {
            self.tu_heard(text, t_end, over_no);
        }
        // the run station heard again: its time is renewed (the same reading: a callsign one letter off may be another station,
        // decision 2026-12-01)
        if call {
            if let Some((c, t, _)) = self.call.as_mut() {
                if t_end >= *t && t_end - *t <= CQ_CALL_MEMORY_S && c == text {
                    *t = t_end;
                }
            }
        }
        // the CQ station: the first callsign after `CQ`, or after `CQ ... DE`
        self.since_cq = self.since_cq.saturating_add(1);
        // the operator's own callsign after `CQ` in a later over is not the run station: he runs only when he sent the `CQ`
        // himself, in the same over (RC-7, T38.6b review 2)
        let own_later = self.over_after_cq
            && self
                .own
                .as_deref()
                .is_some_and(|o| is_operator_call(o, text));
        // `UP` and `QRZ` are the pile-up's words (`CQ UP`, T38.12): when they end the over and no callsign was taken yet, the
        // window closes at the end of the over (`end_over`); inside the over a callsign or `DE` after them is still taken
        self.up_last = matches!(text, "UP" | "QRZ") && self.look > 0;
        // (T38.20 CRA-2) a callsign after a `TEST` that began an over is not taken while another station runs (the window is used up)
        let refused = call && after_test && self.other_station_live(text, t_start);
        if refused {
            self.look = 0;
        }
        if self.look > 0 && call && t_start <= self.look_until && !own_later {
            self.call = Some((text.to_string(), t_end, Origin::Cq));
            self.closed = false;
            self.look = 0;
        } else {
            self.look = self.look.saturating_sub(1);
        }
        // `TEST` that begins an over is a `CQ` without the word: `TEST <CALL>` opens the
        // window of the run station exactly as `CQ TEST <CALL>` does. `SP9XYZ TEST` (the `TEST` after a callsign) is not one.
        let test_first = self.test_would_open(text);
        self.test_open = test_first;
        if text == "CQ" || test_first {
            self.look = 3;
            self.look_until = t_end + CQ_LOOK_S;
            // `TEST` at the start of an over is the word after the missing `CQ` (since_cq 1, as after `CQ TEST`), so a pause after it
            // keeps the window as after `CQ TEST` (T38.20 CRA-3: the same card as `CQ TEST <CALL>`); a `CQ` alone at the end names nobody
            self.since_cq = if text == "CQ" { 0 } else { 1 };
            self.over_after_cq = false;
        } else if text == "DE" && after_test {
            // `TEST DE <call>`: the `DE` names the sender, the window opened by the `TEST` does not hold for it (T38.20 CRA-2)
            self.look = 0;
            self.since_cq = u8::MAX;
        } else if text == "DE" && self.since_cq <= 3 {
            self.look = 3;
            self.look_until = t_end + CQ_LOOK_S;
        }
        self.over_first = false;
    }

    /// Rule 5: counts the callsign that follows `TU` in one more over; at the second over it is the run station.
    fn tu_heard(&mut self, text: &str, t_end: f64, over: u32) {
        let next = match self.tu.take() {
            Some((c, last, n)) if same_station(&c, text) => {
                if last == over {
                    (c, last, n)
                } else {
                    (c, over, n.saturating_add(1))
                }
            }
            _ => (text.to_string(), over, 1),
        };
        if next.2 >= 2 {
            self.call = Some((next.0, t_end, Origin::Tu));
            self.closed = false;
        } else {
            self.tu = Some(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(r: &mut RunStation, list: &[(f64, &str)]) {
        for (t, w) in list {
            let call = crate::profile::valid_call(w);
            r.word(w, *t, *t + 0.3, call, false, 0);
        }
    }

    #[test]
    fn a_callsign_with_a_report_after_the_first_test_heard_was_only_called() {
        let station = |list: &[(f64, &str)], report: bool| {
            let mut r = RunStation::new();
            words(&mut r, list);
            if report {
                r.report();
            }
            r.station(5.0).map(str::to_string)
        };
        let some = |c: &str| Some(c.to_string());
        // `SP5QTH TEST`, `DL5QSL 5NN`, heard from the `TEST` on
        let cut = [(0.0, "TEST"), (1.0, "DL5QSL")];
        assert_eq!(station(&cut, false), some("DL5QSL"));
        assert_eq!(station(&cut, true), None);
        let twice = [(0.0, "TEST"), (1.0, "DL5QSL"), (1.5, "DL5QSL")];
        assert_eq!(station(&twice, true), None);
        // another word between them, a `CQ`, or something heard before: it runs
        let answered = [(0.0, "TEST"), (1.0, "SP5QTH"), (2.0, "DL5QSL")];
        assert_eq!(station(&answered, true), some("SP5QTH"));
        let cq = [(0.0, "CQ"), (0.5, "TEST"), (1.0, "SP5QTH")];
        assert_eq!(station(&cq, true), some("SP5QTH"));
        // a short pause between the callsign and the report is the hand of a slow sender, after a long one it is another station
        for (gap, want) in [(1.6, None), (3.5, some("DL5QSL"))] {
            let mut r = RunStation::new();
            words(&mut r, &cut);
            r.end_over(gap);
            r.report();
            assert_eq!(r.station(5.0).map(str::to_string), want, "{gap} s");
        }
    }

    #[test]
    fn the_callsign_after_cq_runs_and_is_strong_while_it_is_fresh() {
        let mut r = RunStation::new();
        assert_eq!(r.station(0.0), None);
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        assert_eq!(r.station(2.0), Some("DL1ABC"));
        assert_eq!(r.evidence(2.0), Some(Evidence::RunCq));
        assert!(r.evidence(2.0).is_some_and(Evidence::is_strong));
        // heard last longer ago than the exchange window: still the run station, but weakly
        let late = 1.3 + EXCHANGE_WINDOW_S + 1.0;
        assert_eq!(r.station(late), Some("DL1ABC"));
        assert_eq!(r.evidence(late), Some(Evidence::RunStale));
        assert!(!Evidence::RunStale.is_strong());
        // hearing it again makes it fresh again
        words(&mut r, &[(late, "DL1ABC")]);
        assert_eq!(r.evidence(late + 1.0), Some(Evidence::RunCq));
        // and the memory ends
        assert_eq!(r.evidence(late + CQ_CALL_MEMORY_S + 1.0), None);
    }

    #[test]
    fn tu_with_a_callsign_in_two_overs_runs_with_its_own_evidence() {
        let mut r = RunStation::new();
        r.word("DL1ABC", 1.0, 1.3, true, true, 1);
        assert_eq!(r.station(2.0), None, "one over is not enough");
        r.word("DL1ABC", 5.0, 5.3, true, true, 1);
        assert_eq!(r.station(6.0), None, "the same over twice is not enough");
        assert!(!r.known_by_tu(6.0));
        r.word("DL1ABC", 20.0, 20.3, true, true, 2);
        assert_eq!(r.station(21.0), Some("DL1ABC"));
        assert_eq!(r.evidence(21.0), Some(Evidence::RunTu));
        // as long as the station is remembered, and until its `CQ` is heard
        assert!(r.known_by_tu(20.3 + CQ_CALL_MEMORY_S - 1.0));
        assert!(!r.known_by_tu(20.3 + CQ_CALL_MEMORY_S + 1.0));
        words(&mut r, &[(40.0, "CQ"), (40.5, "DL1ABC")]);
        assert_eq!(r.station(41.0), Some("DL1ABC"));
        assert!(!r.known_by_tu(41.0));
        // a caller waiting for his answer: the TU does not count
        let mut r = RunStation::new();
        r.word("DL1ABC", 1.0, 1.3, true, false, 1);
        r.word("DL1ABC", 20.0, 20.3, true, false, 2);
        assert_eq!(r.station(21.0), None);
    }

    #[test]
    fn a_cq_at_the_end_of_an_over_names_nobody_in_the_next() {
        let mut r = RunStation::new();
        words(&mut r, &[(0.0, "CQ")]);
        r.end_over(f64::INFINITY);
        words(&mut r, &[(12.0, "S52AB")]);
        assert_eq!(r.station(13.0), None);
    }

    #[test]
    fn a_pause_after_cq_and_a_word_keeps_the_window_up_to_the_keep_gap() {
        // `CQ TEST`, then a pause: the window stays open up to RUN_KEEP_GAP_S, closes after it (T38.6b)
        for (gap, open) in [
            (1.7, true),
            (RUN_KEEP_GAP_S, true),
            (RUN_KEEP_GAP_S + 0.5, false),
        ] {
            let mut r = RunStation::new();
            words(&mut r, &[(0.0, "CQ"), (0.5, "TEST")]);
            r.end_over(gap);
            words(&mut r, &[(2.0, "DL1ABC")]);
            assert_eq!(r.station(3.0).is_some(), open, "gap {gap}");
        }
    }

    #[test]
    fn only_a_sender_named_after_de_or_the_fresh_run_station_is_strong() {
        for e in [Evidence::Named, Evidence::RunCq, Evidence::RunTu] {
            assert!(e.is_strong(), "{e:?}");
        }
        for e in [
            Evidence::None,
            Evidence::Doubled,
            Evidence::Addressee,
            Evidence::AddresseeOnce,
            Evidence::RunStale,
        ] {
            assert!(!e.is_strong(), "{e:?}");
        }
        assert_eq!(Role::default(), Role::Unknown);
    }

    #[test]
    fn up_or_qrz_after_cq_ends_the_window_when_no_callsign_was_taken() {
        // T38.12: the pile-up's `CQ UP` (no DX callsign in it): the caller after the pause is not the run station, for `UP` and `QRZ`
        for word in ["UP", "QRZ"] {
            let mut r = RunStation::new();
            words(&mut r, &[(0.0, "CQ"), (0.5, word)]);
            r.end_over(1.0);
            words(&mut r, &[(2.0, "DL1ABC")]);
            assert_eq!(r.station(3.0), None, "{word}");
        }
    }

    #[test]
    fn up_after_a_callsign_that_already_runs_does_not_change_the_run_station() {
        // `CQ DL1ABC UP`: the callsign took the window before `UP`; `UP` leaves it
        let mut r = RunStation::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "DL1ABC"), (1.0, "UP")]);
        assert_eq!(r.station(2.0), Some("DL1ABC"));
    }

    #[test]
    fn up_in_the_same_over_keeps_a_de_callsign_as_the_run_station() {
        // T38.12 (narrowed 2026-12-03): `CQ UP DE DL1ABC` is one over with the run station's callsign after `DE`; `UP` closes the
        // window only at the end of the over, so the `DE` reopens it and the callsign is the run station
        let mut r = RunStation::new();
        words(
            &mut r,
            &[(0.0, "CQ"), (0.5, "UP"), (1.0, "DE"), (1.5, "DL1ABC")],
        );
        assert_eq!(r.station(2.5), Some("DL1ABC"));
    }

    #[test]
    fn up_in_the_same_over_keeps_a_callsign_as_the_run_station() {
        // `CQ UP DL1ABC` (no `DE`): the callsign in the same over is the run station
        let mut r = RunStation::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "UP"), (1.0, "DL1ABC")]);
        assert_eq!(r.station(2.0), Some("DL1ABC"));
    }

    #[test]
    fn a_de_callsign_after_up_is_not_the_run_station_once_the_over_ended() {
        // `CQ UP`, the over ends, then `DE DL1ABC` in the next over: the window is closed, the callsign is not the run station
        let mut r = RunStation::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "UP")]);
        r.end_over(1.0);
        words(&mut r, &[(2.0, "DE"), (2.5, "DL1ABC")]);
        assert_eq!(r.station(3.0), None);
    }

    #[test]
    fn set_own_keeps_the_callsign_and_none_forgets_it() {
        let mut r = RunStation::new();
        assert_eq!(r.own(), None);
        r.set_own(Some("SP9XYZ".to_string()));
        assert_eq!(r.own(), Some("SP9XYZ"));
        r.set_own(None);
        assert_eq!(r.own(), None);
    }

    #[test]
    fn the_own_call_with_a_suffix_does_not_take_the_window_of_a_cq_across_an_over() {
        // T38.6b review 2 through `is_operator_call`: `SP9XYZ/P` in the configuration, `SP9XYZ` sent in a later over
        let mut r = RunStation::new();
        r.set_own(Some("SP9XYZ/P".to_string()));
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST")]);
        r.end_over(1.9);
        words(&mut r, &[(2.4, "SP9XYZ")]);
        assert_eq!(r.station(3.0), None);
        // the same over: his own CQ (RC-7) is not affected by the rule
        let mut r = RunStation::new();
        r.set_own(Some("SP9XYZ/P".to_string()));
        words(&mut r, &[(0.0, "CQ"), (0.5, "SP9XYZ")]);
        assert_eq!(r.station(1.0), Some("SP9XYZ"));
    }
}
