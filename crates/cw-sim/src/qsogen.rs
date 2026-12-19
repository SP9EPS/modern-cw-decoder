//! `qso-gen-v1-draft` (T38.20, krok 0b): frequency sessions with the truth of who sent each transmission, for the checks of the exchange
//! card (the data command `card-bench`, `crates/cw-lang/src/invariants.rs`).
//!
//! A DRAFT, not a frozen set: it tests the logic of the card, it is not a training or decoding set. The
//! truth comes from the generator and never from a reading of the text: every transmission has its sender ([`Speaker`]), every
//! report an [`Exchange`] with its owner, its QSO and the QSO's run station. The keying is ideal (the Morse timing of the speed), except
//! the 14 WPM sessions, which are keyed by hand (a speed and a gap jitter per transmission and per character).
//!
//! Situations ([`Situation`]), each one a separate kind of session in the result: (a) a run station heard from both sides (the
//! operator calls it, both are audible), (b) a run by the operator with his transmissions not heard (only the callers are), (c) S&P
//! (the operator calls a station; its CQ is not heard), (d) S&P with no operator callsign typed on the card, (e) a pile-up `CQ UP`
//! (the callers heard or not), (f) AGN and repeats, (g) a callsign with one letter changed or one letter lost, (h) speeds 14, 18,
//! 22, 28 and 35 WPM, (i) pauses 0,5–3 s between the transmissions of a QSO, and a ragchew (plain text, the report is 599).
//! RTTY is not in this draft (it has its own decoder path, `cw-rtty`).

use crate::textgen::gen_callsign;
use cw_core::morse;
use cw_core::rng::Rng;
use cw_core::token::{encode_lossy, SPACE};
use std::collections::BTreeSet;

/// The name of the generator in the results.
pub const GENERATOR: &str = "qso-gen-v1-draft";
/// The exchange format of the sessions (the CQ zone, as `contest-zone-v1`).
pub const FORMAT: &str = "rst_zone";
/// The report of the contest sessions.
const ZONE_REPORT: &str = "5NN";
/// The report of the ragchew sessions (a report the card reads: 5NN, 599 or ENN).
const RST_REPORT: &str = "599";
/// Speed of the sessions that are not about the speed (WPM).
const SESSION_WPM: f64 = 25.0;
/// Seconds of silence after the last transmission of the session (the card is ticked to it).
pub const TAIL_S: f64 = 5.0;
/// Seconds between the QSOs of a session.
const QSO_GAP_S: (f64, f64) = (8.0, 14.0);
/// Seconds between the transmissions of a QSO.
const TX_GAP_S: (f64, f64) = (1.0, 2.0);
/// Seconds between the transmissions of a QSO in situation (i).
const PAUSE_GAP_S: (f64, f64) = (0.5, 3.0);

/// What a session is about (the groups of the result).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Situation {
    /// (a) The run station heard from both sides: the operator calls it, its CQ and the operator's calls are audible.
    RunBoth,
    /// (b) The operator runs; his transmissions are not heard, only the callers are.
    RunRxOnly,
    /// (c) S&P: the operator calls a station, its CQ is not heard.
    Pounce,
    /// (d) S&P without the operator's callsign typed on the card.
    PounceNoCall,
    /// (e) A pile-up: `CQ UP` by the DX station, the callers heard or not.
    Pileup,
    /// (f) AGN and repeats of the reports.
    AgnRepeat,
    /// (g) A callsign with one letter changed on the air.
    Corrupted,
    /// (g) A callsign with one letter lost on the air.
    Lost,
    /// (h) Speed in WPM (14 is keyed by hand).
    Speed(u32),
    /// (i) Pauses of 0,5–3 s between the transmissions of a QSO.
    Pauses,
    /// Ragchew: plain text, the report 599 and no zone.
    Ragchew,
    /// (j) The operator runs with his own free `CQ`, heard, and a caller answers it (only in `qso-gen-v2-draft`).
    OwnFreeCq,
}

impl Situation {
    /// The fifteen kinds, in the order the sessions cycle through them.
    pub fn all() -> [Situation; 15] {
        [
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
        ]
    }

