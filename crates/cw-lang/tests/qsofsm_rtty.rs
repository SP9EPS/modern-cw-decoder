#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The QSO phase and the roles on RTTY text (T52.3): the same automaton as for CW ([`QsoFsm`]), fed with the characters of an
//! RTTY receiver (every line ends with a line break), measured on synthetic exchanges of two kinds: a contest QSO of a running
//! station and a ragchew QSO that opens with `CQ CQ DE <call> K`. The exchanges are generated here from `cw_core::rng::Rng`
//! (seeds below), so the set is the same on every run.
//!
//! The thresholds were written in `docs/QUESTIONS.md` (entry "T52.3: progi") before the code. Whether the CW behaviour of the
//! automaton stayed the same is checked by [`cw_streams_give_the_pinned_digest`]: a digest of every card state over a fixed set of
//! CW streams (and of RTTY-shaped streams read as CW), computed with the code of the commit before T52.3 and pinned here.

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};
use cw_lang::card::{AreaCall, CardState, Mode, Phase};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::qso::{CardEngine, QsoBank};
use cw_lang::qsofsm::{QsoFsm, TextSource};

/// Calls the generator draws from (none is the operator's own, `SP9XYZ`).
const CALLS: [&str; 24] = [
    "DL1ABC", "S52AB", "SP9ABC", "OK1ABC", "G3XYZ", "F5ABC", "UA3DEF", "I2ABC", "HB9XYZ", "OH2ABC",
    "SM5ABC", "PA3ABC", "ON4ABC", "LZ1ABC", "YU1ABC", "9A1ABC", "EA3ABC", "CT1ABC", "OE3ABC",
    "SP1XYZ", "DJ2ABC", "DL9XYZ", "W1AW", "K3LR",
];
const NAMES: [&str; 8] = ["HANS", "JOZE", "PETR", "ANNA", "MARK", "JAN", "OLE", "TOM"];
const QTHS: [&str; 6] = ["BERLIN", "LJUBLJANA", "WARSAW", "PRAHA", "OSLO", "WIEN"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Contest,
    Ragchew,
}

/// One generated QSO as the lines of text that were sent over the air, in order.
#[derive(Clone, Debug)]
struct Qso {
    kind: Kind,
    /// The station that called CQ and the station that answered.
    run: String,
    caller: String,
    lines: Vec<String>,
    /// Index of the first line that closes the QSO (`TU`, `73`, `SK`).
    first_close: usize,
    /// Pause (stream seconds) after each line.
    gaps: Vec<f64>,
}

fn pick_pair(rng: &mut Rng) -> (String, String) {
    let a = *rng.pick(&CALLS);
    loop {
        let b = *rng.pick(&CALLS);
        if b != a {
            return (a.to_string(), b.to_string());
        }
    }
}

fn gen_contest(seed: u64) -> Qso {
    let mut rng = Rng::from_seed(seed);
    let (a, b) = pick_pair(&mut rng);
    let z1 = rng.int_range(1, 40);
    let z2 = rng.int_range(1, 40);
    let ryry = if rng.bool(0.3) { "RYRYRYRYRYRY " } else { "" };
    let cq = match rng.int_range(0, 3) {
        0 => format!("{ryry}CQ TEST {a} {a}"),
        1 => format!("{ryry}CQ TEST {a} {a} TEST"),
        2 => format!("{ryry}CQ TEST {a} {a} CQ"),
        _ => format!("{ryry}CQ TEST {a} {a} {a}"),
    };
    let l2 = match rng.int_range(0, 2) {
        0 => b.clone(),
        1 => format!("{b} {b}"),
        _ => format!("{a} {b}"),
    };
    let l3 = if rng.bool(0.5) {
        format!("{b} 599 {z1:02} {z1:02} {a}")
    } else {
        format!("{b} 599 {z1:02} {z1:02}")
    };
    let l4 = match rng.int_range(0, 2) {
        0 => format!("{a} 599 {z2:02} {z2:02}"),
        1 => format!("R 599 {z2:02} {z2:02}"),
        _ => format!("{a} 5NN {z2:02}"),
    };
    let l5 = match rng.int_range(0, 3) {
        0 => format!("TU {a}"),
        1 => format!("TU {a} TEST"),
        2 => format!("{b} TU {a}"),
        _ => "TU".to_string(),
    };
    let lines = vec![cq, l2, l3, l4, l5];
    let gaps = (0..5).map(|_| rng.range(1.0, 4.0)).collect();
    Qso {
        kind: Kind::Contest,
        run: a,
        caller: b,
        first_close: 4,
        lines,
        gaps,
    }
}

