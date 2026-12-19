//! RTTY benchmark sets `rtty-awgn-v1`, `rtty-contest-v1`, `rtty-oov-v1` (M36, T36.3, SPEC §17.8).
//! Frozen (`crates/cw-sim/tests/frozen.rs`) on 2026-11-29 after the verdicts of PK A and PK B, which
//! used them under the draft names `rtty-*-draft` (same clips, bit for bit). A change = a new name.

use crate::rtty::{Idle, RttyFading, RttyScenario, RttyTx, RTTY_CENTER_HZ};
use crate::textgen::gen_callsign;
use cw_core::rng::{mix, Rng};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Seed base of the draft sets.
pub const RTTY_SET_SEED: u64 = 20_261_129;
/// Seed of the callsign book of the contest set.
pub const RTTY_BOOK_SEED: u64 = 20_261_130;
/// Number of callsigns in the book.
pub const RTTY_BOOK_SIZE: usize = 2000;
/// Clips per cell.
pub const RTTY_CLIPS_PER_CELL: u32 = 30;
/// SNR grid (SPEC §5 / §17.6), dB.
pub const RTTY_SNRS: [f64; 10] = [-14.0, -12.0, -10.0, -8.0, -6.0, -4.0, -2.0, 0.0, 2.0, 4.0];

/// Which set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RttySet {
    /// Random text, AWGN.
    Awgn,
    /// Contest messages with callsigns from the book.
    Contest,
    /// Contest messages with callsigns that are not in the book (circularity control).
    Oov,
}

impl RttySet {
    /// Set name.
    pub fn name(self) -> &'static str {
        match self {
            RttySet::Awgn => "rtty-awgn-v1",
            RttySet::Contest => "rtty-contest-v1",
            RttySet::Oov => "rtty-oov-v1",
        }
    }

    /// Parses a set name.
    pub fn from_name(s: &str) -> Option<Self> {
        [RttySet::Awgn, RttySet::Contest, RttySet::Oov]
            .into_iter()
            .find(|x| x.name() == s)
    }

    fn seed_tag(self) -> u64 {
        match self {
            RttySet::Awgn => 1,
            RttySet::Contest => 2,
            RttySet::Oov => 3,
        }
    }
}

/// Propagation condition of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RttyCond {
    /// AWGN only.
    Awgn,
    /// Two-path selective fading (CCIR "poor": 2 ms, 1 Hz).
    Fade,
}

impl RttyCond {
    /// Condition name.
    pub fn name(self) -> &'static str {
        match self {
            RttyCond::Awgn => "awgn",
            RttyCond::Fade => "fade",
        }
    }
}

/// One cell: set, condition, SNR.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyCell {
    /// The set.
    pub set: RttySet,
    /// Condition.
    pub cond: RttyCond,
    /// Index into [`RTTY_SNRS`].
    pub snr_idx: usize,
}

impl RttyCell {
    /// SNR of the cell, dB.
    pub fn snr_db(&self) -> f64 {
        RTTY_SNRS.get(self.snr_idx).copied().unwrap_or(0.0)
    }

    /// Cell name, e.g. `fade/-6`.
    pub fn name(&self) -> String {
        format!("{}/{}", self.cond.name(), self.snr_db())
    }
}

/// The cells of a set, in report order.
pub fn rtty_cells(set: RttySet) -> Vec<RttyCell> {
    let conds: &[RttyCond] = match set {
        RttySet::Awgn => &[RttyCond::Awgn],
        RttySet::Contest | RttySet::Oov => &[RttyCond::Awgn, RttyCond::Fade],
    };
    conds
        .iter()
        .flat_map(|&cond| (0..RTTY_SNRS.len()).map(move |snr_idx| RttyCell { set, cond, snr_idx }))
        .collect()
}

/// Kind of contest message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RttyMsg {
    /// `CQ TEST <me> <me> CQ`
    Cq,
    /// `<me> <me>`
    Answer,
    /// `<them> 599 <x> <x> <me>` (run station)
    RunExchange,
    /// `TU 599 <x> <x> <me>` (search and pounce)
    SpExchange,
    /// `TU <me> TEST`
    Tu,
    /// Random words, letters and figures (the AWGN set).
    Random,
}

/// The exchange field kind of a contest clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RttyExchangeKind {
    /// CQ zone 1–40 (two digits).
    Zone,
    /// Serial number 1–1999 (three or four digits).
    Serial,
}

/// The exchange a contest clip carries (for the "whole exchange correct" measure).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyExchange {
    /// Field kind.
    pub kind: RttyExchangeKind,
    /// The report as sent.
    pub report: String,
    /// The field as sent.
    pub field: String,
}

/// One clip of a set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyClip {
    /// Set name.
    pub set: String,
    /// Cell name.
    pub cell: String,
    /// Clip index in the cell.
    pub clip: u32,
    /// Message kind.
    pub msg: RttyMsg,
    /// Callsigns in the text (the sender's first when it sends it).
    pub callsigns: Vec<String>,
    /// Exchange carried, if any.
    pub exchange: Option<RttyExchange>,
    /// The scenario to render.
    pub scenario: RttyScenario,
}