    /// The kind of session number `index` (the kinds cycle).
    pub fn for_index(index: usize) -> Situation {
        let all = Self::all();
        all[index % all.len()]
    }

    /// The name of the kind in the results (`a-run-both`, `h-wpm14`, …).
    pub fn name(self) -> String {
        match self {
            Situation::RunBoth => "a-run-both".to_string(),
            Situation::RunRxOnly => "b-run-rx-only".to_string(),
            Situation::Pounce => "c-snp".to_string(),
            Situation::PounceNoCall => "d-snp-no-call".to_string(),
            Situation::Pileup => "e-pileup-cq-up".to_string(),
            Situation::AgnRepeat => "f-agn-repeats".to_string(),
            Situation::Corrupted => "g-corrupted".to_string(),
            Situation::Lost => "g-lost".to_string(),
            Situation::Speed(w) => format!("h-wpm{w}"),
            Situation::Pauses => "i-pauses".to_string(),
            Situation::Ragchew => "x-ragchew".to_string(),
            Situation::OwnFreeCq => "j-own-free-cq".to_string(),
        }
    }

    /// The speed of the session (WPM).
    pub fn wpm(self) -> f64 {
        match self {
            Situation::Speed(w) => f64::from(w),
            _ => SESSION_WPM,
        }
    }
}

/// The operator's mode in the truth of a session (`qso-gen-v2-draft`): he runs, he calls (S&P), or he listens (takes no part).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorMode {
    /// The operator runs: his CQ and his replies.
    Run,
    /// The operator calls a station (search and pounce).
    SnP,
    /// The operator listens: he takes no part in the QSOs of the session.
    Listen,
}

impl OperatorMode {
    /// The name of the mode in the results (`run`, `snp`, `listen`).
    pub fn name(self) -> &'static str {
        match self {
            OperatorMode::Run => "run",
            OperatorMode::SnP => "snp",
            OperatorMode::Listen => "listen",
        }
    }
}

/// An operator's action or a change of the frequency during a session (`qso-gen-v2-draft`), in stream seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SessionEvent {
    /// The operator retunes: the stations of the frequency are forgotten by the card (I4).
    Retune {
        /// The ideal time of the retune.
        at: f64,
    },
    /// The operator presses X: the roles of the QSO `qso` are swapped from `at` until the QSO ends (I5).
    Swap {
        /// The ideal time of the swap.
        at: f64,
        /// The QSO the swap belongs to.
        qso: usize,
    },
}

/// The role of a sender on the frequency: the station that runs, a station that calls, or the operator (the station the recording
/// is made for).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The station that runs (CQ, the reply to a caller).
    Run,
    /// A station that calls.
    Caller,
    /// The operator's own station.
    Operator,
}

/// The truth about one sender: its role and its callsign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speaker {
    /// The role.
    pub role: Role,
    /// The callsign.
    pub call: String,
}

impl Speaker {
    /// The truth as the results write it: `run`, `caller:<callsign>` or `operator`.
    pub fn tag(&self) -> String {
        match self.role {
            Role::Run => "run".to_string(),
            Role::Caller => format!("caller:{}", self.call),
            Role::Operator => "operator".to_string(),
        }
    }
}

/// One transmission of the session (a sequence of words of one sender with the gap before it).
#[derive(Clone, Debug, PartialEq)]
pub struct Transmission {
    /// The QSO it belongs to (`None` for a pile-up caller who was not worked and is not in a QSO).
    pub qso: Option<usize>,
    /// Who keyed it.
    pub sender: Speaker,
    /// The intended text: what the sender meant to send (the truth words are in it).
    pub text: String,
    /// The text as it goes on the air (after a corruption or a lost letter, see `damage`).
    pub keyed: String,
    /// `corrupt` or `lost` when a letter of the keyed callsign was changed or removed.
    pub damage: Option<&'static str>,
    /// `false` when the transmission is not in the audio (the operator's own transmissions in situation (b), a caller that was not
    /// heard in a pile-up): it is not in the stream and not in the measure.
    pub heard: bool,
    /// Ideal start of the transmission (seconds from the start of the session).
    pub t_start: f64,
    /// Ideal end of the transmission: the stamp of its word space at the end (7 dits after its last character).
    pub t_end: f64,
    /// The keyed tokens with their stamps (the end of each character, a word space after its gap), as the decoder would stamp them.
    pub stamps: Vec<(u8, f64)>,
}