fn gen_ragchew(seed: u64) -> Qso {
    let mut rng = Rng::from_seed(seed);
    let (a, b) = pick_pair(&mut rng);
    let n1 = *rng.pick(&NAMES);
    let n2 = *rng.pick(&NAMES);
    let q1 = *rng.pick(&QTHS);
    let q2 = *rng.pick(&QTHS);
    let ryry = if rng.bool(0.3) {
        "RYRYRYRYRYRY RYRYRYRYRYRY\n"
    } else {
        ""
    };
    let cq = match rng.int_range(0, 3) {
        0 => format!("CQ CQ DE {a} {a} K"),
        1 => format!("CQ CQ CQ DE {a} {a} {a} PSE K"),
        2 => format!("CQ DE {a} {a} K"),
        _ => format!("CQ CQ CQ CQ DE {a} {a} {a} KN"),
    };
    let l2 = match rng.int_range(0, 2) {
        0 => format!("{a} DE {b} {b} PSE K"),
        1 => format!("{a} DE {b} K"),
        _ => format!("{a} {a} DE {b} {b} K"),
    };
    let l3 =
        format!("{b} DE {a} GM OM TNX FER CALL UR RST 599 599 NAME {n1} {n1} QTH {q1} {q1} HW? K");
    let l4 = format!("{a} DE {b} R TNX {n1} UR RST 579 579 NAME {n2} QTH {q2} K");
    let l5 = format!("{b} DE {a} R FB {n2} TNX FER INFO K");
    let c1 = match rng.int_range(0, 3) {
        0 => format!("{b} DE {a} QSL 73 TU SK"),
        1 => format!("{b} DE {a} R FB 73 SK"),
        2 => format!("{b} DE {a} 73 SK"),
        _ => format!("{b} DE {a} TNX FER QSO 73 SK"),
    };
    let c2 = match rng.int_range(0, 2) {
        0 => format!("{a} DE {b} 73 SK"),
        1 => format!("{a} DE {b} QSL 73 SK"),
        _ => format!("{a} DE {b} TU 73 SK"),
    };
    let mut lines: Vec<String> = Vec::new();
    // the filler line is a line of its own
    if !ryry.is_empty() {
        lines.push("RYRYRYRYRYRY RYRYRYRYRYRY".to_string());
    }
    let off = lines.len();
    lines.extend([cq, l2, l3, l4, l5, c1, c2]);
    let n = lines.len();
    let gaps = (0..n).map(|_| rng.range(1.0, 4.0)).collect();
    Qso {
        kind: Kind::Ragchew,
        run: a,
        caller: b,
        first_close: off + 5,
        lines,
        gaps,
    }
}

/// The character stream of one line: RTTY (a line break at the start and at the end, `CR LF` as two breaks) or CW (the words and a
/// space after the last one). Returns the time after the line.
fn feed_line(f: &mut QsoFsm, text: &str, t0: f64, rtty: bool) -> f64 {
    let step = if rtty { 0.165 } else { 0.1 };
    let mut t = t0;
    let push = |f: &mut QsoFsm, c: DecodedChar| f.push(0, &c);
    if rtty {
        push(f, DecodedChar::line_break(t, 0.9));
        t += step;
    }
    for x in text.chars() {
        let tok = if x == ' ' {
            SPACE
        } else {
            encode(&x.to_string()).unwrap()[0]
        };
        push(f, DecodedChar::new(tok, t, 0.9));
        t += step;
    }
    if rtty {
        push(f, DecodedChar::line_break(t, 0.9));
        t += step;
        push(f, DecodedChar::line_break(t, 0.9));
        t += step;
    } else {
        push(f, DecodedChar::new(SPACE, t, 0.9));
        t += step;
    }
    t
}

