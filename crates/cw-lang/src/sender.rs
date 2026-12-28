//! Who sent an exchange: the one rule that the exchange card ([`crate::exchtracker`]) and the zone check
//! ([`crate::zonecheck`]) share, so the card and a zone warning
//! never name different stations. A view only: it changes neither the text nor the log.
//!
//! The rule, in the order it applies to a report (`5NN`, `599`, `ENN`):
//! 1. `<to> DE <from> ... <report>`: the callsign after `DE` is the sender, for [`EXCHANGE_WINDOW_S`] seconds. A
//!    repeat of it right after (within [`REPEAT_GAP_S`], no prosign between) is the same station.
//! 2. `<from> <report>` where `<from>` is the sender named before: the other station answers; it is not the sender
//!    named before, and rule 3 applies.
//! 3. `<CALL> <report>` with CALL not the CQ station: the CQ station (the first callsign after `CQ`, or after
//!    `CQ ... DE`, within [`CQ_CALL_MEMORY_S`]) sends; CALL becomes the called station. The callsign sent twice is no other case but in rule 7.
//! 4. `TU <report>`, `R <report>`, `<report>` or `<CQ station> <report>` after that, within [`ADDRESSEE_MEMORY_S`]: the called station sends when a pause was
//!    in between. In the same transmission, and once it has answered, the number of the report tells (T67.18): another number than the called station got
//!    is its own; the same number is the CQ station's, which repeats, unless it is a zone of the called station's country ([`SenderRule::set_zones`]).
//!    `<called station> <report>` with another number than it got is its own too, in every transmission, when the CQ station is known. All this ends with a
//!    report to another callsign, with a `CQ`, and with a `TU` after the answer. When the operator runs, every such report is the called station's.
//! 5. `TU <CALL>` with no CQ station heard: CALL becomes the CQ station once the same callsign follows `TU` in at
//!    least two separate overs ([`SenderRule::new_over`] starts one). One over is not enough, and a `TU` that answers
//!    a caller (a caller is pending, rule 3) is not taken.
//! 6. `AGN` or `?` said while a caller is addressed (rule 3), then a bare report (no callsign in front) within
//!    [`ADDRESSEE_MEMORY_S`]: the run station repeats its report, it is not the addressee's exchange (L8-a6, decision
//!    2026-11-30); the caller is still waited for. Limit (typical cases only): a caller who repeats his own bare report after
//!    his own `AGN` is taken for the run station's repeat as well, and a repeat that comes with a callsign in front is not
//!    this rule's.
//! 7. `<CALL> <CALL> <report>` (T67.18): mostly CALL calls and the CQ station answers it on the same tone, which is rule 3. It is the report of CALL itself when
//!    the CQ station is not known, when CALL was sent a report in this contact (it corrects its callsign), or when the number is a zone of CALL's country and not
//!    of the CQ station's.
//!
//! [`SenderRule::frozen`] is the rule without the numbers, as it was before T67.18.
//!
//! No callsign to attribute: no sender. The memory of the run station (the CQ station) and rule 5 live in [`crate::roles`]; each
//! attribution also says by what [`Evidence`] it knows the sender and in which [`Role`] the sender is.

use crate::cty::CtyTable;
use crate::exchtracker::expand_cut_numbers;
use crate::over::PARAGRAPH_GAP_S;
use crate::profile::valid_call;
use crate::roles::RunStation;
pub use crate::roles::{Evidence, Role};
use std::sync::Arc;

/// The CQ station's callsign is remembered this long without hearing it again (seconds of stream time). Hearing the
/// callsign again (a runner's `TU <CALL>`, a new `CQ`) renews the time.
pub const CQ_CALL_MEMORY_S: f64 = 120.0;
/// A callsign counts as the one after `CQ` only when it comes within this long (seconds) of the `CQ` or `DE` word, and
/// within the same transmission (L8-a4).
pub const CQ_LOOK_S: f64 = 6.0;
/// A `CQ` that is not the last word of its transmission keeps the callsign window open across a pause of up to this long
/// (seconds): the pause after `CQ TEST` before the callsign is often longer than [`crate::over::OVER_GAP_S`] at slow keying
/// by hand (T38.6b). Longer than this pause, the transmission is over and the window closes (L8-a4).
pub const RUN_KEEP_GAP_S: f64 = 3.0;
/// The called station of `<CALL> 5NN` is remembered this long (seconds).
pub const ADDRESSEE_MEMORY_S: f64 = 30.0;
/// A sender named by `DE` and the callsign it was answered by count for this long (seconds).
pub const EXCHANGE_WINDOW_S: f64 = 30.0;
/// The sender repeats its callsign after naming it within this gap (seconds); later it is another over.
pub const REPEAT_GAP_S: f64 = crate::over::OVER_GAP_S;
/// The shortest callsign whose letter may be read one off (T38.20 step A2): a shorter one is too likely another station.
pub const ONE_LETTER_MIN_LEN: usize = 5;
/// A reading of the same station is taken over only when it was heard this many times more often in the QSO (T38.20 CRA-5):
/// a tie or a one-off does not make the spelling flicker between two readings.
pub const SPELLING_SWITCH_MARGIN: u32 = 2;
/// How many different readings of the callsigns of one QSO are counted (the bound keeps the memory fixed).
const QSO_SPELLINGS_KEPT: usize = 32;

/// Two readings of a callsign that differ by at most one character (one replaced or one missing).
pub fn same_station(a: &str, b: &str) -> bool {
    one_off(a, b, |x, y| x == y)
}

/// [`same_station`] for readings with doubtful letters: a `?` may stand for any letter, so `DL5??L` may be `DL5QSL`.
pub fn may_be_station(a: &str, b: &str) -> bool {
    one_off(a, b, |x, y| x == y || x == '?' || y == '?')
}

/// Whether `a` and `b` differ by at most one character (one replaced or one missing), the letters compared by `same`.
fn one_off(a: &str, b: &str, same: fn(char, char) -> bool) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let fits = |x: &[char], y: &[char]| x.iter().zip(y).all(|(x, y)| same(*x, *y));
    match long.len() - short.len() {
        0 => {
            let differ = long.iter().zip(&short).filter(|(x, y)| !same(**x, **y));
            differ.count() <= 1
        }
        1 => (0..long.len())
            .any(|i| fits(&long[..i], &short[..i]) && fits(&long[i + 1..], &short[i..])),
        _ => false,
    }
}

/// Two different readings of one callsign one letter apart (one replaced, added or left out, [`same_station`]), both at least
/// [`ONE_LETTER_MIN_LEN`] characters long. Identical readings are not near: this asks for a different spelling of the same station.
pub fn near_station(a: &str, b: &str) -> bool {
    if a == b
        || a.chars().count().min(b.chars().count()) < ONE_LETTER_MIN_LEN
        || !same_station(a, b)
    {
        return false;
    }
    // the letter that differs must be a letter on both sides: `K1AB` and `K6AB` (a prefix or zone digit) are other stations
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (long, short) = if a.len() >= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if long.len() == short.len() {
        long.iter()
            .zip(short)
            .find(|(x, y)| x != y)
            .is_some_and(|(x, y)| x.is_alphabetic() && y.is_alphabetic())
    } else {
        let at = long.iter().zip(short).take_while(|(x, y)| x == y).count();
        long[at].is_alphabetic()
    }
}

/// The callsign without a portable suffix (`/P`, `/M`): `SP9XYZ/P` is `SP9XYZ` (T38.6b, the operator's own call).
pub fn without_portable_suffix(call: &str) -> &str {
    call.strip_suffix("/P")
        .or_else(|| call.strip_suffix("/M"))
        .unwrap_or(call)
}

/// Whether `heard` is the operator's own callsign `own`, as [`same_station`] reads it with the portable suffixes left out: the
/// configuration `SP9XYZ/P` and the callsign sent without it are one operator, and the other way round. The one comparison of the
/// card ([`crate::exchtracker::ExchangeTracker`]) and of the run station ([`crate::roles::RunStation`]).
pub fn is_operator_call(own: &str, heard: &str) -> bool {
    same_station(without_portable_suffix(own), without_portable_suffix(heard))
}

/// What the rule says of one report.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Attribution {
    /// The station that sent the exchange (as received), when the rule knows it.
    pub sender: Option<String>,
    /// The station that was called in front of the report, when there was one.
    pub addressee: Option<String>,
    /// The callsign in front of the report is the sender named before: the other station answers.
    pub answers: bool,
    /// The callsign that stood directly in front of the report, if one did (as received).
    pub lead: Option<String>,
    /// That callsign was sent in an earlier transmission than the report (`DL1ABC`, a pause, `5NN 14`): most likely the sender's own. The pause is
    /// longer than [`PARAGRAPH_GAP_S`]: at 12 WPM the stamps of `L` and `5` in `DL5QSL 5NN` are 1.6 s apart, more than [`crate::over::OVER_GAP_S`].
    pub lead_apart: bool,
    /// By what the sender is known ([`Evidence::None`] when no sender is named).
    pub evidence: Evidence,
    /// The role of the sender: the run station, a caller, or unknown (the operator's own role is the model's to say).
    pub role: Role,
}

/// How far the contact with the called station is (rule 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contact {
    /// Its answer is awaited.
    Awaited,
    /// It has answered, and may send its report again.
    Answered,
    /// A `TU` came after the answer, or a `CQ`: what follows belongs to another contact.
    Over,
}

/// The called station: the one that a report was sent to last (rule 3).
#[derive(Clone, Debug)]
struct Called {
    /// The callsign in front of that report.
    call: String,
    /// When that report began.
    t: f64,
    /// The callsign was heard at least twice by then.
    twice: bool,
    /// The over of that report.
    over: u32,
    /// The number of that report as it was [`meant`], when it was read.
    sent: Option<String>,
    contact: Contact,
    /// Only a pause tells its answer, and it answers once: the operator was called, or the rule is the [`SenderRule::frozen`] one.
    by_pause: bool,
    /// A report came after that one that is not its own: a `TU` does not answer it any more (rule 5).
    passed: bool,
}

impl Called {
    /// Within [`ADDRESSEE_MEMORY_S`] of the report that was sent to it.
    fn in_time(&self, t: f64) -> bool {
        (0.0..=ADDRESSEE_MEMORY_S).contains(&(t - self.t))
    }
}

/// Whose the report is that comes after the one sent to the called station (rule 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    /// The called station's.
    Called,
    /// The CQ station's, which sends its report again.
    Run,
    /// Nothing tells.
    Unknown,
}

/// A number as it was meant: the cut numbers in digits, without zeros in front (`A4` is `14`, `T5` is `5`).
fn meant(number: &str) -> String {
    let digits = expand_cut_numbers(number).unwrap_or_else(|| number.to_string());
    match digits.trim_start_matches('0') {
        "" => "0".to_string(),
        short => short.to_string(),
    }
}