/// The truth of one exchange: a report of a sender (with its field), the transmission it is in and its QSO.
#[derive(Clone, Debug, PartialEq)]
pub struct Exchange {
    /// The index of the transmission in [`Session::transmissions`].
    pub tx: usize,
    /// The QSO it belongs to.
    pub qso: usize,
    /// Whose exchange it is.
    pub sender: Speaker,
    /// The report.
    pub report: String,
    /// The field (the CQ zone in the contest sessions, `None` for the ragchew).
    pub field: Option<String>,
    /// `true` when the transmission does not name the sender (the report comes alone, as after an AGN).
    pub bare: bool,
    /// Truth (the ceiling, B0 of plan B): the sender of the exchange cannot be told from the heard words even with ideal rules.
    /// Set by [`mark_ambiguous`]: all callers' exchanges in (b) (the operator's transmissions are not heard), and the run station's
    /// exchanges in (c) and (d) whose transmission does not name it (`{c} 5NN {zr}`, `5NN {zr}`).
    pub ambiguous_sender: bool,
    /// Truth (the ceiling, B0 of plan B): the sender is named, but which area it belongs to depends on the operator's mode: the run
    /// station's exchanges in (c) and (d) whose transmission names it (`{c} DE {r} 5NN {zr}`), where no CQ is heard. Set by
    /// [`mark_ambiguous`].
    pub ambiguous_role: bool,
}

impl Exchange {
    /// Whether the exchange is on the ceiling: the heard words do not give its sender or its role (see the two flags).
    pub fn ambiguous(&self) -> bool {
        self.ambiguous_sender || self.ambiguous_role
    }
}

/// The truth of one QSO.
#[derive(Clone, Debug, PartialEq)]
pub struct Qso {
    /// The index of the QSO in the session.
    pub index: usize,
    /// The station that runs (the QSO's run station).
    pub run_station: String,
    /// The station that is worked (the caller).
    pub caller: String,
    /// The field of the run station's exchange.
    pub run_field: Option<String>,
    /// The field of the caller's exchange.
    pub caller_field: Option<String>,
    /// The report both sides send.
    pub report: String,
    /// The end of the last transmission of the QSO (ideal seconds).
    pub last_end: f64,
}

/// A generated session of one kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The number of the session in the run (its seed is `seed` forked by it).
    pub index: usize,
    /// The seed of the run.
    pub seed: u64,
    /// The kind of session.
    pub situation: Situation,
    /// The operator's callsign (the recording is made for it, whether or not it is typed on the card).
    pub operator: String,
    /// The callsign typed on the card (empty when the operator did not type it).
    pub own_call: String,
    /// The exchange format name (`rst_zone`).
    pub format: &'static str,
    /// The transmissions in time order.
    pub transmissions: Vec<Transmission>,
    /// The exchanges (reports), in time order.
    pub exchanges: Vec<Exchange>,
    /// The QSOs, in time order.
    pub qsos: Vec<Qso>,
    /// Length of the session in seconds (the last transmission and the tail).
    pub duration_s: f64,
    /// The operator's mode in the truth (`qso-gen-v2-draft`); `None` in `qso-gen-v1-draft`, which has no mode in its truth.
    pub mode: Option<OperatorMode>,
    /// The retunes and the swaps of the session, in time order (`qso-gen-v2-draft`; empty in v1).
    pub events: Vec<SessionEvent>,
}