/// Ticks the machine every 0.25 s from `from` to `to`.
fn tick_until(f: &mut QsoFsm, from: f64, to: f64) {
    let mut t = from;
    while t < to {
        t += 0.25;
        f.tick(t);
    }
}

/// What one QSO read gave.
#[derive(Debug, Default)]
struct Outcome {
    /// After the CQ line: the phase is `RunKnown` and the run station is the one that called CQ.
    cq_line_ok: bool,
    /// At the end: the run station is the one that called CQ and the caller area holds the answering station.
    roles_ok: bool,
    /// The phase after the last line and a pause of 3 s is `Closed`, and it was `Closed` after the first closing line too.
    closed_ok: bool,
    /// The phase was `Closed` after a line before the first closing line.
    early_close: bool,
}

fn known(c: &AreaCall) -> Option<&str> {
    match c {
        AreaCall::Known { call, .. } => Some(call.as_str()),
        _ => None,
    }
}

/// Reads one QSO through a fresh machine. `rtty`: the stream is RTTY-shaped and the machine is told so.
fn read_qso(q: &Qso, rtty: bool, tell: bool) -> Outcome {
    let fmt = if q.kind == Kind::Contest {
        ExchangeFormat::RstZone
    } else {
        ExchangeFormat::RstAny
    };
    let mut f = QsoFsm::new(fmt, "SP9XYZ");
    f.set_mode(Mode::Listen);
    if tell {
        set_rtty(&mut f);
    }
    let mut t = 0.5;
    let mut o = Outcome::default();
    let cq_index = q.lines.iter().position(|l| l.contains("CQ")).unwrap_or(0);
    let mut closed_after_first = false;
    for (i, line) in q.lines.iter().enumerate() {
        t = feed_line(&mut f, line, t, rtty);
        let end = t;
        // the state at the end of the line (the engine ticks all the time; the first look is 0.3 s after the line)
        tick_until(&mut f, end, end + 0.3);
        let s: CardState = f.state();
        if i == cq_index {
            o.cq_line_ok = s.phase == Phase::RunKnown && known(&s.run.call) == Some(q.run.as_str());
        }
        if i < q.first_close && s.phase == Phase::Closed {
            o.early_close = true;
        }
        let gap_to = if i + 1 == q.lines.len() {
            end + 3.0
        } else {
            end + q.gaps[i]
        };
        tick_until(&mut f, end + 0.3, gap_to);
        if i == q.first_close {
            closed_after_first = f.state().phase == Phase::Closed;
        }
        t = gap_to;
    }
    let s = f.state();
    o.closed_ok = closed_after_first && s.phase == Phase::Closed;
    o.roles_ok = known(&s.run.call) == Some(q.run.as_str())
        && known(&s.caller.call) == Some(q.caller.as_str());
    o
}

fn set_rtty(f: &mut QsoFsm) {
    f.set_source(TextSource::Rtty);
}

fn set_of(n_each: u64) -> Vec<Qso> {
    let mut v = Vec::new();
    for i in 0..n_each {
        v.push(gen_contest(5_230_000 + i));
    }
    for i in 0..n_each {
        v.push(gen_ragchew(5_231_000 + i));
    }
    v
}