/// The callsign book of the contest set: [`RTTY_BOOK_SIZE`] distinct generated callsigns, sorted.
pub fn rtty_book() -> Vec<String> {
    let mut rng = Rng::from_seed(RTTY_BOOK_SEED);
    let mut set = BTreeSet::new();
    while set.len() < RTTY_BOOK_SIZE {
        set.insert(gen_callsign(&mut rng));
    }
    set.into_iter().collect()
}

const WORDS: &[&str] = &[
    "CQ", "TEST", "DE", "TU", "QRZ", "AGN", "NR", "PSE", "RPT", "ZONE", "THE", "AND", "NAME",
    "QTH", "RIG", "ANT", "WX", "HERE", "73", "GL", "BK", "QSL", "UR", "RST", "599",
];

fn number(rng: &mut Rng) -> String {
    let digits = rng.int_range(1, 5);
    (0..digits)
        .map(|_| char::from(b'0' + rng.int_range(0, 10) as u8))
        .collect()
}

fn random_text(rng: &mut Rng) -> (String, Vec<String>) {
    let n = rng.int_range(6, 11);
    let mut words = Vec::new();
    let mut calls = Vec::new();
    for _ in 0..n {
        let w = match rng.choose_weighted(&[0.35, 0.3, 0.35]) {
            0 => {
                let c = gen_callsign(rng);
                calls.push(c.clone());
                c
            }
            1 => number(rng),
            _ => (*rng.pick(WORDS)).to_string(),
        };
        words.push(w);
    }
    (words.join(" "), calls)
}

fn fresh_call(rng: &mut Rng, book: &BTreeSet<String>, used: &[String]) -> String {
    loop {
        let c = gen_callsign(rng);
        if !book.contains(&c) && !used.contains(&c) {
            return c;
        }
    }
}

fn pick_call(
    rng: &mut Rng,
    set: RttySet,
    book: &[String],
    book_set: &BTreeSet<String>,
    used: &[String],
) -> String {
    match set {
        RttySet::Oov => fresh_call(rng, book_set, used),
        _ => loop {
            let c = rng.pick(book).clone();
            if !used.contains(&c) {
                return c;
            }
        },
    }
}

fn contest_text(
    rng: &mut Rng,
    set: RttySet,
    book: &[String],
    book_set: &BTreeSet<String>,
) -> (RttyMsg, String, Vec<String>, Option<RttyExchange>) {
    let me = pick_call(rng, set, book, book_set, &[]);
    let them = pick_call(rng, set, book, book_set, std::slice::from_ref(&me));
    let kind = if rng.bool(0.5) {
        RttyExchangeKind::Zone
    } else {
        RttyExchangeKind::Serial
    };
    let field = match kind {
        RttyExchangeKind::Zone => format!("{:02}", rng.int_range(1, 41)),
        RttyExchangeKind::Serial => {
            let v = rng.int_range(1, 2000);
            if v < 1000 {
                format!("{v:03}")
            } else {
                v.to_string()
            }
        }
    };
    let ex = RttyExchange {
        kind,
        report: "599".into(),
        field: field.clone(),
    };
    let msg = *rng.pick(&[
        RttyMsg::Cq,
        RttyMsg::Answer,
        RttyMsg::RunExchange,
        RttyMsg::SpExchange,
        RttyMsg::Tu,
    ]);
    match msg {
        RttyMsg::Cq => (msg, format!("CQ TEST {me} {me} CQ"), vec![me], None),
        RttyMsg::Answer => (msg, format!("{me} {me}"), vec![me], None),
        RttyMsg::RunExchange => (
            msg,
            format!("{them} 599 {field} {field} {me}"),
            vec![me, them],
            Some(ex),
        ),
        RttyMsg::SpExchange => (
            msg,
            format!("TU 599 {field} {field} {me}"),
            vec![me],
            Some(ex),
        ),
        _ => (RttyMsg::Tu, format!("TU {me} TEST"), vec![me], None),
    }
}

/// Clip `clip` of `cell`. `book` must be [`rtty_book`] (passed in so a whole set builds it once).
pub fn rtty_clip(cell: &RttyCell, clip: u32, book: &[String]) -> RttyClip {
    rtty_clip_seeded(cell, clip, book, RTTY_SET_SEED)
}

/// Seed base of validation clips for tuning (same cells, other draws; never the reported sets).
pub const RTTY_VAL_SEED: u64 = RTTY_SET_SEED ^ 0x56_414C;