/// Sets the two ceiling flags of the exchanges of a session (B0 of plan B; the same rule for both generators, from the heard words
/// and the situation only). `ambiguous_sender`: the sender cannot be told even with ideal rules: every caller's exchange in (b) (the
/// operator's transmissions are not heard), and in (c) and (d) the run station's exchange whose transmission does not name it. In
/// (c) and (d) the run station's exchange that names it is `ambiguous_role` (no CQ is heard, so the area depends on the mode). A
/// bare report after an established pair, a repeat after `AGN`, the addressed `<C> 5NN <R>` in a QSO that has a heard CQ, and all
/// other forms are decidable: they are not on the ceiling.
pub(crate) fn mark_ambiguous(
    exchanges: &mut [Exchange],
    txs: &[Transmission],
    situation: Situation,
) {
    let pounce = matches!(situation, Situation::Pounce | Situation::PounceNoCall);
    for e in exchanges.iter_mut() {
        let heard_words = &txs[e.tx].keyed;
        let named = heard_words.split_whitespace().any(|w| w == e.sender.call);
        e.ambiguous_sender = match e.sender.role {
            Role::Caller => situation == Situation::RunRxOnly,
            Role::Run => pounce && !named,
            Role::Operator => false,
        };
        e.ambiguous_role = pounce && e.sender.role == Role::Run && named;
    }
}

/// Generates session number `index` of the run with `seed`. The same `(seed, index)` gives the same session.
pub fn generate(seed: u64, index: usize) -> Session {
    let situation = Situation::for_index(index);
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
        let setup = b.setup(&operator, &dx);
        b.qso(q, &setup);
    }
    let last_end = b.txs.iter().map(|t| t.t_end).fold(0.0, f64::max);
    let mut exchanges = b.exchanges;
    mark_ambiguous(&mut exchanges, &b.txs, situation);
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
        mode: None,
        events: Vec::new(),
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
    now: f64,
    /// The gap before the first transmission of the next QSO.
    qso_gap: f64,
    used: BTreeSet<String>,
    txs: Vec<Transmission>,
    exchanges: Vec<Exchange>,
    qsos: Vec<Qso>,
}

const CQ_CONTEST: &[(f64, &str)] = &[
    (3.0, "CQ TEST {r}"),
    (2.0, "CQ {r} TEST"),
    (1.0, "TEST {r}"),
];
const CQ_RAGCHEW: &[(f64, &str)] = &[(2.0, "CQ DX DE {r} K"), (1.0, "CQ CQ DE {r} {r} K")];
const CQ_PILEUP: &[(f64, &str)] = &[(3.0, "CQ UP {r}"), (1.0, "{r} UP"), (1.0, "CQ DX UP {r}")];
const CALL_CONTEST: &[(f64, &str)] = &[(2.0, "{r} {c}"), (2.0, "{r} DE {c}")];
const CALL_NOCALL: &[(f64, &str)] = &[(2.0, "{r} {c}"), (1.0, "{r}")];
const CALL_RAGCHEW: &[(f64, &str)] = &[(1.0, "{r} DE {c} K")];
const CALL_PILEUP: &[(f64, &str)] = &[(2.0, "{c}"), (2.0, "{r} {c}")];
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
const CLOSE_CONTEST: &[(f64, &str)] = &[(2.0, "TU {c}"), (1.0, "TU"), (1.0, "73")];
const CLOSE_RAGCHEW: &[(f64, &str)] = &[(1.0, "TNX QSO {c} 73 DE {r} SK")];