/// FNV-1a over bytes.
fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// A digest of every card state (`Debug` of [`CardState`]) a machine in the default source gives on the generated QSOs: the CW-shaped
/// and the RTTY-shaped stream of each, in the three modes of the operator. The value in [`CW_DIGEST`] was computed with the code of
/// the commit before T52.3, so a rule that changed the CW behaviour (or the behaviour with the default source) changes the digest.
fn cw_digest() -> (u64, usize) {
    let qsos = set_of(60);
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut states = 0usize;
    for q in &qsos {
        for rtty_shape in [false, true] {
            for mode in [Mode::Listen, Mode::Run, Mode::SnP] {
                let fmt = if q.kind == Kind::Contest {
                    ExchangeFormat::RstZone
                } else {
                    ExchangeFormat::RstAny
                };
                let mut f = QsoFsm::new(fmt, "SP9XYZ");
                f.set_mode(mode);
                let mut t = 0.5;
                for (i, line) in q.lines.iter().enumerate() {
                    t = feed_line(&mut f, line, t, rtty_shape);
                    let end = t;
                    tick_until(&mut f, end, end + 0.3);
                    fnv(&mut h, format!("{:?}", f.state()).as_bytes());
                    let gap_to = if i + 1 == q.lines.len() {
                        end + 3.0
                    } else {
                        end + q.gaps[i]
                    };
                    tick_until(&mut f, end + 0.3, gap_to);
                    fnv(&mut h, format!("{:?}", f.state()).as_bytes());
                    states += 2;
                    t = gap_to;
                }
            }
        }
    }
    (h, states)
}

/// The pinned digest of [`cw_digest`], computed with the code of the commit before T52.3 (`df19d74`).
const CW_DIGEST: u64 = 0xe16b_5239_7b44_761f;
/// How many card states the digest covers.
const CW_DIGEST_STATES: usize = 8880;

/// Q5 of the thresholds: with the default source (CW) nothing changed, bit for bit, on CW-shaped and on RTTY-shaped streams, in all
/// three modes of the operator.
#[test]
fn cw_streams_give_the_pinned_digest() {
    let (h, n) = cw_digest();
    assert_eq!(n, CW_DIGEST_STATES);
    assert_eq!(h, CW_DIGEST, "the card of the CW source changed: {h:#018x}");
}

/// Q1 to Q4 of the thresholds, on 120 generated QSOs (60 contest, 60 ragchew), RTTY source.
#[test]
fn the_rtty_set_meets_the_thresholds() {
    let qsos = set_of(60);
    assert_eq!(qsos.len(), 120);
    // [cq_line, roles, closed, early close] per kind
    let mut c = [[0usize; 4]; 2];
    for q in &qsos {
        let o = read_qso(q, true, true);
        let k = usize::from(q.kind == Kind::Ragchew);
        for (j, b) in [o.cq_line_ok, o.roles_ok, o.closed_ok, o.early_close]
            .into_iter()
            .enumerate()
        {
            c[k][j] += usize::from(b);
        }
    }
    println!("contest {:?} ragchew {:?}", c[0], c[1]);
    for (j, name) in [
        "Q1 run named after the CQ line",
        "Q2 roles at the end",
        "Q3 closed",
    ]
    .iter()
    .enumerate()
    {
        assert!(
            c[0][j] + c[1][j] >= 108,
            "{name}: {} of 120",
            c[0][j] + c[1][j]
        );
        assert!(
            c[0][j] >= 48 && c[1][j] >= 48,
            "{name}: contest {} ragchew {} of 60",
            c[0][j],
            c[1][j]
        );
    }
    assert!(
        c[0][3] + c[1][3] <= 6,
        "Q4 early close: {}",
        c[0][3] + c[1][3]
    );
}

/// The same generated QSOs read as CW (the default source) are not read like RTTY: the set below must stay at the baseline.
#[test]
fn the_default_source_does_not_get_the_rtty_rules() {
    let mut run_named = 0;
    for q in set_of(60) {
        run_named += usize::from(read_qso(&q, true, false).cq_line_ok);
    }
    // measured before T52.3: 36 of 120 (the contest lines only); the ragchew `CQ CQ DE <call>` names nobody in CW
    assert_eq!(run_named, 36);
}

fn fsm_rtty() -> QsoFsm {
    let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
    set_rtty(&mut f);
    f
}