/// Follows the words of one text stream and says who sent each report.
#[derive(Clone, Debug, Default)]
pub struct SenderRule {
    run: RunStation,
    called: Option<Called>,
    /// The previous word was a report to the called station: the number after it is the one that station got.
    to_called: bool,
    /// The previous word was a report.
    after_report: bool,
    /// The number of the report before it: when the report, its `NR` or the number ended, and the number, once it was read ([`SenderRule::number_of_report`]).
    report_number: Option<(f64, String)>,
    /// The countries of the callsigns ([`SenderRule::set_zones`]).
    zones: Option<Arc<CtyTable>>,
    frozen: bool,
    /// The sender named by `<to> DE <from>` and when it ended.
    named: Option<(String, f64)>,
    after_de: bool,
    /// A new transmission began and the named sender is kept only if the transmission starts with its callsign (L7-3).
    over_start: bool,
    /// When the sender (or its repeat) ended, if the previous word was one of them.
    sender_end: Option<f64>,
    /// The previous word was a callsign that no `DE` came before: when it ended, and whether it repeated the callsign
    /// before it (`OK1ABC OK1ABC 5NN 15`: a caller sending his own callsign twice, L8-d2).
    bare_call: Option<(String, f64, bool)>,
    /// The over the `bare_call` was heard in (`OK1ABC` of a caller and `OK1ABC 5NN 05` of the run station right after it, 0.5 s
    /// later, are two overs: not a callsign sent twice).
    bare_call_over: u32,
    /// The previous word was `TU` (rule 5).
    after_tu: bool,
    /// The previous word was `TU`, `R` or `QSL`: a report right after it is the answer of the other station (rule 4), not the
    /// repeat that rule 6 waits for.
    after_ack: bool,
    /// Overs begun so far (each [`SenderRule::new_over`] begins one).
    over_no: u32,
    /// Transmissions begun so far, counting also those that only a shorter pause begins ([`SenderRule::turn`]).
    turn_no: u32,
    /// Stream time of a report sent to the operator's own callsign (`SP9XYZ 5NN 14`): an acknowledgement and a bare report right
    /// after it in the same over (`TU 5NN 15`) are the operator's own over (T38.11).
    to_operator: Option<f64>,
    /// Stream time of an `AGN` or `?` said while a caller was addressed (rule 6).
    asked_repeat: Option<f64>,
    /// The callsigns heard lately (end times), to tell a caller heard twice from one heard once.
    heard: Vec<(String, f64)>,
    /// The readings of callsigns heard in the current QSO and how often each was heard (T38.20 step A2). A QSO begins with a `CQ`
    /// or a `TEST` that begins an over, and ends with a `TU`; nothing is compared across QSOs.
    qso_heard: Vec<(String, u32)>,
    /// The turn (`turn_no`) in which each of them was read first.
    qso_overs: Vec<(String, u32)>,
    /// Those that a later turn of the QSO had again.
    qso_again: Vec<String>,
    /// The caller of the current QSO as the rule last gave it (its reading as settled by [`SenderRule::settle_caller`]).
    qso_caller: Option<(String, f64)>,
    /// The callsign in front of the last `DE` (`DL1ABC DE DL1ABD`): when it is the run station, the sender after `DE` is the caller
    /// who answers it, not the run station (T38.20 step A2).
    de_lead: Option<String>,
}

impl SenderRule {
    /// A rule that has seen nothing.
    pub fn new() -> Self {
        SenderRule::default()
    }

    /// The rule as it was before T67.18, for the frozen automaton ([`crate::qsofsm`]): it looks at no number. The called station answers once, after a pause,
    /// and `<CALL> <CALL> <report>` is always the report of CALL.
    pub fn frozen() -> Self {
        SenderRule {
            frozen: true,
            ..SenderRule::default()
        }
    }

    /// The countries of the callsigns, for exchanges with the CQ zone: they tell whose a zone is when the numbers alone do not (rules 4 and 7).
    pub fn set_zones(&mut self, zones: Option<Arc<CtyTable>>) {
        self.zones = zones;
    }

    /// A prosign (`<AR>`, `<KN>`...): the over is ending, a callsign after it is not a repeat of the sender.
    pub fn prosign(&mut self) {
        self.sender_end = None;
    }

    /// Forgets everything: the CQ station, the called station and the sender named by `DE` (a retune, Clear, a new file). The
    /// operator's own callsign and the countries are settings, not a memory: they stay.
    pub fn reset(&mut self) {
        let own = self.run.own().map(str::to_string);
        *self = SenderRule {
            zones: self.zones.take(),
            frozen: self.frozen,
            ..SenderRule::default()
        };
        self.set_own_call(own.as_deref());
    }