/// Fills a template: `{r}` the run station, `{c}` the caller, `{zr}` and `{zc}` their fields.
fn fill(template: &str, r: &str, c: &str, zr: &str, zc: &str) -> String {
    template
        .replace("{r}", r)
        .replace("{c}", c)
        .replace("{zr}", zr)
        .replace("{zc}", zc)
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

    /// The parties of the next QSO for the situation.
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
                // a word gap: the space is stamped after its four dits, as the runner of the card stamps it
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
        // the word space that ends the transmission (7 dits after the last character, as the runner keys a word gap): the end of
        // the transmission is this stamp, so the next one cannot begin before it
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

    /// One QSO of the setup: the CQ calls, the pile-up callers, the caller's call, the run's reply, the reports (with AGN repeats in
    /// situation (f)), and the closing.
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
            } else if s.no_call {
                (
                    CQ_CONTEST,
                    CALL_NOCALL,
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
        // the caller's call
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
        let a = sessions(7, 30);
        let b = sessions(7, 30);
        assert_eq!(a, b);
        assert_ne!(sessions(8, 30), a, "another seed gives other sessions");
    }

    #[test]
    fn every_exchange_is_in_the_text_it_belongs_to() {
        for s in sessions(3, 60) {
            for e in &s.exchanges {
                let t = &s.transmissions[e.tx];
                let words: Vec<&str> = t.text.split_whitespace().collect();
                assert!(
                    words.contains(&e.report.as_str()),
                    "report {} in {:?}",
                    e.report,
                    t.text
                );
                if let Some(f) = &e.field {
                    assert!(words.contains(&f.as_str()), "field {f} in {:?}", t.text);
                }
                if !e.bare {
                    assert!(
                        words.contains(&e.sender.call.as_str()),
                        "{} in {:?}",
                        e.sender.call,
                        t.text
                    );
                }
                assert!(
                    t.text.contains(&e.sender.call) == !e.bare,
                    "bare is what the text does not name"
                );
                assert_eq!(t.sender, e.sender);
            }
        }
    }

    #[test]
    fn the_keying_is_in_order_and_has_a_stamp_per_character() {
        for s in sessions(5, 45) {
            let mut last = 0.0;
            for t in &s.transmissions {
                assert!(
                    t.t_start >= last,
                    "a transmission starts after the previous one"
                );
                // the keyed tokens, and the space that ends the transmission (`encode` leaves a trailing space out)
                let tokens = encode(&t.keyed).unwrap_or_default();
                assert_eq!(t.stamps.len(), tokens.len() + 1, "{:?}", t.keyed);
                assert_eq!(
                    t.stamps.last().map(|s| s.0),
                    Some(SPACE),
                    "the transmission ends with its word space"
                );
                for w in t.stamps.windows(2) {
                    assert!(w[1].1 > w[0].1, "stamps grow");
                }
                last = t.t_end;
            }
        }
    }

    #[test]
    fn situations_keep_their_facts() {
        let all = sessions(11, 150);
        for s in all.iter().filter(|s| s.situation == Situation::RunRxOnly) {
            assert!(s
                .transmissions
                .iter()
                .any(|t| t.sender.role == Role::Operator && !t.heard));
            assert!(s
                .transmissions
                .iter()
                .all(|t| t.sender.role != Role::Operator || !t.heard));
        }
        for s in all
            .iter()
            .filter(|s| matches!(s.situation, Situation::PounceNoCall | Situation::Pileup))
        {
            assert!(s.own_call.is_empty());
        }
        for s in all.iter().filter(|s| s.situation == Situation::Pounce) {
            assert!(s.transmissions.iter().all(|t| !t.text.starts_with("CQ")));
        }
        for s in all.iter().filter(|s| s.situation == Situation::Pauses) {
            for w in s.transmissions.windows(2) {
                if w[0].qso == w[1].qso && w[0].qso.is_some() {
                    let gap = w[1].t_start - w[0].t_end;
                    assert!(
                        (PAUSE_GAP_S.0 - 1e-9..=PAUSE_GAP_S.1 + 1e-9).contains(&gap),
                        "gap {gap}"
                    );
                }
            }
        }
        for s in all.iter().filter(|s| s.situation == Situation::Speed(14)) {
            assert!(s.transmissions.iter().any(|t| t.keyed.len() > 2));
        }
        assert!(all
            .iter()
            .any(|s| s.transmissions.iter().any(|t| t.damage == Some("corrupt"))));
        assert!(all
            .iter()
            .any(|s| s.transmissions.iter().any(|t| t.damage == Some("lost"))));
    }

    #[test]
    fn every_situation_has_exchanges() {
        let all = sessions(2, 15);
        for s in &all {
            assert!(
                !s.exchanges.is_empty(),
                "{} has exchanges",
                s.situation.name()
            );
            assert!(s.duration_s > 0.0);
        }
        assert_eq!(Situation::for_index(14), Situation::Ragchew);
        assert_eq!(Situation::Speed(14).name(), "h-wpm14");
    }

    #[test]
    fn the_qso_truth_names_the_run_station_and_its_caller() {
        for s in sessions(9, 15) {
            for q in &s.qsos {
                assert_ne!(q.run_station, q.caller);
                assert!(s
                    .exchanges
                    .iter()
                    .any(|e| e.qso == q.index && e.sender.call == q.run_station));
            }
        }
    }
}