/// Feeds the lines, one after the other, as RTTY lines (breaks at both ends), 3 s apart, with the engine's ticks in between.
fn lines_rtty(f: &mut QsoFsm, lines: &[&str]) -> f64 {
    let mut t = 0.5;
    for l in lines {
        t = feed_line(f, l, t, true);
        tick_until(f, t, t + 3.0);
        t += 3.0;
    }
    t
}

#[test]
fn the_source_is_cw_by_default_and_survives_a_fresh_card() {
    let mut f = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
    assert_eq!(f.source(), TextSource::Cw);
    set_rtty(&mut f);
    assert_eq!(f.source(), TextSource::Rtty);
    assert_eq!(f.fresh().source(), TextSource::Rtty);
}

#[test]
fn cq_de_call_names_the_run_station_on_rtty_but_not_on_cw() {
    for line in [
        "CQ CQ DE DL1ABC DL1ABC K",
        "CQ DE DL1ABC K",
        "CQ CQ CQ DE DL1ABC DL1ABC DL1ABC PSE K",
    ] {
        let mut f = fsm_rtty();
        lines_rtty(&mut f, &[line]);
        let s = f.state();
        assert_eq!(s.phase, Phase::RunKnown, "{line}");
        assert_eq!(known(&s.run.call), Some("DL1ABC"), "{line}");
        let mut c = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
        let t = feed_line(&mut c, line, 0.5, false);
        tick_until(&mut c, t, t + 3.0);
        assert_eq!(c.state().phase, Phase::CqHeard, "CW: {line}");
    }
}

#[test]
fn cq_de_names_nobody_when_the_word_after_de_is_not_a_call() {
    let mut f = fsm_rtty();
    lines_rtty(&mut f, &["CQ DE K"]);
    assert_eq!(f.state().phase, Phase::CqHeard);
}

#[test]
fn a_cq_that_ends_the_line_keeps_the_station_of_the_line_on_rtty() {
    let mut f = fsm_rtty();
    lines_rtty(&mut f, &["CQ TEST DL1ABC DL1ABC CQ"]);
    let s = f.state();
    assert_eq!(
        (s.phase, known(&s.run.call)),
        (Phase::RunKnown, Some("DL1ABC"))
    );
    // on CW the same line (a CW stream with the last word closed by a space) ends with the run station not named: unchanged
    let mut c = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
    let t = feed_line(&mut c, "CQ TEST DL1ABC DL1ABC CQ", 0.5, false);
    tick_until(&mut c, t, t + 3.0);
    assert_eq!(c.state().phase, Phase::CqHeard);
}

#[test]
fn a_second_cq_line_is_a_new_qso_also_on_rtty() {
    let mut f = fsm_rtty();
    lines_rtty(&mut f, &["CQ TEST DL1ABC DL1ABC CQ", "CQ TEST S52AB S52AB"]);
    let s = f.state();
    assert_eq!(known(&s.run.call), Some("S52AB"));
    assert_eq!(s.qso_id, 2);
}

#[test]
fn the_ryry_line_is_filling_and_does_not_start_anything() {
    let mut f = fsm_rtty();
    lines_rtty(&mut f, &["RYRYRYRYRYRY RYRYRYRYRYRY", "YRYRYRYR"]);
    let s = f.state();
    assert_eq!((s.phase, s.qso_id), (Phase::Empty, 0));
    lines_rtty(&mut f, &["RYRYRYRYRYRY CQ TEST DL1ABC DL1ABC TEST"]);
    let s = f.state();
    assert_eq!(
        (s.phase, known(&s.run.call)),
        (Phase::RunKnown, Some("DL1ABC"))
    );
    // words that only look like it are words: `RY` is too short, `RRRR` does not alternate
    for w in ["RY", "RRRR", "RYRYX"] {
        let mut g = fsm_rtty();
        lines_rtty(&mut g, &[w]);
        assert_eq!(g.state().phase, Phase::Empty, "{w}");
    }
}