    /// The operator's own callsign (`None`, or empty: none; upper case and trimmed). The run station does not take it from a `CQ`
    /// window across an over (T38.6b review 2); the operator's own `CQ` in one over still makes him the run station (RC-7).
    pub fn set_own_call(&mut self, own: Option<&str>) {
        let own = own
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty());
        self.run.set_own(own);
    }

    /// The callsign of the CQ station at stream time `t_s` (the first callsign after `CQ`, within
    /// [`CQ_CALL_MEMORY_S`]), `None` when no CQ was heard or it is too old.
    pub fn cq_station(&self, t_s: f64) -> Option<&str> {
        self.run.station(t_s)
    }

    /// Whether [`SenderRule::cq_station`] is known only from `TU <CALL>` in two transmissions (rule 5), not from its `CQ`.
    pub fn cq_station_by_tu(&self, t_s: f64) -> bool {
        self.run.known_by_tu(t_s)
    }

    /// A new transmission begins (a pause that the text stream knows of): nothing repeats the sender, and the
    /// sender named by `DE` holds for its own transmission only (L7-3): it survives the pause just when the
    /// next transmission starts with its callsign, so the other station's `5NN 15` is not put on it.
    ///
    /// The length of the pause is not known here: the `CQ` window closes at once (the same as before the pause was
    /// measured). Use [`SenderRule::new_over_after`] when it is known.
    pub fn new_over(&mut self) {
        self.new_over_after(f64::INFINITY);
    }

    /// [`SenderRule::new_over`] for a pause of `gap` seconds (between the end of the last word and the start of the next).
    /// The `CQ` window of the run station stays open across a pause up to [`RUN_KEEP_GAP_S`] when a word came after
    /// the `CQ` (T38.6b); a `CQ` that was the last word of the transmission, or a longer pause, ends it (L8-a4).
    pub fn new_over_after(&mut self, gap: f64) {
        self.sender_end = None;
        self.after_de = false;
        self.over_start = self.named.is_some();
        // a `CQ` at the end of an over names nobody in the next one (L8-a4)
        self.run.end_over(gap);
        self.over_no = self.over_no.wrapping_add(1);
        self.turn();
    }

    /// The key was at rest before the next word for clearly longer than between two words of one hand ([`crate::rest`]), though too short for another over: a
    /// callsign that is read alike before and after it was read twice (T67.46d). Nothing else of the rule asks for it.
    pub(crate) fn turn(&mut self) {
        self.turn_no = self.turn_no.wrapping_add(1);
    }

    /// The number of the transmission that is being read, counting also those that only a shorter pause begins ([`SenderRule::turn`]).
    pub(crate) fn turn_no(&self) -> u32 {
        self.turn_no
    }

    /// Whether it takes the number of the report that begins at `t` to say who sends it. The word after the report is read first then, and the report goes
    /// to [`SenderRule::feed_with`] with its number. To be asked before the report is fed.
    pub fn needs_number(&self, t: f64) -> bool {
        let cq = self.run.station(t);
        let called = self.expected(t);
        match &self.bare_call {
            Some((l, _, doubled)) if cq.is_none_or(|c| !same_station(c, l)) => {
                if *doubled {
                    self.zones.is_some() && !self.is_own(l) && !self.own_report(l, cq, None, t)
                } else {
                    cq.is_some()
                        && called.is_some_and(|c| c.sent.is_some() && same_station(&c.call, l))
                }
            }
            _ => called.is_some_and(|c| self.number_tells(c, cq)),
        }
    }

    /// One word (not a prosign). `is_report` says it is a report (or one glued to its field); the answer
    /// then names who sent it.
    pub fn feed(
        &mut self,
        text: &str,
        t_start: f64,
        t_end: f64,
        is_report: bool,
    ) -> Option<Attribution> {
        self.feed_with(text, t_start, t_end, is_report, None)
    }

    /// Whether the word `text` that begins at `t_start` is the number of the report before it, or that number once more, though it has the shape of a callsign
    /// (`5NN 38N`, `5NN NR A6T3`, `5NN 38N BK 38N`). `number`: the word is a number that the exchange may have. A callsign that was heard before stays one, and so does a word
    /// after the pause between two transmissions (T67.46d). To be asked before the word is fed.
    pub(crate) fn number_of_report(&self, text: &str, t_start: f64, number: bool) -> bool {
        let follows = |(end, was): &(f64, String)| {
            t_start - end <= crate::over::OVER_GAP_S && (was.is_empty() || was == text)
        };
        number
            && crate::exchange::cut_number(text).is_some()
            && self.report_number.as_ref().is_some_and(follows)
            && !self.heard.iter().any(|(c, _)| c == text)
    }

    /// [`SenderRule::feed`] with a number (as received): the number of the report, when it is known already, or the word itself, when it is a number.
    pub fn feed_with(
        &mut self,
        text: &str,
        t_start: f64,
        t_end: f64,
        is_report: bool,
        number: Option<&str>,
    ) -> Option<Attribution> {
        let is_number = !is_report && self.number_of_report(text, t_start, number.is_some());
        let of_report = self.report_number.take();
        self.report_number = if is_report {
            // (`5NN001` has its number already: a callsign after it is one)
            let glued = number.filter(|n| text.len() > 3 && text.ends_with(n));
            Some((t_end, glued.unwrap_or_default().to_string()))
        } else if is_number {
            Some((t_end, text.to_string()))
        } else {
            of_report
                .filter(|_| matches!(text, "NR" | "BK"))
                .map(|(_, was)| (t_end, was))
        };
        let after_report = std::mem::replace(&mut self.after_report, is_report);
        if !is_report {
            self.sent_to_called(number);
        }
        // (a `TU` in front of the answer belongs to it: `TU 5NN 15`)
        if let Some(c) = self.called.as_mut().filter(|c| !c.by_pause) {
            if text == "CQ" || text == "TU" && c.contact == Contact::Answered {
                c.contact = Contact::Over;
            }
        }
        let lead = self.bare_call.take();
        let lead_over = self.bare_call_over;
        let after_de = std::mem::replace(&mut self.after_de, text == "DE");
        let after_tu = std::mem::replace(&mut self.after_tu, text == "TU");
        let after_ack = std::mem::replace(&mut self.after_ack, matches!(text, "TU" | "R" | "QSL"));
        let call =
            !is_report && !is_number && valid_call(text) && !crate::words::is_call_lookalike(text);
        if text == "DE" {
            self.de_lead = lead.as_ref().map(|(l, _, _)| l.clone());
        }
        // rule 6: the addressed caller asks for a repeat
        if matches!(text, "AGN" | "?") && self.caller_pending(t_start) {
            self.asked_repeat = Some(t_end);
        }
        // the run station: the callsign after `CQ`, rule 5 (`TU <CALL>`), its renewal when heard again
        let tu_free = after_tu && !self.tu_answers(t_start);
        // (T38.20 step A2) a QSO begins with `CQ` or with a `TEST` that begins an over, and ends with `TU`: the readings of its
        // callsigns are compared only within it
        let test_first = self.run.test_would_open(text);
        if text == "CQ" || text == "TU" || test_first {
            self.qso_heard.clear();
            self.qso_overs.clear();
            self.qso_again.clear();
            self.qso_caller = None;
        }
        if call {
            self.count_spelling(text);
        }
        if is_report {
            self.run.report();
        }
        self.run
            .word(text, t_start, t_end, call, tu_free, self.over_no);
        if call {
            self.heard.retain(|(_, t)| t_start - t <= EXCHANGE_WINDOW_S);
            self.heard.push((text.to_string(), t_end));
        }
        // the sender named before holds for the next transmission only when it starts with the very same reading: a one-letter
        // reading is another station, which may be the one addressed by the run station (T38.20 CRA-1)
        if std::mem::take(&mut self.over_start)
            && !(call && self.named.as_ref().is_some_and(|(s, _)| s == text))
        {
            self.named = None;
        }
        let named = after_de && call;
        // the sender repeats its callsign right after naming it (`DE SP9ABC SP9ABC 5NN 14`): the same station,
        // not the one that was called; a long gap or a prosign in between makes it another over
        let repeats = !after_de
            && call
            && self.sender_end.is_some_and(|e| t_start - e <= REPEAT_GAP_S)
            && self
                .named
                .as_ref()
                .is_some_and(|(s, _)| same_station(s, text));
        // the sender named by `DE` holds for its own over only (L6-3): a later `CQ`, a `TU` or `R` that does not follow
        // the name at once, or a callsign that is not the named one (its repeat or its answer) begins another exchange
        let opens_another = match text {
            "CQ" => true,
            "TU" | "R" | "QSL" => self.sender_end.is_none(),
            _ => {
                !after_de
                    && call
                    && !repeats
                    && self
                        .named
                        .as_ref()
                        .is_some_and(|(s, _)| !same_station(s, text))
            }
        };
        if opens_another {
            self.named = None;
        }
        if named {
            self.named = Some((text.to_string(), t_end));
        }
        // `DE <call> R TU 5NN 15`: a run of `R`, `TU` and `QSL` right after the name keeps the sender (L8-a13)
        let acknowledges = matches!(text, "TU" | "R" | "QSL") && self.sender_end.is_some();
        self.sender_end = (named || repeats || acknowledges).then_some(t_end);
        if !after_de && !repeats && call {
            let doubled = lead.as_ref().is_some_and(|(l, t, _)| {
                t_start - t <= REPEAT_GAP_S && lead_over == self.over_no && same_station(l, text)
            });
            self.bare_call = Some((text.to_string(), t_end, doubled));
            self.bare_call_over = self.over_no;
        }
        let lead_apart = lead.as_ref().is_some_and(|(_, end, _)| {
            lead_over != self.over_no && t_start - end > PARAGRAPH_GAP_S
        });
        is_report.then(|| {
            let meant = number.map(meant);
            let attribution =
                self.attribute(t_start, lead, (after_ack, after_report), meant.as_deref());
            if number.is_some() {
                self.sent_to_called(number);
            }
            Attribution {
                lead_apart,
                ..attribution
            }
        })
    }

    /// Keeps the number (as received) of the report to the called station: the next report is told by it. With `None` that report had none.
    fn sent_to_called(&mut self, number: Option<&str>) {
        if std::mem::take(&mut self.to_called) {
            let called = self.called.as_mut().filter(|c| !c.by_pause);
            if let Some((c, n)) = called.zip(number) {
                c.sent = Some(meant(n));
            }
        }
    }

    /// The called station sent its report with its callsign `call` in front: that is how it is spelled from now on.
    fn answered_as(&mut self, call: &str) {
        self.called
            .take_if(|c| c.by_pause || !same_station(&c.call, call));
        if let Some(c) = self.called.as_mut() {
            c.contact = Contact::Answered;
            c.call = call.to_string();
        }
    }

    /// Whether the word `text` opens a QSO of the run station without a `CQ`: a `TEST` that begins an over (T38.20 step A1). The
    /// tracker counts such a QSO start as it counts a `CQ`; the word must be read before [`SenderRule::feed`] takes it.
    pub fn test_opens_qso(&self, call_word: bool, text: &str, t_start: f64) -> bool {
        call_word && self.run.test_window_pending() && !self.run.test_refused(text, t_start)
    }

    /// Counts one more hearing of the callsign reading `text` in the current QSO (bounded, see [`QSO_SPELLINGS_KEPT`]).
    fn count_spelling(&mut self, text: &str) {
        if let Some((_, n)) = self.qso_heard.iter_mut().find(|(c, _)| c == text) {
            *n = n.saturating_add(1);
        } else if self.qso_heard.len() < QSO_SPELLINGS_KEPT {
            self.qso_heard.push((text.to_string(), 1));
        }
        let first = self.qso_overs.iter().find(|(c, _)| c == text);
        match first.map(|(_, turn)| *turn) {
            Some(turn) if turn != self.turn_no => {
                if !self.read_again(text) {
                    self.qso_again.push(text.to_string());
                }
            }
            None if self.qso_overs.len() < QSO_SPELLINGS_KEPT => {
                self.qso_overs.push((text.to_string(), self.turn_no));
            }
            _ => {}
        }
    }

    /// How often the reading `text` was heard in the current QSO (0 when never).
    fn spelling_count(&self, text: &str) -> u32 {
        self.qso_heard
            .iter()
            .find(|(c, _)| c == text)
            .map_or(0, |(_, n)| *n)
    }

    /// Whether the callsign was read as `call`, letter by letter, in more than one transmission of the current QSO (T67.46a).
    pub(crate) fn read_again(&self, call: &str) -> bool {
        self.qso_again.iter().any(|c| c == call)
    }

    /// The sender the rule gives the run station (`run`, its callsign now) when the text names `s`: a reading one letter off is the
    /// same station, so the area keeps the run station's spelling (T38.20 step A2). The spelling heard oftener in this QSO wins;
    /// a tie keeps the first (`run`). The winning spelling then also becomes the run station's, so the area does not change its
    /// callsign inside the QSO.
    fn settle_run(&mut self, s: String, run: Option<&str>) -> String {
        let Some(r) = run else {
            return s;
        };
        // the operator's own callsign is never merged with another station (a `/Q` after `SP9XYZ/P` is another station)
        if !near_station(r, &s) || self.is_own(r) || self.is_own(&s) {
            return s;
        }
        if self.spelling_count(&s) >= self.spelling_count(r) + SPELLING_SWITCH_MARGIN {
            self.run.respell(&s);
            s
        } else {
            r.to_string()
        }
    }

    /// The sender the rule gives a caller `s`: a reading one letter off the caller of this QSO is the same caller, so the caller keeps
    /// the spelling of this QSO (the one heard first, unless the other was heard oftener; T38.20 step A2). The caller never takes
    /// the run station's callsign: a caller one letter off the run station stays a caller (see [`SenderRule::attribute`]).
    ///
    /// The position of the caller closes when the run station addresses another callsign (rule 3) and after
    /// [`EXCHANGE_WINDOW_S`] without a new assignment; a caller who was addressed (`by_address`) is never merged with the caller
    /// of the QSO, because the run station's address is the evidence that it is another station (T38.20 CRA-1).
    fn settle_caller(&mut self, s: String, t: f64, by_address: bool) -> String {
        let settled = match self.qso_caller.clone() {
            Some((x, tx))
                if !by_address
                    && t - tx <= EXCHANGE_WINDOW_S
                    && near_station(&x, &s)
                    && !self.is_own(&x)
                    && !self.is_own(&s) =>
            {
                if self.spelling_count(&s) >= self.spelling_count(&x) + SPELLING_SWITCH_MARGIN {
                    s
                } else {
                    x
                }
            }
            _ => s,
        };
        self.qso_caller = Some((settled.clone(), t));
        settled
    }

    /// Whether `call` is the operator's own callsign (as [`is_operator_call`] reads it).
    fn is_own(&self, call: &str) -> bool {
        self.run.own().is_some_and(|o| is_operator_call(o, call))
    }

    /// A caller answered the station before (rule 3) and its answer is still expected.
    fn caller_pending(&self, t: f64) -> bool {
        self.called
            .as_ref()
            .is_some_and(|c| c.contact == Contact::Awaited && c.in_time(t))
    }

    /// Whether a `TU` at `t` answers a caller (rule 5): its report is expected, and no other one came since the caller was called.
    fn tu_answers(&self, t: f64) -> bool {
        self.caller_pending(t) && self.called.as_ref().is_some_and(|c| !c.passed)
    }

    /// The called station, while a report at `t` may be its own (rule 4).
    fn expected(&self, t: f64) -> Option<&Called> {
        self.called
            .as_ref()
            .filter(|c| c.contact != Contact::Over && c.in_time(t))
    }

    /// Whether `zone` is a CQ zone of the country of `call`; `None` when that is not known.
    fn fits(&self, call: &str, zone: &str) -> Option<bool> {
        let zones = self.zones.as_ref()?.allowed_zones(call)?;
        Some(zones.contains(&zone.parse().ok()?))
    }

    /// Whether `<call> <call> <report>` at `t` is the report of `call` itself (rule 7) and not the CQ station's to it.
    fn own_report(&self, call: &str, cq: Option<&str>, number: Option<&str>, t: f64) -> bool {
        let Some(cq) = cq.filter(|_| !self.frozen) else {
            return true;
        };
        // it corrects its callsign, or its zone is not one of the CQ station's
        self.expected(t)
            .is_some_and(|c| same_station(&c.call, call))
            || number.is_some_and(|n| {
                self.fits(call, n) == Some(true) && self.fits(cq, n) == Some(false)
            })
    }

    /// Whether the number tells whose the next report is after the one sent to the called station `c` (rule 4), and not the pause or that the operator runs.
    fn number_tells(&self, c: &Called, cq: Option<&str>) -> bool {
        let first_of_later_over = c.contact == Contact::Awaited && c.over != self.over_no;
        !first_of_later_over && !c.by_pause && !cq.is_some_and(|cq| self.is_own(cq))
    }

    /// Whose the next report is after the one sent to the called station `c`, with the callsign of the CQ station `cq` in front of it or none (rule 4).
    fn whose(
        &self,
        c: &Called,
        cq: Option<&str>,
        number: Option<&str>,
        after_report: bool,
    ) -> Whose {
        let same_over = c.over == self.over_no;
        match (c.sent.as_deref(), number) {
            _ if !self.number_tells(c, cq) => {
                if c.by_pause && same_over {
                    Whose::Unknown
                } else {
                    Whose::Called
                }
            }
            (Some(sent), Some(n)) if sent == n => match self.fits(&c.call, n) {
                Some(true) => Whose::Called,
                _ => Whose::Run,
            },
            // `5NN 5NN 14` is one report, and with no number there is nothing to tell the two by
            (None, n) if same_over && (after_report || n.is_none()) => Whose::Unknown,
            _ => Whose::Called,
        }
    }

    fn attribute(
        &mut self,
        t_start: f64,
        lead: Option<(String, f64, bool)>,
        (after_ack, after_report): (bool, bool),
        number: Option<&str>,
    ) -> Attribution {
        self.to_called = false;
        // (T38.11) the operator was sent a report in front of this one (see `to_operator`), and this one is no later than the window
        let to_operator = self
            .to_operator
            .take()
            .filter(|t| t_start - t <= EXCHANGE_WINDOW_S);
        let mut sender = self
            .named
            .as_ref()
            .filter(|(_, t)| t_start - t <= EXCHANGE_WINDOW_S)
            .map(|(s, _)| s.clone());
        let lead_call = lead.as_ref().map(|(l, _, _)| l.clone());
        // (a reading one letter off the sender is another station: the run station addressed it, T38.20 CRA-1)
        let answers = lead.as_ref().is_some_and(|(l, t, _)| {
            t_start - t <= EXCHANGE_WINDOW_S
                && sender
                    .as_ref()
                    .is_some_and(|f| same_station(f, l) && !near_station(f, l))
        });
        if answers {
            sender = None;
            self.named = None;
        }
        let mut addressee = None;
        // rule 6: the repeat that was asked for is the run station's; a report takes the ask once
        let asked = self
            .asked_repeat
            .take()
            .is_some_and(|t0| t_start >= t0 && t_start - t0 <= ADDRESSEE_MEMORY_S);
        let bare = lead.is_none();
        let mut evidence = if sender.is_some() {
            Evidence::Named
        } else {
            Evidence::None
        };
        if sender.is_none() {
            let cq = self.run.station(t_start).map(str::to_string);
            let run_evidence = self.run.evidence(t_start).unwrap_or(Evidence::None);
            let is_cq = |l: &str| cq.as_deref().is_some_and(|c| same_station(c, l));
            match lead {
                // (T38.11) the operator's own callsign sent twice in front of the report is the callsign the report is sent to, not
                // its sender: the station that runs answers the operator (`SP9XYZ`, `SP9XYZ 5NN 14`); rule 3 takes it as addressee
                Some((l, _, true))
                    if !is_cq(&l)
                        && !self.is_own(&l)
                        && self.own_report(&l, cq.as_deref(), number, t_start) =>
                {
                    // a caller sends his own callsign twice before his exchange (a busted call corrected): he is the sender
                    self.answered_as(&l);
                    sender = Some(l);
                    evidence = Evidence::Doubled;
                }
                // `S52AB 5NN 14`, `S52AB 5NN 15`: the called station sends its callsign and another number than it got (with no CQ station known S52AB may
                // be the CQ station itself, which was sent the first of the two)
                Some((l, _, _))
                    if cq.is_some()
                        && !is_cq(&l)
                        && number.is_some()
                        && self.expected(t_start).is_some_and(|c| {
                            same_station(&c.call, &l)
                                && c.sent.is_some()
                                && c.sent.as_deref() != number
                        }) =>
                {
                    self.answered_as(&l);
                    sender = Some(l);
                    evidence = Evidence::Addressee;
                }
                Some((l, _, _)) if !is_cq(&l) => {
                    // the CQ station answers a caller; the caller is known the better the oftener he was heard
                    let twice = self
                        .heard
                        .iter()
                        .filter(|(c, t)| t_start - t <= EXCHANGE_WINDOW_S && same_station(c, &l))
                        .count()
                        >= 2;
                    self.called = Some(Called {
                        call: l.clone(),
                        t: t_start,
                        twice,
                        over: self.over_no,
                        sent: None,
                        contact: Contact::Awaited,
                        by_pause: self.frozen || self.is_own(&l),
                        passed: false,
                    });
                    self.to_called = true;
                    // the caller of the QSO so far is closed: the run station addressed another station (T38.20 CRA-1)
                    self.qso_caller = None;
                    // (T38.11) a report to the operator: an acknowledgement and a bare report after it are his own over
                    if self.is_own(&l) {
                        self.to_operator = Some(t_start);
                    }
                    addressee = Some(l);
                    sender = cq;
                    evidence = run_evidence;
                }
                _ if asked && bare && !after_ack && cq.is_some() => {
                    // the run station repeats its report after `AGN` (rule 6); the caller is still waited for. Who said `AGN` is
                    // a guess (the run station asks just as often as the caller), so the attribution is weak: no warning (RC-2)
                    self.to_called = true;
                    sender = cq;
                    evidence = if run_evidence == Evidence::RunStale {
                        run_evidence
                    } else {
                        Evidence::RunAgn
                    };
                }
                // (T38.11) the operator's own over after `TU`, `R` or `QSL` in the same over: `SP9XYZ 5NN 14` and then `TU 5NN 15`
                // is his answer, not a caller's exchange merged into the run station's (its field would be an alternative)
                _ if bare && after_ack && to_operator.is_some() => {
                    sender = self.run.own().map(str::to_string);
                }
                _ => {
                    // the called station sends its exchange, or the CQ station repeats its own
                    let whose = self.expected(t_start).map_or(Whose::Unknown, |c| {
                        self.whose(c, cq.as_deref(), number, after_report)
                    });
                    if let Some(c) = self.called.as_mut().filter(|_| whose != Whose::Called) {
                        c.passed = true;
                    }
                    match (whose, self.called.as_mut()) {
                        (Whose::Called, Some(c)) => {
                            c.contact = Contact::Answered;
                            sender = Some(c.call.clone());
                            evidence = if c.twice {
                                Evidence::Addressee
                            } else {
                                Evidence::AddresseeOnce
                            };
                        }
                        (Whose::Run, _) => {
                            sender = cq;
                            evidence = run_evidence;
                        }
                        // (the number after `5NN 5NN` is the one the called station got)
                        _ => self.to_called = after_report,
                    }
                    self.called.take_if(|c| c.by_pause);
                }
            }
        } else if let Some((l, _, _)) = lead {
            addressee = Some(l);
        }
        let run = self.run.station(t_start).map(str::to_string);
        // the run station is the sender one letter off it only when the text names it after `DE` (T38.20 step A2); a caller
        // one letter off the run station, given by the order of the overs (addressed, or sent twice), stays a caller
        // (`DL1ABC DE DL1ABD`: the station before `DE` is the run station, so the one after it answers it)
        let named_by_run_lead = self
            .de_lead
            .as_deref()
            .zip(run.as_deref())
            .is_some_and(|(l, r)| same_station(l, r));
        let role = match &sender {
            None => Role::Unknown,
            Some(s)
                if run.as_deref().is_some_and(|r| {
                    same_station(r, s)
                        && (!near_station(r, s)
                            || (evidence == Evidence::Named && !named_by_run_lead))
                }) =>
            {
                Role::Run
            }
            Some(_) => Role::Caller,
        };
        let sender = match (sender, role) {
            (Some(s), Role::Run) => Some(self.settle_run(s, run.as_deref())),
            (Some(s), _) => {
                let by_address = matches!(evidence, Evidence::Addressee | Evidence::AddresseeOnce);
                Some(self.settle_caller(s, t_start, by_address))
            }
            (None, _) => None,
        };
        Attribution {
            sender,
            addressee,
            answers,
            lead: lead_call,
            lead_apart: false,
            evidence,
            role,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchange::{cut_number, is_report};
    use cw_core::rng::{mix, Rng};

    fn feed(r: &mut SenderRule, t: f64, text: &str, report: bool) -> Option<Attribution> {
        r.feed(text, t, t + 0.3, report)
    }

    #[test]
    fn the_cq_station_sends_to_a_caller_and_the_caller_answers() {
        let mut r = SenderRule::new();
        for (i, w) in ["CQ", "TEST", "DL1ABC", "TEST"].iter().enumerate() {
            feed(&mut r, i as f64, w, false);
        }
        feed(&mut r, 10.0, "S52AB", false);
        let a = feed(&mut r, 11.0, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("DL1ABC"));
        assert_eq!(a.addressee.as_deref(), Some("S52AB"));
        // `TU 5NN`: the caller answers, in his own over
        r.new_over();
        feed(&mut r, 14.0, "TU", false);
        let b = feed(&mut r, 15.0, "5NN", true).expect("a report");
        assert_eq!(b.sender.as_deref(), Some("S52AB"));
        // and is forgotten
        feed(&mut r, 16.0, "TU", false);
        assert_eq!(feed(&mut r, 17.0, "5NN", true).unwrap().sender, None);
    }

    #[test]
    fn the_callsign_after_de_is_the_sender_and_its_repeat_needs_no_gap() {
        let mut r = SenderRule::new();
        for (i, w) in ["W1AW", "DE", "DL1XYZ", "DL1XYZ"].iter().enumerate() {
            feed(&mut r, 1.0 + 0.5 * i as f64, w, false);
        }
        let a = feed(&mut r, 3.0, "599", true).unwrap();
        assert_eq!(a.sender.as_deref(), Some("DL1XYZ"));
        assert!(!a.answers);
        assert_eq!(
            a.addressee, None,
            "the repeat is not the station that was called"
        );
    }

    #[test]
    fn a_late_repeat_or_one_after_a_prosign_is_the_answer_of_the_other_station() {
        for prosign in [false, true] {
            let mut r = SenderRule::new();
            for (i, w) in ["W1AW", "DE", "DL1XYZ"].iter().enumerate() {
                feed(&mut r, 1.0 + 0.4 * i as f64, w, false);
            }
            if prosign {
                r.prosign();
            }
            // 0.4 s after the sender with a prosign, 5 s later without one
            let t = if prosign { 2.0 } else { 7.0 };
            feed(&mut r, t, "DL1XYZ", false);
            let a = feed(&mut r, t + 1.0, "599", true).unwrap();
            assert!(a.answers, "prosign {prosign}: {a:?}");
            assert_eq!(a.sender, None);
            assert_eq!(a.addressee.as_deref(), Some("DL1XYZ"));
        }
    }

    #[test]
    fn nothing_to_attribute_means_no_sender() {
        let mut r = SenderRule::new();
        feed(&mut r, 0.0, "DL1XYZ", false);
        assert_eq!(feed(&mut r, 1.0, "5NN", true).unwrap().sender, None);
        // the addressee is too old
        let mut r = SenderRule::new();
        for (i, w) in ["CQ", "SP9ABC"].iter().enumerate() {
            feed(&mut r, i as f64, w, false);
        }
        feed(&mut r, 10.0, "DL1XYZ", false);
        feed(&mut r, 11.0, "5NN", true);
        let late = 11.0 + ADDRESSEE_MEMORY_S + 1.0;
        assert_eq!(feed(&mut r, late, "5NN", true).unwrap().sender, None);
        // the CQ station is too old
        feed(&mut r, 20.0 + CQ_CALL_MEMORY_S, "DK1AB", false);
        let a = feed(&mut r, 21.0 + CQ_CALL_MEMORY_S, "5NN", true).unwrap();
        assert_eq!(a.sender, None);
    }

    #[test]
    fn de_after_cq_names_the_cq_station_and_other_de_do_not() {
        let mut r = SenderRule::new();
        for (i, w) in ["CQ", "CQ", "DE", "SP9ABC"].iter().enumerate() {
            feed(&mut r, i as f64, w, false);
        }
        feed(&mut r, 10.0, "DL1XYZ", false);
        assert_eq!(
            feed(&mut r, 11.0, "5NN", true).unwrap().sender.as_deref(),
            Some("SP9ABC")
        );
    }

    #[test]
    fn the_sender_named_by_de_does_not_stay_the_sender_in_the_next_qso() {
        // `TU DE DL1ABC`, then the next caller and its exchange (L6-3)
        let mut r = SenderRule::new();
        for (i, w) in ["CQ", "TEST", "DL1ABC"].iter().enumerate() {
            feed(&mut r, i as f64, w, false);
        }
        for (t, w) in [(5.0, "TU"), (5.4, "DE"), (5.8, "DL1ABC"), (7.0, "OK1AA")] {
            feed(&mut r, t, w, false);
        }
        let a = feed(&mut r, 9.0, "5NN", true).unwrap();
        assert_eq!(
            a.sender.as_deref(),
            Some("DL1ABC"),
            "the CQ station sends to OK1AA"
        );
        assert_eq!(a.addressee.as_deref(), Some("OK1AA"));
        r.new_over();
        feed(&mut r, 12.0, "TU", false);
        let b = feed(&mut r, 12.5, "5NN", true).unwrap();
        assert_eq!(
            b.sender.as_deref(),
            Some("OK1AA"),
            "the caller answers, not the old DE"
        );
        // the second probe: `SP9ABC DE DL1XYZ 5NN 14`, then the next QSO's `OK1AA 5NN 15`
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "SP9ABC"), (0.5, "DE"), (1.0, "DL1XYZ")] {
            feed(&mut r, t, w, false);
        }
        assert_eq!(
            feed(&mut r, 2.0, "5NN", true).unwrap().sender.as_deref(),
            Some("DL1XYZ")
        );
        feed(&mut r, 10.0, "OK1AA", false);
        assert_eq!(
            feed(&mut r, 11.0, "5NN", true).unwrap().sender,
            None,
            "DL1XYZ was not the CQ station"
        );
        // a new CQ ends it too, and `DE S52AB R 5NN` keeps its sender
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "DL1ABC"), (0.4, "DE"), (0.8, "S52AB"), (1.2, "R")] {
            feed(&mut r, t, w, false);
        }
        assert_eq!(
            feed(&mut r, 2.0, "5NN", true).unwrap().sender.as_deref(),
            Some("S52AB")
        );
        feed(&mut r, 3.0, "CQ", false);
        assert_eq!(feed(&mut r, 4.0, "5NN", true).unwrap().sender, None);
    }

    #[test]
    fn the_sender_named_by_de_does_not_hold_for_the_next_transmission() {
        // `SP9ABC DE DL1XYZ 5NN 14`, then the other station's bare `5NN 15` (L7-3)
        for tail in [&["5NN"][..], &["5NN", "TU"][..]] {
            let mut r = SenderRule::new();
            for (t, w) in [(0.0, "SP9ABC"), (0.5, "DE"), (1.0, "DL1XYZ")] {
                feed(&mut r, t, w, false);
            }
            assert_eq!(
                feed(&mut r, 2.0, "5NN", true).unwrap().sender.as_deref(),
                Some("DL1XYZ")
            );
            r.new_over();
            let a = feed(&mut r, 8.0, tail[0], true).unwrap();
            assert_eq!(a.sender, None, "not DL1XYZ again: {tail:?}");
        }
        // a transmission that starts with the named callsign is the other station's answer (rule 2), as before
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "SP9ABC"), (0.5, "DE"), (1.0, "DL1XYZ")] {
            feed(&mut r, t, w, false);
        }
        r.new_over();
        feed(&mut r, 8.0, "DL1XYZ", false);
        let a = feed(&mut r, 9.0, "5NN", true).unwrap();
        assert!(a.answers, "{a:?}");
    }

    #[test]
    fn the_cq_station_is_remembered_for_a_limited_time_and_not_before_it_was_heard() {
        let mut r = SenderRule::new();
        assert_eq!(r.cq_station(0.0), None);
        for (t, w) in [(10.0, "CQ"), (10.5, "TEST"), (11.0, "DL1ABC")] {
            r.feed(w, t, t, false);
        }
        assert_eq!(r.cq_station(12.0), Some("DL1ABC"));
        assert_eq!(r.cq_station(5.0), None, "before the CQ");
        assert_eq!(r.cq_station(11.0 + CQ_CALL_MEMORY_S - 1.0), Some("DL1ABC"));
        assert_eq!(r.cq_station(11.0 + CQ_CALL_MEMORY_S + 1.0), None, "too old");
    }

    #[test]
    fn a_cq_at_the_end_of_an_over_or_without_a_callsign_names_nobody() {
        // L8-a4: `TU DL1ABC CQ`, the next over's caller is not the CQ station
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")] {
            feed(&mut r, t, w, false);
        }
        for (t, w) in [(5.0, "TU"), (5.5, "DL1ABC"), (6.0, "CQ")] {
            feed(&mut r, t, w, false);
        }
        r.new_over();
        feed(&mut r, 12.0, "S52AB", false);
        assert_eq!(
            r.cq_station(13.0),
            Some("DL1ABC"),
            "S52AB is not the CQ station"
        );
        // a CQ whose callsign was lost: the next callsign, seconds later, is not taken either
        let mut r = SenderRule::new();
        feed(&mut r, 0.0, "CQ", false);
        feed(&mut r, 0.5, "TEST", false);
        feed(&mut r, 20.0, "S52AB", false);
        assert_eq!(r.cq_station(21.0), None);
    }

    #[test]
    fn the_cq_station_is_renewed_when_heard_and_dropped_after_the_memory() {
        // L8-a3: a runner who sends `TU DL1ABC` stays the CQ station; a retune forgets it
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")] {
            feed(&mut r, t, w, false);
        }
        let mut t = 1.0;
        for _ in 0..5 {
            t += CQ_CALL_MEMORY_S - 10.0;
            feed(&mut r, t, "DL1ABC", false);
        }
        assert_eq!(r.cq_station(t + 5.0), Some("DL1ABC"), "{t}");
        assert_eq!(r.cq_station(t + CQ_CALL_MEMORY_S + 1.0), None);
        r.reset();
        assert_eq!(r.cq_station(t + 5.0), None);
    }

    #[test]
    fn a_caller_that_sends_his_callsign_twice_is_the_sender_of_the_report() {
        // L8-d2
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC"), (5.0, "OK1ABD")] {
            feed(&mut r, t, w, false);
        }
        let a = feed(&mut r, 6.0, "5NN", true).unwrap();
        assert_eq!(a.sender.as_deref(), Some("DL1ABC"));
        assert_eq!(a.lead.as_deref(), Some("OK1ABD"));
        feed(&mut r, 9.0, "OK1ABC", false);
        feed(&mut r, 9.5, "OK1ABC", false);
        let b = feed(&mut r, 10.0, "5NN", true).unwrap();
        assert_eq!(b.sender.as_deref(), Some("OK1ABC"));
        assert_eq!(b.addressee, None);
        // and a caller that reads the CQ station with one character wrong is still the CQ station's answer (L8-a10)
        feed(&mut r, 20.0, "S52AB", false);
        feed(&mut r, 21.0, "5NN", true);
        r.new_over();
        feed(&mut r, 24.0, "DL1AB", false);
        let c = feed(&mut r, 25.0, "5NN", true).unwrap();
        assert_eq!(
            c.sender.as_deref(),
            Some("S52AB"),
            "the caller answers: {c:?}"
        );
    }

    #[test]
    fn r_and_tu_right_after_the_name_keep_the_sender() {
        // L8-a13: `DE S52AB R TU 5NN 15`
        let mut r = SenderRule::new();
        for (t, w) in [
            (0.0, "DL1ABC"),
            (0.4, "DE"),
            (0.8, "S52AB"),
            (1.2, "R"),
            (1.5, "TU"),
        ] {
            feed(&mut r, t, w, false);
        }
        assert_eq!(
            feed(&mut r, 2.0, "5NN", true).unwrap().sender.as_deref(),
            Some("S52AB")
        );
    }

    #[test]
    fn tu_with_a_callsign_in_two_overs_names_the_run_station() {
        // short round after loop 8, rule 5: no CQ heard; the same callsign after `TU` in two separate overs
        let mut r = SenderRule::new();
        feed(&mut r, 0.0, "TU", false);
        feed(&mut r, 0.5, "DL1ABC", false);
        assert_eq!(r.cq_station(1.0), None, "one over is not enough");
        assert!(!r.cq_station_by_tu(1.0));
        r.new_over();
        feed(&mut r, 20.0, "TU", false);
        feed(&mut r, 20.5, "DL1ABC", false);
        assert_eq!(r.cq_station(21.0), Some("DL1ABC"));
        assert!(r.cq_station_by_tu(21.0));
        // the memory of a CQ station applies: 120 s without its callsign, it is forgotten
        assert_eq!(r.cq_station(20.5 + CQ_CALL_MEMORY_S + 1.0), None);
        // a retune forgets it
        r.reset();
        assert_eq!(r.cq_station(21.0), None);
        assert!(!r.cq_station_by_tu(21.0));
    }

    #[test]
    fn tu_with_a_callsign_twice_in_one_over_is_not_enough() {
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "TU"), (0.5, "DL1ABC"), (1.0, "TU"), (1.5, "DL1ABC")] {
            feed(&mut r, t, w, false);
        }
        assert_eq!(r.cq_station(2.0), None);
        // a different callsign in the second over starts its own count
        r.new_over();
        for (t, w) in [(20.0, "TU"), (20.5, "OK1ABD")] {
            feed(&mut r, t, w, false);
        }
        assert_eq!(r.cq_station(21.0), None);
    }

    #[test]
    fn tu_that_answers_a_caller_is_not_taken_for_the_run_station() {
        // no CQ heard: `S52AB 5NN 15` makes S52AB the caller; its `TU` answer names no station, and a later `TU DL1ABC`
        // while the caller is still expected is not counted either
        let mut r = SenderRule::new();
        feed(&mut r, 0.0, "S52AB", false);
        feed(&mut r, 1.0, "5NN", true);
        r.new_over();
        feed(&mut r, 5.0, "TU", false);
        feed(&mut r, 5.5, "DL1ABC", false);
        r.new_over();
        feed(&mut r, 20.0, "TU", false);
        feed(&mut r, 20.5, "DL1ABC", false);
        assert_eq!(r.cq_station(21.0), None, "a caller was pending");
    }

    #[test]
    fn the_repeat_of_the_run_station_after_agn_is_not_the_callers() {
        // L8-a6: `CQ TEST DL1ABC`, `S52AB`, `S52AB 5NN 14`, the caller's `AGN`, then the run station's bare repeat
        let run = |agn: bool, late: bool| {
            let mut r = SenderRule::new();
            for (t, w) in [(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC"), (5.0, "S52AB")] {
                feed(&mut r, t, w, false);
            }
            feed(&mut r, 6.0, "5NN", true);
            if agn {
                feed(&mut r, 9.0, "AGN", false);
            }
            r.new_over();
            let t = if late {
                9.0 + ADDRESSEE_MEMORY_S + 1.0
            } else {
                12.0
            };
            let a = feed(&mut r, t, "5NN", true).unwrap();
            // the caller's own exchange comes next, if he is still waited for
            r.new_over();
            feed(&mut r, t + 5.0, "TU", false);
            let b = feed(&mut r, t + 5.5, "5NN", true).unwrap();
            (a, b)
        };
        let (a, b) = run(true, false);
        assert_eq!(a.sender.as_deref(), Some("DL1ABC"), "{a:?}");
        // who said `AGN` is a guess: the attribution has its own weak evidence (R5, RC-2)
        assert_eq!((a.role, a.evidence), (Role::Run, Evidence::RunAgn));
        assert!(!a.evidence.is_strong());
        assert_eq!(
            b.sender.as_deref(),
            Some("S52AB"),
            "the caller is still waited for"
        );
        // without the `AGN` the bare report is the caller's exchange, as before
        assert_eq!(run(false, false).0.sender.as_deref(), Some("S52AB"));
        // too late after the `AGN`: neither the repeat nor the caller (whose memory is over too) is named
        assert_eq!(run(true, true).0.sender, None);
    }

    #[test]
    fn agn_without_an_addressed_caller_changes_nothing() {
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC"), (3.0, "AGN")] {
            feed(&mut r, t, w, false);
        }
        r.new_over();
        assert_eq!(feed(&mut r, 6.0, "5NN", true).unwrap().sender, None);
    }

    #[test]
    fn same_station_allows_one_wrong_or_missing_character() {
        assert!(same_station("DL1XYZ", "DL1XYZ"));
        assert!(same_station("DL1XYZ", "DL1XY"));
        assert!(same_station("DL1XYZ", "DL1XQZ"));
        assert!(!same_station("DL1XYZ", "SP9ABC"));
    }

    #[test]
    fn the_operator_call_is_the_same_with_or_without_a_portable_suffix() {
        assert_eq!(without_portable_suffix("SP9XYZ/P"), "SP9XYZ");
        assert_eq!(without_portable_suffix("SP9XYZ/M"), "SP9XYZ");
        assert_eq!(without_portable_suffix("SP9XYZ"), "SP9XYZ");
        assert_eq!(
            without_portable_suffix("DL/SP9XYZ"),
            "DL/SP9XYZ",
            "a prefix is not a suffix"
        );
        for (own, heard) in [
            ("SP9XYZ/P", "SP9XYZ"),
            ("SP9XYZ", "SP9XYZ/M"),
            ("SP9XYZ/P", "SP9XYZ/M"),
            ("SP9XYZ", "SP9XYZ"),
        ] {
            assert!(is_operator_call(own, heard), "{own} / {heard}");
        }
        for (own, heard) in [
            ("SP9XYZ/P", "DL1ABC"),
            ("SP9XYZ", "SP9ABC/P"),
            ("SP9XYZ", "DL1ABC"),
        ] {
            assert!(!is_operator_call(own, heard), "{own} / {heard}");
        }
    }

    #[test]
    fn the_operators_own_call_sent_twice_is_the_addressee_and_a_foreign_one_is_the_sender() {
        // T38.11: `SP9XYZ SP9XYZ 5NN 14` answered by the station that ran: the operator is the addressee, nobody is named as sender
        let mut r = SenderRule::new();
        r.set_own_call(Some("SP9XYZ"));
        feed(&mut r, 1.0, "SP9XYZ", false);
        feed(&mut r, 1.6, "SP9XYZ", false);
        let a = feed(&mut r, 2.2, "5NN", true).expect("a report");
        assert_eq!(a.sender, None, "{a:?}");
        assert_eq!(a.addressee.as_deref(), Some("SP9XYZ"), "{a:?}");
        assert_ne!(a.evidence, Evidence::Doubled, "{a:?}");
        // control: a foreign callsign sent twice before the report is the caller and its sender
        let mut r = SenderRule::new();
        r.set_own_call(Some("SP9XYZ"));
        feed(&mut r, 1.0, "OK1ABC", false);
        feed(&mut r, 1.6, "OK1ABC", false);
        let a = feed(&mut r, 2.2, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("OK1ABC"), "{a:?}");
        assert_eq!(a.evidence, Evidence::Doubled, "{a:?}");
    }

    #[test]
    fn the_operators_own_over_after_an_ack_is_his_and_not_the_run_stations_repeat() {
        // T38.11: `SP9XYZ 5NN 14` is sent to the operator (the CQ station is not known); `TU 5NN 15` in the same over is his own
        let mut r = SenderRule::new();
        r.set_own_call(Some("SP9XYZ"));
        feed(&mut r, 3.4, "SP9XYZ", false);
        let a = feed(&mut r, 5.0, "5NN", true).expect("a report");
        assert_eq!(a.addressee.as_deref(), Some("SP9XYZ"), "{a:?}");
        feed(&mut r, 6.0, "TU", false);
        let b = feed(&mut r, 6.5, "5NN", true).expect("a report");
        assert_eq!(
            b.sender.as_deref(),
            Some("SP9XYZ"),
            "the operator's own over: {b:?}"
        );
        assert_eq!(b.addressee, None, "{b:?}");
        // the operator's over is taken once: a later acknowledged report with no callsign is nobody's again
        feed(&mut r, 9.0, "TU", false);
        assert_eq!(feed(&mut r, 9.5, "5NN", true).unwrap().sender, None);
        // and a report that is not acknowledged in the same over stays nobody's
        let mut r = SenderRule::new();
        r.set_own_call(Some("SP9XYZ"));
        feed(&mut r, 3.4, "SP9XYZ", false);
        feed(&mut r, 5.0, "5NN", true);
        assert_eq!(feed(&mut r, 6.5, "5NN", true).unwrap().sender, None);
    }

    #[test]
    fn set_own_call_is_upper_case_trimmed_and_empty_is_none() {
        let mut r = SenderRule::new();
        assert_eq!(r.run.own(), None);
        r.set_own_call(Some(" sp9xyz/p "));
        assert_eq!(r.run.own(), Some("SP9XYZ/P"));
        r.set_own_call(Some("   "));
        assert_eq!(r.run.own(), None);
        r.set_own_call(Some("SP9XYZ"));
        r.set_own_call(None);
        assert_eq!(r.run.own(), None);
    }

    #[test]
    fn reset_forgets_the_run_station_but_keeps_the_own_call() {
        let mut r = SenderRule::new();
        r.set_own_call(Some("sp9xyz"));
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")] {
            feed(&mut r, t, w, false);
        }
        assert_eq!(r.cq_station(2.0), Some("DL1ABC"));
        r.reset();
        assert_eq!(r.cq_station(2.0), None);
        assert_eq!(r.run.own(), Some("SP9XYZ"));
    }

    #[test]
    fn a_lower_case_own_call_keeps_the_operator_out_of_a_cq_window_across_an_over() {
        // the control first: the window of `CQ TEST` takes a caller over a 1.9 s pause
        let mut r = SenderRule::new();
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST")] {
            feed(&mut r, t, w, false);
        }
        r.new_over_after(1.9);
        feed(&mut r, 2.4, "DL1ABC", false);
        assert_eq!(r.cq_station(3.0), Some("DL1ABC"));
        // the same with the operator's own call in lower case with its suffix: he is not the run station
        let mut r = SenderRule::new();
        r.set_own_call(Some("sp9xyz/p"));
        for (t, w) in [(0.0, "CQ"), (0.5, "TEST")] {
            feed(&mut r, t, w, false);
        }
        r.new_over_after(1.9);
        feed(&mut r, 2.4, "SP9XYZ", false);
        assert_eq!(r.cq_station(3.0), None);
    }

    /// Feeds `(t, word)` pairs, one word each, the callsign words as callsigns (the report words as reports).
    fn words(r: &mut SenderRule, list: &[(f64, &str)]) {
        for (t, w) in list {
            let report = matches!(*w, "5NN" | "599" | "14" | "15");
            feed(r, *t, w, report);
        }
    }

    #[test]
    fn a_test_that_begins_an_over_opens_the_run_station_as_a_cq_does() {
        // T38.20 step A1: `TEST DL1ABC` is `CQ TEST DL1ABC` without the `CQ`; the callsign after it runs
        let mut cq = SenderRule::new();
        words(&mut cq, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        let mut test = SenderRule::new();
        words(&mut test, &[(0.0, "TEST")]);
        assert!(
            test.test_opens_qso(true, "DL1ABC", 0.5),
            "a callsign after a TEST at the start of the stream opens the QSO"
        );
        assert!(
            !test.test_opens_qso(false, "TEST", 0.5),
            "a word that is no callsign opens nothing"
        );
        words(&mut test, &[(0.5, "DL1ABC")]);
        assert_eq!(test.cq_station(2.0), Some("DL1ABC"));
        assert_eq!(
            test.cq_station(2.0),
            cq.cq_station(2.0),
            "the same station as with CQ"
        );
        assert_eq!(
            test.run.evidence(2.0),
            cq.run.evidence(2.0),
            "the same evidence as with CQ"
        );
    }

    #[test]
    fn a_test_after_a_callsign_or_within_an_over_is_no_cq() {
        // `SP9XYZ TEST`: the TEST follows a callsign, so it is not the start of the over (it keeps its own rule)
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "SP9XYZ"), (0.5, "TEST")]);
        assert!(!r.test_opens_qso(true, "S52AB", 0.5));
        assert_eq!(r.cq_station(1.0), None);
        // a `TEST` that begins an over and ends it, then a callsign in the next over, names nobody (as a trailing `CQ` does)
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "TEST")]);
        r.new_over_after(f64::INFINITY);
        words(&mut r, &[(12.0, "DL1ABC")]);
        assert_eq!(r.cq_station(13.0), None);
    }

    #[test]
    fn one_letter_off_the_run_station_after_de_is_the_run_station() {
        // `S52AB DE DL1ABD`: the station before DE is not the run station, so the one named after DE is the run station's reading
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        feed(&mut r, 6.0, "S52AB", false);
        feed(&mut r, 6.5, "DE", false);
        feed(&mut r, 7.0, "DL1ABD", false);
        let a = feed(&mut r, 7.5, "5NN", true).expect("a report");
        assert_eq!(
            a.sender.as_deref(),
            Some("DL1ABC"),
            "one letter off, heard once: the spelling heard first stays"
        );
        assert_eq!(a.role, Role::Run);
        assert_eq!(
            r.cq_station(8.0),
            Some("DL1ABC"),
            "the run station keeps its spelling"
        );
    }

    #[test]
    fn the_run_station_takes_the_other_spelling_only_when_it_was_heard_oftener() {
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        // the one-letter-off reading is heard twice in this QSO before it is named after DE (the `R` keeps the word before `DE`
        // from being a callsign): it wins
        words(&mut r, &[(4.0, "DL1ABD")]);
        feed(&mut r, 4.5, "5NN", true);
        words(&mut r, &[(5.0, "DL1ABD"), (5.3, "R"), (5.6, "DE")]);
        feed(&mut r, 6.0, "DL1ABD", false);
        let a = feed(&mut r, 6.5, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("DL1ABD"));
        assert_eq!(a.role, Role::Run);
        assert_eq!(
            r.cq_station(7.0),
            Some("DL1ABD"),
            "the run station's area takes the spelling heard oftener"
        );
    }

    #[test]
    fn a_caller_named_after_the_run_station_one_letter_off_stays_a_caller() {
        // `DL1ABC DE DL1ABD`: the station before DE is the run station, so the one after it answers it: a caller
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        words(&mut r, &[(4.0, "DL1ABC"), (4.5, "DE")]);
        feed(&mut r, 5.0, "DL1ABD", false);
        let a = feed(&mut r, 5.5, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("DL1ABD"));
        assert_eq!(a.role, Role::Caller);
        assert_eq!(
            r.cq_station(6.0),
            Some("DL1ABC"),
            "the run station is not changed by the caller's reading"
        );
    }

    #[test]
    fn a_caller_one_letter_off_keeps_the_spelling_heard_first_in_the_qso() {
        // the caller is S52AB (named after the run station's DE); the same caller one letter off later in the QSO is S52AB too
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        words(&mut r, &[(4.0, "DL1ABC"), (4.5, "DE")]);
        feed(&mut r, 5.0, "S52AB", false);
        let a = feed(&mut r, 5.5, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("S52AB"));
        words(&mut r, &[(9.0, "DL1ABC"), (9.5, "DE")]);
        feed(&mut r, 10.0, "S52AG", false);
        let a = feed(&mut r, 10.5, "5NN", true).expect("a report");
        assert_eq!(
            a.sender.as_deref(),
            Some("S52AB"),
            "the first spelling of the QSO wins a tie"
        );
        assert_eq!(a.role, Role::Caller);
    }

    #[test]
    fn a_new_qso_does_not_merge_with_the_callers_of_the_last_one() {
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        words(&mut r, &[(4.0, "DL1ABC"), (4.5, "DE")]);
        feed(&mut r, 5.0, "S52AB", false);
        // a new QSO: the caller of the last one is forgotten, so a one-letter reading starts its own spelling
        words(&mut r, &[(20.0, "CQ"), (20.5, "TEST"), (21.0, "OK1ABC")]);
        words(&mut r, &[(24.0, "OK1ABC"), (24.5, "DE")]);
        feed(&mut r, 25.0, "S52AG", false);
        let a = feed(&mut r, 25.5, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("S52AG"));
    }

    #[test]
    fn the_operators_own_call_is_never_merged_with_a_station_one_letter_off() {
        let mut r = SenderRule::new();
        r.set_own_call(Some("SP9XYZ/P"));
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "SP9XYZ/P")]);
        feed(&mut r, 6.0, "DE", false);
        feed(&mut r, 6.5, "SP9XYZ/Q", false);
        let a = feed(&mut r, 7.0, "5NN", true).expect("a report");
        assert_eq!(
            a.sender.as_deref(),
            Some("SP9XYZ/Q"),
            "another suffix is another station"
        );
    }

    #[test]
    fn same_station_is_not_near_for_short_or_equal_readings() {
        assert!(near_station("DL1ABC", "DL1ABD"));
        assert!(near_station("DL1ABC", "DL1AB"), "a letter left out");
        assert!(
            !near_station("DL1ABC", "DL1ABC"),
            "an identical reading is not a different one"
        );
        assert!(
            near_station("DL1AB", "DL1AC"),
            "the minimum length itself is allowed"
        );
        assert!(
            !near_station("DL1A", "DL1B"),
            "shorter than the minimum length"
        );
        assert!(
            !near_station("DL1", "DL2"),
            "shorter than the minimum length"
        );
        assert!(!near_station("DL1ABC", "DL1XYZ"), "more than one letter");
    }

    #[test]
    fn a_test_that_begins_an_over_is_no_cq_when_a_station_is_running_or_a_de_follows() {
        // CRA-2: `TEST DE S52AB` does not take the window of a live run station, and does not open one when nobody runs
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.8, "SP9XYZ")]);
        words(&mut r, &[(4.0, "TEST"), (4.5, "DE"), (5.0, "S52AB")]);
        assert_eq!(
            r.cq_station(5.5),
            Some("SP9XYZ"),
            "the live run station stays"
        );
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "TEST"), (0.5, "DE"), (1.0, "S52AB")]);
        assert_eq!(
            r.cq_station(1.5),
            None,
            "a DE right after the TEST opens no window"
        );
    }

    #[test]
    fn a_caller_addressed_by_the_run_station_is_not_merged_with_the_callers_of_the_qso() {
        // CRA-1: the run station addresses DL1ABD after DL1ABC answered; DL1ABD is another station, its report is its own
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "OK1XX")]);
        words(&mut r, &[(4.0, "OK1XX"), (4.3, "DE"), (4.6, "DL1ABC")]);
        let a = feed(&mut r, 5.0, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("DL1ABC"));
        r.new_over_after(4.0);
        words(&mut r, &[(9.0, "DL1ABD")]);
        feed(&mut r, 9.5, "5NN", true);
        r.new_over_after(2.0);
        let a = feed(&mut r, 12.0, "5NN", true).expect("a report");
        assert_eq!(
            a.sender.as_deref(),
            Some("DL1ABD"),
            "the addressed caller's own report"
        );
    }
    #[test]
    fn a_caller_position_expires_after_the_exchange_window() {
        // CRA-1 (d): DL1ABC answered at 5 s; DL1ABD named 40 s later is another caller, not a reading of DL1ABC
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "OK1XX")]);
        words(&mut r, &[(4.0, "OK1XX"), (4.3, "DE"), (4.6, "DL1ABC")]);
        feed(&mut r, 5.0, "5NN", true);
        words(&mut r, &[(45.0, "OK1XX"), (45.3, "DE"), (45.6, "DL1ABD")]);
        let a = feed(&mut r, 46.0, "5NN", true).expect("a report");
        assert_eq!(a.sender.as_deref(), Some("DL1ABD"));
    }

    #[test]
    fn a_spelling_is_kept_unless_the_other_was_heard_two_times_more() {
        // CRA-5: DL1ABC heard once, DL1ABD twice in the QSO: the spelling stays; three times: it changes
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        words(&mut r, &[(4.0, "DL1ABD")]);
        feed(&mut r, 4.5, "5NN", true);
        words(&mut r, &[(5.0, "DE"), (5.3, "DL1ABD")]);
        let a = feed(&mut r, 5.6, "5NN", true).expect("a report");
        assert_eq!(
            a.sender.as_deref(),
            Some("DL1ABC"),
            "two readings against one: the first stays"
        );
        assert_eq!(r.cq_station(6.0), Some("DL1ABC"));
        words(&mut r, &[(7.0, "DE"), (7.3, "DL1ABD")]);
        let a = feed(&mut r, 7.6, "5NN", true).expect("a report");
        assert_eq!(
            a.sender.as_deref(),
            Some("DL1ABD"),
            "three against one: the spelling changes"
        );
        assert_eq!(r.cq_station(8.0), Some("DL1ABD"));
    }
    #[test]
    fn near_station_is_a_letter_of_five_or_more_characters() {
        assert!(near_station("DL1ABC", "DL1ABD"));
        assert!(
            near_station("DL1ABC", "DL1AB"),
            "a letter left out, five characters or more"
        );
        assert!(
            !near_station("K1AB", "K6AB"),
            "a digit differs: another prefix or zone"
        );
        assert!(
            !near_station("W1AW", "W1AX"),
            "shorter than the minimum length"
        );
        assert!(!near_station("DL1ABC", "DL1ABC"));
    }

    #[test]
    fn a_test_callsign_is_refused_while_another_station_runs_and_not_after_a_tu() {
        // CRA-2: a live run station keeps its place against `TEST <other>`; after its `TU` the next `TEST <call>` opens a new QSO
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "SP9XYZ")]);
        r.new_over_after(3.5);
        words(&mut r, &[(4.0, "TEST")]);
        assert!(
            !r.test_opens_qso(true, "S52AB", 4.5),
            "a live other station refuses the callsign"
        );
        words(&mut r, &[(4.5, "S52AB")]);
        assert_eq!(r.cq_station(5.0), Some("SP9XYZ"));
        let mut r = SenderRule::new();
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "SP9XYZ")]);
        words(&mut r, &[(4.0, "TU")]);
        r.new_over_after(3.5);
        words(&mut r, &[(8.0, "TEST")]);
        assert!(
            r.test_opens_qso(true, "DL1ABC", 8.5),
            "after the TU the QSO is closed: a new TEST opens"
        );
        words(&mut r, &[(8.5, "DL1ABC")]);
        assert_eq!(r.cq_station(9.0), Some("DL1ABC"));
    }

    /// Zone 14 (DL1ABC, DK5AB) and zone 15 (S52AB, OK1ABC).
    fn countries() -> Arc<CtyTable> {
        let table = "Fed. Rep. of Germany: 14: 28: EU: 51: -10: -1.0: DL:\n    DL,DK;\nSlovenia: 15: 28: EU: 46: -14: -1.0: S5:\n    S5;\nCzech Republic: 15: 28: EU: 50: -15: -1.0: OK:\n    OK;\n";
        Arc::new(CtyTable::parse(table).expect("a table"))
    }

    /// The rule of a card with the countries, where DL1ABC called CQ.
    fn after_cq() -> SenderRule {
        let mut r = SenderRule::new();
        r.set_zones(Some(countries()));
        words(&mut r, &[(0.0, "CQ"), (0.5, "TEST"), (1.0, "DL1ABC")]);
        r
    }

    /// The word, if it is a number.
    fn number(w: &str) -> Option<&str> {
        (!is_report(w) && cut_number(w).is_some()).then_some(w)
    }

    /// Reads one word at `t`, before `next` in the same transmission. A report is given with its number, as the zone check gives it, or with `asked` only
    /// when the rule needs that, as the card gives it.
    fn read_word(
        r: &mut SenderRule,
        t: f64,
        w: &str,
        next: Option<&str>,
        asked: bool,
    ) -> Option<Attribution> {
        let report = is_report(w);
        let n = match report {
            true => next
                .and_then(number)
                .filter(|_| !asked || r.needs_number(t)),
            false => number(w),
        };
        r.feed_with(w, t, t + 0.3, report, n)
    }

    /// Reads the transmissions of `text`, with `|` for the pause between two (2 s, a word takes half a second).
    fn read(r: &mut SenderRule, t0: f64, text: &str, asked: bool) -> Vec<Attribution> {
        let (mut t, mut found) = (t0, Vec::new());
        for over in text.split('|') {
            r.new_over_after(2.0);
            t += 2.0;
            let list: Vec<&str> = over.split_whitespace().collect();
            for (i, w) in list.iter().enumerate() {
                found.extend(read_word(r, t, w, list.get(i + 1).copied(), asked));
                t += 0.5;
            }
        }
        found
    }

    /// Who sent each report of `text`, read after `r` (`?`: nobody is named). The card and the zone check must agree.
    fn senders(r: &SenderRule, text: &str) -> String {
        let [card, check] = [true, false].map(|asked| read(&mut r.clone(), 2.0, text, asked));
        assert_eq!(card, check, "{text}");
        let of = |a: &Attribution| a.sender.clone().unwrap_or("?".into());
        card.iter().map(of).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn another_number_is_the_called_stations_in_the_same_transmission_too() {
        // T67.18, rule 4: both stations are heard on one tone, and the called station answers before the pause that ends a transmission
        let r = after_cq();
        for text in [
            "S52AB 5NN 14 5NN 15",
            "S52AB 5NN 14 TU 5NN 15",
            "S52AB 5NN 14 R 5NN 15",
            "S52AB 5NN 14 DL1ABC 5NN 15",
            "S52AB 5NN 14 S52AB 5NN 15",
            "S52AB 5NN 14 14 K 5NN 15",
            // the pause does not count
            "S52AB 5NN 14 | 5NN 15",
            "S52AB 5NN 14 | TU 5NN 15",
            "S52AB 5NN 14 | S52AB 5NN 15",
        ] {
            assert_eq!(senders(&r, text), "DL1ABC S52AB", "{text}");
        }
        // also when nobody heard who called CQ
        let mut nobody = SenderRule::new();
        nobody.set_zones(Some(countries()));
        assert_eq!(senders(&nobody, "S52AB 5NN 14 5NN 15"), "? S52AB");
        // but not with its callsign in front: it may be the CQ station, which was sent the first report
        assert_eq!(senders(&nobody, "S52AB 5NN 14 S52AB 5NN 15"), "? ?");
        assert_eq!(senders(&nobody, "S52AB 5NN 14 | S52AB 5NN 15"), "? ?");
        nobody.set_own_call(Some("SP9XYZ"));
        let text = "SP9XYZ 5NN 14 | DL1ABC 5NN 15 | DL1ABC 5NN 14";
        assert_eq!(senders(&nobody, text), "? ? ?");
    }

    #[test]
    fn the_same_number_is_the_repeat_of_the_cq_station_and_the_answer_is_awaited() {
        let r = after_cq();
        for (text, want) in [
            ("S52AB 5NN 14 5NN 14", "DL1ABC DL1ABC"),
            ("S52AB 5NN 14 DL1ABC 5NN 14", "DL1ABC DL1ABC"),
            ("S52AB 5NN 14 S52AB 5NN 14", "DL1ABC DL1ABC"),
            ("S52AB 5NN 14 5NN 14 | TU 5NN 15", "DL1ABC DL1ABC S52AB"),
            ("S52AB 5NN 14 5NN 14 5NN 15", "DL1ABC DL1ABC S52AB"),
            // as they were meant: cut numbers, zeros in front
            ("S52AB 5NN A4 5NN 14", "DL1ABC DL1ABC"),
            ("S52AB 5NN 5 5NN T5 5NN 05", "DL1ABC DL1ABC DL1ABC"),
            ("S52AB 5NN T 5NN 0 5NN TT", "DL1ABC DL1ABC DL1ABC"),
            // the zone of the country of the called station: its own, but not with its callsign in front
            ("DK5AB 5NN 14 5NN 14", "DL1ABC DK5AB"),
            ("DK5AB 5NN 14 TU 5NN 14", "DL1ABC DK5AB"),
            ("DK5AB 5NN 14 DK5AB 5NN 14", "DL1ABC DL1ABC"),
        ] {
            assert_eq!(senders(&r, text), want, "{text}");
        }
        // without the countries the zone tells nothing
        let mut r = after_cq();
        r.set_zones(None);
        assert_eq!(senders(&r, "DK5AB 5NN 14 5NN 14"), "DL1ABC DL1ABC");
        assert_eq!(senders(&r, "DK5AB 5NN 14 | 5NN 14"), "DL1ABC DK5AB");
    }

    #[test]
    fn the_first_report_of_a_later_transmission_is_the_called_stations_whatever_its_number() {
        let r = after_cq();
        for text in [
            "S52AB 5NN 14 | 5NN 14",
            "S52AB 5NN 14 | TU 5NN 14",
            "S52AB 5NN 14 | DL1ABC 5NN 14",
            "S52AB 5NN | 5NN",
            "S52AB 5NN 14 14 | 5NN K",
        ] {
            assert_eq!(senders(&r, text), "DL1ABC S52AB", "{text}");
        }
        // once it has answered the number tells again
        let text = "S52AB 5NN 14 | 5NN 15 | 5NN 15 | 5NN 14 | S52AB 5NN 14";
        assert_eq!(senders(&r, text), "DL1ABC S52AB S52AB DL1ABC DL1ABC");
    }

    #[test]
    fn a_report_without_a_number_is_the_called_stations_when_one_number_is_known() {
        let r = after_cq();
        for (text, want) in [
            ("S52AB 5NN 14 5NN", "DL1ABC S52AB"),
            ("S52AB 5NN 14 5NN K", "DL1ABC S52AB"),
            ("S52AB 5NN K 5NN 15", "DL1ABC S52AB"),
            ("S52AB 5NN K 5NN K", "DL1ABC ?"),
            // with its callsign in front it takes two numbers to tell
            ("S52AB 5NN 14 S52AB 5NN", "DL1ABC DL1ABC"),
            ("S52AB 5NN K S52AB 5NN 15", "DL1ABC DL1ABC"),
            // one report, sent twice before its number, which is the one the called station got
            ("S52AB 5NN 5NN 14 5NN 14", "DL1ABC ? DL1ABC"),
            ("S52AB 5NN 5NN 14 5NN 15", "DL1ABC ? S52AB"),
        ] {
            assert_eq!(senders(&r, text), want, "{text}");
        }
    }

    #[test]
    fn the_called_station_is_forgotten_after_a_while_and_at_the_end_of_the_contact() {
        let r = after_cq();
        for (text, want) in [
            // another station is called
            ("S52AB 5NN 14 OK1ABC 5NN 14 5NN 15", "DL1ABC DL1ABC OK1ABC"),
            (
                "S52AB 5NN 14 | OK1ABC 5NN 14 | S52AB 5NN 15",
                "DL1ABC DL1ABC DL1ABC",
            ),
            // a `TU` after the answer, and a `CQ`
            ("S52AB 5NN 14 5NN 15 TU 5NN 15", "DL1ABC S52AB ?"),
            ("S52AB 5NN 14 | 5NN 15 TU | 5NN 15", "DL1ABC S52AB ?"),
            ("S52AB 5NN 14 5NN 15 5NN 15", "DL1ABC S52AB S52AB"),
            ("S52AB 5NN 14 CQ 5NN 15", "DL1ABC ?"),
            // the next caller has a similar callsign: the contact before is over, so it corrects nothing
            (
                "S52AB 5NN 14 5NN 15 TU S52AG S52AG 5NN 14",
                "DL1ABC S52AB DL1ABC",
            ),
            (
                "S52AB 5NN 14 | 5NN 15 | CQ DL1ABC | S52AG S52AG 5NN 14",
                "DL1ABC S52AB DL1ABC",
            ),
        ] {
            assert_eq!(senders(&r, text), want, "{text}");
        }
        for (gap, want) in [
            (ADDRESSEE_MEMORY_S - 1.0, "S52AB"),
            (ADDRESSEE_MEMORY_S + 1.0, "?"),
        ] {
            let mut r = after_cq();
            // (the report is the second word)
            read(&mut r, 0.0, "S52AB 5NN 14", true);
            r.new_over();
            let a = r.feed("5NN", 2.5 + gap, 2.8 + gap, true).expect("a report");
            assert_eq!(a.sender.as_deref().unwrap_or("?"), want, "{gap} s");
        }
    }

    #[test]
    fn a_tu_after_a_report_that_is_nobodys_names_the_cq_station() {
        // rule 5 without a `CQ` and without numbers, as in a pile-up: `TU DL1ABC` in two transmissions
        for (text, want) in [
            (
                "S52AB 5NN 5NN TU DL1ABC | OK1ABC 5NN 5NN TU DL1ABC",
                Some("DL1ABC"),
            ),
            // here the `TU` answers the caller, who has sent no report yet
            ("S52AB 5NN TU DL1ABC | OK1ABC 5NN TU DL1ABC", None),
        ] {
            let mut r = SenderRule::new();
            read(&mut r, 0.0, text, true);
            assert_eq!(r.cq_station(12.0), want, "{text}");
        }
    }

    #[test]
    fn a_callsign_sent_twice_is_the_answer_of_the_cq_station_but_in_three_cases() {
        // T67.18, rule 7: S52AB calls, DL1ABC answers it, S52AB sends its report
        let r = after_cq();
        assert_eq!(senders(&r, "S52AB S52AB 5NN 14 5NN 15"), "DL1ABC S52AB");
        assert_eq!(
            senders(&r, "S52AB S52AB 5NN 14 | TU 5NN 15"),
            "DL1ABC S52AB"
        );
        assert_eq!(senders(&r, "S52AB S52AB 5NN"), "DL1ABC");
        // it corrects its callsign, and is known by the new one
        let text = "S52AG 5NN 14 | S52AB S52AB 5NN 15 | 5NN 15 | 5NN 14";
        assert_eq!(senders(&r, text), "DL1ABC S52AB S52AB DL1ABC");
        // the report of the CQ station was not read: the number is of the country of S52AB, not of DL1ABC
        assert_eq!(senders(&r, "S52AB S52AB 5NN 15"), "S52AB");
        assert_eq!(senders(&r, "DK5AB DK5AB 5NN 14"), "DL1ABC");
        assert_eq!(senders(&r, "S52AB S52AB 5NN 16"), "DL1ABC");
        let mut no_table = after_cq();
        no_table.set_zones(None);
        assert_eq!(senders(&no_table, "S52AB S52AB 5NN 15"), "DL1ABC");
        // the CQ station is not known
        assert_eq!(senders(&SenderRule::new(), "S52AB S52AB 5NN 15"), "S52AB");
        for (r, text) in [
            (&r, "S52AG 5NN 14 | S52AB S52AB 5NN 15"),
            (&r, "S52AB S52AB 5NN 15"),
            (&SenderRule::new(), "S52AB S52AB 5NN 15"),
        ] {
            let last = read(&mut r.clone(), 2.0, text, true)
                .pop()
                .expect("a report");
            assert_eq!(last.evidence, Evidence::Doubled, "{text}");
        }
    }

    #[test]
    fn a_sender_told_by_the_number_has_weak_evidence() {
        for (text, evidence) in [
            ("S52AB 5NN 14 5NN 15", Evidence::AddresseeOnce),
            ("S52AB S52AB 5NN 14 5NN 15", Evidence::Addressee),
            ("S52AB 5NN 14 S52AB 5NN 15", Evidence::Addressee),
        ] {
            let last = read(&mut after_cq(), 2.0, text, true)
                .pop()
                .expect("a report");
            assert_eq!(
                (last.role, last.evidence),
                (Role::Caller, evidence),
                "{text}"
            );
            assert!(!evidence.is_strong());
        }
        // the CQ station that repeats its report is known as before
        let last = read(&mut after_cq(), 2.0, "S52AB 5NN 14 5NN 14", true).pop();
        let last = last.expect("a report");
        assert_eq!((last.role, last.evidence), (Role::Run, Evidence::RunCq));
    }

    #[test]
    fn the_operator_who_runs_needs_no_number_and_the_one_who_calls_is_told_by_the_pause() {
        let mut runs = after_cq();
        runs.set_own_call(Some("DL1ABC"));
        for text in [
            "S52AB 5NN 14 5NN 14",
            "S52AB 5NN 14 5NN 15",
            "S52AB 5NN 5NN",
        ] {
            assert_eq!(senders(&runs, text), "DL1ABC S52AB", "{text}");
        }
        assert_eq!(senders(&runs, "S52AB S52AB 5NN 14 5NN 14"), "DL1ABC S52AB");
        assert_eq!(senders(&runs, "S52AB S52AB 5NN 15"), "S52AB");
        let mut calls = after_cq();
        calls.set_own_call(Some("S52AB"));
        for (text, want) in [
            ("S52AB 5NN 14 5NN 15", "DL1ABC ?"),
            ("S52AB 5NN 14 | 5NN 14", "DL1ABC S52AB"),
            // T38.11
            ("S52AB 5NN 14 TU 5NN 15", "DL1ABC S52AB"),
            // once
            ("S52AB 5NN 14 | 5NN 15 | 5NN 15", "DL1ABC S52AB ?"),
        ] {
            assert_eq!(senders(&calls, text), want, "{text}");
        }
    }

    #[test]
    fn the_rule_asks_for_the_number_only_when_it_tells() {
        let asks = |r: &SenderRule, text: &str| {
            let mut r = r.clone();
            read(&mut r, 2.0, text, true);
            // (the next word of the last transmission)
            r.needs_number(20.0)
        };
        let r = after_cq();
        for (text, want) in [
            ("", false),
            ("S52AB", false),
            ("S52AB S52AB", true),
            ("S52AB 5NN 14", true),
            ("S52AB 5NN 14 TU", true),
            ("S52AB 5NN 14 DL1ABC", true),
            ("S52AB 5NN 14 S52AB", true),
            ("S52AB 5NN 14 OK1ABC", false),
            ("S52AB 5NN S52AB", false),
            ("S52AB 5NN 14 |", false),
            ("S52AB 5NN 14 | TU", false),
            ("S52AB 5NN 14 | 5NN 15 |", true),
            ("S52AB 5NN 14 5NN 15 TU", false),
            ("S52AB 5NN 14 CQ", false),
            // it corrects its callsign
            ("S52AG 5NN 14 | S52AB S52AB", false),
        ] {
            assert_eq!(asks(&r, text), want, "{text}");
        }
        let mut nobody = SenderRule::new();
        nobody.set_zones(Some(countries()));
        for (text, want) in [
            ("S52AB 5NN 14", true),
            ("S52AB 5NN 14 S52AB", false),
            ("S52AB S52AB", false),
        ] {
            assert_eq!(asks(&nobody, text), want, "no CQ station: {text}");
        }
        let mut no_table = after_cq();
        no_table.set_zones(None);
        assert!(!asks(&no_table, "S52AB S52AB"));
        assert!(asks(&no_table, "S52AB 5NN 14"));
        for own in ["DL1ABC", "S52AB"] {
            let mut r = after_cq();
            r.set_own_call(Some(own));
            assert!(!asks(&r, "S52AB 5NN 14"), "the operator is {own}");
        }
    }

    #[test]
    fn numbers_are_compared_as_they_were_meant() {
        for (a, b) in [
            ("A4", "14"),
            ("T5", "5"),
            ("05", "5"),
            ("TT1", "1"),
            ("T", "0"),
            ("CA", "CA"),
        ] {
            assert_eq!(meant(a), meant(b), "{a} {b}");
        }
        assert_ne!(meant("14"), meant("15"));
        assert_ne!(meant("T"), meant("5"));
    }

    #[test]
    fn a_new_station_forgets_the_called_one_and_not_the_countries() {
        let mut r = after_cq();
        read(&mut r, 2.0, "S52AB 5NN 14", true);
        r.reset();
        assert_eq!(senders(&r, "5NN 15"), "?");
        let text = "CQ DL1ABC | S52AB S52AB 5NN 15";
        assert_eq!(senders(&r, text), "S52AB", "by its country");
        assert!(SenderRule::frozen().frozen);
        let mut old = SenderRule::frozen();
        old.reset();
        assert!(old.frozen, "it is a setting");
    }

    /// 4000 words put together at random, with pauses and the operator's callsign of three kinds, and what the rule `r` says of each report. `asked`: as in
    /// [`read_word`]; without it no number is given.
    fn random_words(r: &mut SenderRule, seed: u64, asked: Option<bool>) -> Vec<Attribution> {
        const WORDS: [(f64, &str); 25] = [
            (5.0, "DL1ABC"),
            (2.0, "DL1ABD"),
            (6.0, "S52AB"),
            (2.0, "S52AG"),
            (3.0, "DK5AB"),
            (2.0, "SP9XYZ"),
            (1.0, "SP9XYZ/P"),
            (2.0, "CQ"),
            (2.0, "TEST"),
            (3.0, "TU"),
            (1.0, "R"),
            (0.5, "QSL"),
            (1.5, "DE"),
            (0.7, "AGN"),
            (0.7, "?"),
            (0.7, "K"),
            (0.3, "UP"),
            (0.3, "QRZ"),
            (12.0, "5NN"),
            (2.0, "599"),
            (6.0, "14"),
            (6.0, "15"),
            (1.0, "A4"),
            (0.5, "<AR>"),
            (0.1, "<reset>"),
        ];
        let mut rng = Rng::from_seed(seed);
        let mut word = || {
            let pause = rng.bool(0.2).then(|| rng.range(1.6, 12.0));
            (*rng.pick_weighted(&WORDS), pause)
        };
        let text: Vec<(&str, Option<f64>)> = (0..4000).map(|_| word()).collect();
        let (mut t, mut found) = (0.0, Vec::new());
        for (i, (w, pause)) in text.iter().enumerate() {
            if i % 400 == 0 {
                r.set_own_call([None, Some("SP9XYZ"), Some("DL1ABC")][i / 400 % 3]);
            }
            t += pause.unwrap_or(0.5);
            if let Some(pause) = pause {
                r.new_over_after(*pause);
            }
            let next = text.get(i + 1).filter(|n| n.1.is_none()).map(|n| n.0);
            match (*w, asked) {
                ("<AR>", _) => r.prosign(),
                ("<reset>", _) => r.reset(),
                (w, Some(asked)) => found.extend(read_word(r, t, w, next, asked)),
                (w, None) => found.extend(r.feed(w, t, t + 0.3, is_report(w))),
            }
        }
        found
    }

    #[test]
    fn the_card_and_the_zone_check_name_the_same_senders_whatever_comes() {
        for seed in 0..8 {
            let [card, check] = [true, false].map(|asked| {
                let mut r = SenderRule::new();
                r.set_zones(Some(countries()));
                random_words(&mut r, seed, Some(asked))
            });
            assert_eq!(card, check, "seed {seed}");
            let named = card.iter().filter(|a| a.sender.is_some());
            assert!(named.count() > 100, "seed {seed}");
        }
    }

    #[test]
    fn the_frozen_rule_says_of_every_report_what_the_rule_said_before_it_looked_at_the_numbers() {
        // T67.18: the hash was taken from the rule as it was before (32d70795), of the same words
        let read = |r: SenderRule| -> Vec<Attribution> {
            (0..8)
                .flat_map(|seed| random_words(&mut r.clone(), seed, None))
                .collect()
        };
        let old = read(SenderRule::frozen());
        let hash = format!("{old:?}")
            .bytes()
            .fold(0, |h, b| mix(h ^ u64::from(b)));
        assert_eq!((old.len(), hash), (7317, 0x1f19_bb48_3bc6_82f8));
        assert_ne!(old, read(SenderRule::new()), "the words tell the two apart");
        // the numbers and the countries change nothing
        let mut told = SenderRule::frozen();
        told.set_zones(Some(countries()));
        for (seed, asked) in [(0, true), (1, false)] {
            let with = random_words(&mut told.clone(), seed, Some(asked));
            assert_eq!(with, random_words(&mut SenderRule::frozen(), seed, None));
        }
    }
}