/// Like [`rtty_clip`] with another seed base ([`RTTY_VAL_SEED`] for validation).
pub fn rtty_clip_seeded(cell: &RttyCell, clip: u32, book: &[String], seed_base: u64) -> RttyClip {
    let seed = mix(seed_base
        ^ mix(cell.set.seed_tag() << 40
            | (cell.cond as u64) << 32
            | (cell.snr_idx as u64) << 16
            | u64::from(clip)));
    let rng = Rng::from_seed(seed);
    let book_set: BTreeSet<String> = book.iter().cloned().collect();
    let mut trng = rng.fork(1);
    let (msg, text, callsigns, exchange) = match cell.set {
        RttySet::Awgn => {
            let (t, c) = random_text(&mut trng);
            (RttyMsg::Random, t, c, None)
        }
        _ => contest_text(&mut trng, cell.set, book, &book_set),
    };
    let mut prng = rng.fork(2);
    let tx = RttyTx {
        center_hz: RTTY_CENTER_HZ + prng.range(-5.0, 5.0),
        baud_error_ppm: prng.range(-100.0, 100.0),
        idle: if prng.bool(0.5) {
            Idle::Mark
        } else {
            Idle::Diddle
        },
        lead_s: prng.range(0.4, 1.0),
        tail_s: prng.range(0.3, 0.6),
        ..RttyTx::default()
    };
    let fading = match cell.cond {
        RttyCond::Awgn => RttyFading::None,
        RttyCond::Fade => RttyFading::TwoPath {
            doppler_hz: 1.0,
            delay_ms: 2.0,
        },
    };
    RttyClip {
        set: cell.set.name().to_string(),
        cell: cell.name(),
        clip,
        msg,
        callsigns,
        exchange,
        scenario: RttyScenario {
            seed: mix(seed ^ 0x5254_5459),
            text,
            tx,
            snr_db: Some(cell.snr_db()),
            fading,
            qrn: None,
            interferers: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtty::render;

    fn fold(h: u64, v: u64) -> u64 {
        mix(h ^ v)
    }

    #[test]
    fn names_and_cells() {
        for s in [RttySet::Awgn, RttySet::Contest, RttySet::Oov] {
            assert_eq!(RttySet::from_name(s.name()), Some(s));
            assert!(s.name().ends_with("-v1"));
        }
        assert_eq!(rtty_cells(RttySet::Awgn).len(), 10);
        assert_eq!(rtty_cells(RttySet::Contest).len(), 20);
        assert_eq!(rtty_cells(RttySet::Oov)[10].name(), "fade/-14");
    }

    #[test]
    fn book_is_deterministic_and_distinct() {
        let a = rtty_book();
        assert_eq!(a, rtty_book());
        assert_eq!(a.len(), RTTY_BOOK_SIZE);
        assert!(a.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn contest_calls_in_book_oov_calls_not() {
        let book = rtty_book();
        for set in [RttySet::Contest, RttySet::Oov] {
            for cell in rtty_cells(set) {
                for clip in 0..5 {
                    let c = rtty_clip(&cell, clip, &book);
                    assert!(!c.callsigns.is_empty());
                    for call in &c.callsigns {
                        assert_eq!(
                            book.binary_search(call).is_ok(),
                            set == RttySet::Contest,
                            "{call}"
                        );
                        assert!(c.scenario.text.contains(call.as_str()));
                    }
                    if let Some(ex) = &c.exchange {
                        assert!(c
                            .scenario
                            .text
                            .contains(&format!("599 {} {}", ex.field, ex.field)));
                    }
                }
            }
        }
    }

    #[test]
    fn clips_are_deterministic_and_differ() {
        let book = rtty_book();
        let cell = rtty_cells(RttySet::Contest)[3];
        assert_eq!(rtty_clip(&cell, 1, &book), rtty_clip(&cell, 1, &book));
        assert_ne!(
            rtty_clip(&cell, 1, &book).scenario.seed,
            rtty_clip_seeded(&cell, 1, &book, RTTY_VAL_SEED)
                .scenario
                .seed
        );
        assert_ne!(
            rtty_clip(&cell, 1, &book).scenario.seed,
            rtty_clip(&cell, 2, &book).scenario.seed
        );
        let other = rtty_cells(RttySet::Oov)[3];
        assert_ne!(
            rtty_clip(&cell, 1, &book).scenario.seed,
            rtty_clip(&other, 1, &book).scenario.seed
        );
    }

    /// Clip counts and checksums of the RTTY sets (T36.3):
    /// `cargo test --release -p cw-sim rtty_set_summary -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn rtty_set_summary() {
        let book = rtty_book();
        let bh = book
            .iter()
            .fold(0u64, |h, c| c.bytes().fold(h, |h, b| fold(h, u64::from(b))));
        println!("book {} calls, hash {bh:016x}", book.len());
        for set in [RttySet::Awgn, RttySet::Contest, RttySet::Oov] {
            let (mut n, mut secs, mut h, mut chars) = (0u32, 0.0, 0u64, 0usize);
            for cell in rtty_cells(set) {
                for clip in 0..RTTY_CLIPS_PER_CELL {
                    let c = rtty_clip(&cell, clip, &book);
                    let (audio, labels) = render(&c.scenario).unwrap();
                    n += 1;
                    secs += labels.duration_s;
                    chars += labels.tokens.len();
                    h = audio.iter().fold(h, |h, v| fold(h, u64::from(v.to_bits())));
                }
            }
            println!(
                "{} clips {n} audio {secs:.1} s tokens {chars} hash {h:016x}",
                set.name()
            );
        }
    }
}