#[test]
fn seventy_three_and_sk_close_the_qso_on_rtty_and_qsl_alone_does_not() {
    let start = [
        "CQ CQ DE DL1ABC DL1ABC K",
        "DL1ABC DE S52AB S52AB K",
        "S52AB DE DL1ABC UR RST 599 599 NAME HANS K",
        "DL1ABC DE S52AB UR RST 579 579 NAME JOZE K",
    ];
    for (closing, closes) in [
        ("S52AB DE DL1ABC QSL 73 TU SK", true),
        ("S52AB DE DL1ABC 73 SK", true),
        ("S52AB DE DL1ABC R 73", true),
        ("S52AB DE DL1ABC SK", true),
        ("S52AB DE DL1ABC QSL", false),
        ("S52AB DE DL1ABC R FB", false),
    ] {
        let mut f = fsm_rtty();
        lines_rtty(&mut f, &start);
        assert_eq!(f.state().phase, Phase::InExchange, "{closing}");
        lines_rtty(&mut f, &[closing]);
        let want = if closes {
            Phase::Closed
        } else {
            Phase::InExchange
        };
        assert_eq!(f.state().phase, want, "{closing}");
    }
}

#[test]
fn a_seventy_three_or_sk_that_is_the_exchange_field_does_not_close_the_qso() {
    // serial number 73 (CQ WPX RTTY) and Saskatchewan (ARRL RTTY Roundup) are the field, not a farewell
    for (format, exchange) in [
        (ExchangeFormat::RstSerial, "S52AB 599 73 73"),
        (
            ExchangeFormat::RstList(vec!["SK".into(), "ON".into()]),
            "S52AB 599 SK SK",
        ),
    ] {
        let mut f = QsoFsm::new(format, "SP9XYZ");
        set_rtty(&mut f);
        lines_rtty(&mut f, &["CQ TEST DL1ABC DL1ABC", "S52AB", exchange]);
        assert_eq!(f.state().phase, Phase::InExchange, "{exchange}");
        // the farewell after the exchange still closes it
        lines_rtty(&mut f, &["S52AB TU 73"]);
        assert_eq!(f.state().phase, Phase::Closed, "{exchange}");
    }
}

#[test]
fn the_second_field_of_cq_ww_rtty_is_read_on_the_card_and_does_not_close_the_qso() {
    // T52.9: zone and state or province after the report, in either order; a `SK` or `73` among them is a field, not a farewell
    let two = || {
        ExchangeFormat::AllOf(vec![
            ExchangeFormat::RstZone,
            ExchangeFormat::RstList(vec!["CA".into(), "SK".into(), "ON".into()]),
        ])
    };
    for (exchange, second) in [
        ("S52AB 599 05 CA 05 CA", "CA"),
        ("S52AB 599 SK 05 SK 05", "SK"),
        ("S52AB 599 05 SK SK", "SK"),
    ] {
        let mut f = QsoFsm::new(two(), "SP9XYZ");
        set_rtty(&mut f);
        lines_rtty(&mut f, &["CQ TEST DL1ABC DL1ABC", "S52AB", exchange]);
        assert_eq!(f.state().phase, Phase::InExchange, "{exchange}");
        let areas = f.areas_old();
        let v = areas
            .caller
            .exchange
            .as_ref()
            .or(areas.run.exchange.as_ref())
            .expect("an exchange");
        assert_eq!(v.field.as_deref(), Some("05"), "{exchange}: {v:?}");
        assert_eq!(v.field2.as_deref(), Some(second), "{exchange}: {v:?}");
        lines_rtty(&mut f, &["S52AB TU 73"]);
        assert_eq!(f.state().phase, Phase::Closed, "{exchange}");
    }
    // an exchange of one field has no second one on the card
    let mut f = fsm_rtty();
    lines_rtty(
        &mut f,
        &["CQ TEST DL1ABC DL1ABC", "S52AB", "S52AB 599 05 05 CA"],
    );
    let areas = f.areas_old();
    for a in [&areas.caller, &areas.run] {
        if let Some(v) = &a.exchange {
            assert_eq!((v.field2.as_deref(), v.field2_seen), (None, 0), "{v:?}");
        }
    }
}

#[test]
fn the_farewell_of_the_other_station_keeps_the_qso_closed() {
    let mut f = fsm_rtty();
    lines_rtty(
        &mut f,
        &[
            "CQ CQ DE DL1ABC DL1ABC K",
            "DL1ABC DE S52AB S52AB K",
            "S52AB DE DL1ABC UR RST 599 599 K",
            "DL1ABC DE S52AB UR RST 579 579 K",
            "S52AB DE DL1ABC 73 SK",
            "DL1ABC DE S52AB 73 SK",
        ],
    );
    let s = f.state();
    assert_eq!(s.phase, Phase::Closed);
    assert_eq!(known(&s.run.call), Some("DL1ABC"));
    assert_eq!(known(&s.caller.call), Some("S52AB"));
    // another station's CQ afterwards is a new QSO, as ever
    lines_rtty(&mut f, &["CQ CQ DE OK1ABC OK1ABC K"]);
    let s = f.state();
    assert_eq!(
        (s.phase, known(&s.run.call)),
        (Phase::RunKnown, Some("OK1ABC"))
    );
}

#[test]
fn a_line_break_ends_the_over_at_once_on_rtty_and_not_on_cw() {
    let lines = [
        "CQ TEST DL1ABC DL1ABC",
        "S52AB",
        "S52AB 599 15 15",
        "R 599 14 14",
        "TU DL1ABC",
    ];
    let mut f = fsm_rtty();
    let mut t = 0.5;
    for l in lines {
        t = feed_line(&mut f, l, t, true) + 2.0;
    }
    // the clock has not run since the last break: the line ended it
    assert_eq!(f.state().phase, Phase::Closed);
    // the same characters read as CW: the over ends only when the clock passes the over gap
    let mut c = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
    let mut t = 0.5;
    for l in lines {
        t = feed_line(&mut c, l, t, true) + 2.0;
    }
    assert_ne!(c.state().phase, Phase::Closed);
}

#[test]
fn the_caller_of_an_open_rtty_qso_stays_on_the_card_past_the_exchange_window() {
    let mut f = fsm_rtty();
    let lines = [
        "CQ CQ DE DL1ABC DL1ABC K",
        "S52AB DE DL1ABC UR RST 599 599 K",
        "DL1ABC DE S52AB UR RST 579 579 K",
    ];
    let t = lines_rtty(&mut f, &lines);
    assert_eq!(known(&f.state().caller.call), Some("S52AB"));
    tick_until(&mut f, t, t + 45.0);
    assert_eq!(known(&f.state().caller.call), Some("S52AB"));
    // the same text as CW (the exchange window of 30 s): the caller has gone to the list
    let mut c = QsoFsm::new(ExchangeFormat::RstZone, "SP9XYZ");
    let mut t = 0.5;
    for l in lines {
        t = feed_line(&mut c, l, t, true) + 3.0;
        tick_until(&mut c, t - 3.0, t);
    }
    assert!(known(&c.state().caller.call).is_some());
    tick_until(&mut c, t, t + 45.0);
    assert_eq!(c.state().caller.call, AreaCall::Empty);
}

#[test]
fn the_bank_hands_the_source_to_its_automata() {
    let mut b = QsoBank::new(ExchangeFormat::RstZone, "SP9XYZ");
    assert_eq!(b.source(), TextSource::Cw);
    b.set_source(TextSource::Rtty);
    b.set_engine(CardEngine::Automaton);
    assert_eq!(b.automaton().map(QsoFsm::source), Some(TextSource::Rtty));
    b.set_per_channel(true);
    b.set_collect_channels(true);
    let t = {
        let mut t = 0.5;
        for x in "CQ CQ DE DL1ABC DL1ABC K".chars() {
            let tok = if x == ' ' {
                SPACE
            } else {
                encode(&x.to_string()).unwrap()[0]
            };
            b.push(3, &DecodedChar::new(tok, t, 0.9));
            t += 0.165;
        }
        b.push(3, &DecodedChar::line_break(t, 0.9));
        t
    };
    b.tick(t + 3.0);
    let s = b.shadow_state().unwrap();
    assert_eq!(
        (s.phase, known(&s.run.call)),
        (Phase::RunKnown, Some("DL1ABC"))
    );
    assert!(b
        .automaton_channels()
        .all(|(_, a)| a.source() == TextSource::Rtty));
    assert_eq!(b.fresh().source(), TextSource::Rtty);
    b.set_source(TextSource::Cw);
    assert_eq!(b.automaton().map(QsoFsm::source), Some(TextSource::Cw));
}

/// The Radar's phase of an RTTY line (T50.2; thresholds F4 in `docs/QUESTIONS.md`, entry "T50.1 i T50.2: pomiar bazowy, kontrakty i
/// progi przed kodem"): the board reads the same 120 QSOs, a line at a time with the line breaks of the receiver, and its phase is
/// looked at 0.3 s after each line.
#[test]
fn the_radar_reads_the_phase_of_rtty_lines() {
    use cw_lang::radar::{PhaseKind, RadarBoard, RttyParams};
    let qsos = set_of(60);
    let (mut cq_ok, mut cq_n, mut close_ok, mut close_n, mut early, mut early_n) =
        (0, 0, 0, 0, 0, 0);
    for q in &qsos {
        let fmt = if q.kind == Kind::Contest {
            ExchangeFormat::RstZone
        } else {
            ExchangeFormat::RstAny
        };
        let mut b = RadarBoard::new();
        b.configure(fmt, "SP9XYZ");
        b.set_rtty(Some(RttyParams {
            baud: 45.45,
            shift_hz: 170.0,
        }));
        b.on_opened(1, 2210.0, 0.0);
        let cq_index = q.lines.iter().position(|l| l.contains("CQ")).unwrap_or(0);
        let mut t = 0.5;
        for (i, line) in q.lines.iter().enumerate() {
            // the characters of the line as `feed_line` makes them, for the board
            let step = 0.165;
            b.on_char(1, &DecodedChar::line_break(t, 0.9));
            t += step;
            for x in line.chars() {
                let tok = if x == ' ' {
                    SPACE
                } else {
                    encode(&x.to_string()).unwrap()[0]
                };
                b.on_char(1, &DecodedChar::new(tok, t, 0.9));
                t += step;
            }
            b.on_char(1, &DecodedChar::line_break(t, 0.9));
            t += step;
            b.on_char(1, &DecodedChar::line_break(t, 0.9));
            t += step;
            let mut tk = t;
            while tk < t + 0.3 {
                tk += 0.25;
                b.tick(tk);
            }
            let kind = b.phase(1).map(|p| p.kind);
            if i == cq_index {
                cq_n += 1;
                cq_ok += usize::from(kind == Some(PhaseKind::Cq));
            }
            if i == q.first_close {
                close_n += 1;
                close_ok += usize::from(kind == Some(PhaseKind::Closing));
            }
            if i < q.first_close {
                early_n += 1;
                early += usize::from(kind == Some(PhaseKind::Closing));
            }
            t += q.gaps[i];
            b.tick(t);
        }
    }
    println!("F4: cq {cq_ok}/{cq_n}, closing {close_ok}/{close_n}, closing shown early {early}/{early_n}");
    assert!(
        cq_ok * 100 >= cq_n * 90,
        "CQ line read as CQ: {cq_ok} of {cq_n}"
    );
    assert!(
        close_ok * 100 >= close_n * 85,
        "closing line read as the probable end: {close_ok} of {close_n}"
    );
    assert!(
        early * 100 <= early_n * 5,
        "probable end shown before the closing line: {early} of {early_n}"
    );
}
