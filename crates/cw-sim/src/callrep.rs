//! The `callrep-v1` suite (T21.6): one station repeats its callsign 1-4 times.
//!
//! The suite measures how much the repetitions of a callsign are worth: what the raw reading, the
//! callsign tracker, the context revision and the n-best list of the beam search hold, in three
//! groups of callsigns that are always reported apart (M21 model plan, section 3.4):
//! **book** (a callsign of the callsign book), **random** (a generated callsign that is not in
//! the book) and **trap** (not in the book, edit distance 1 from a callsign of the book).
//!
//! One station, 28 WPM, a fixed tone of 400-900 Hz, a noise-only lead-in of 6-10 s. A cell is
//! (SNR, repetitions, key, fading); within a cell the clip index decides the group
//! (`clip % 3`: book, random, trap) and, for 2-4 repetitions, the arrangement (`(clip / 3) % 2`:
//! all repetitions in one transmission, or separate transmissions 2-6 s apart). Separate
//! transmissions are the primary station's first one and further stations at the same tone and
//! level (`qrm` entries with `rel_db` 0 and the primary's fist), each with its own fading and
//! its own keying draws; the first starts when the previous one ended plus a gap of 2-6 s.
//!
//! The callsigns come from a [`CallrepBook`], which can be built from any callsign book; the
//! suite is defined for a given book, and the result records the book's SHA-256 (the benchmark
//! does). The freeze test (`crates/cw-sim/tests/frozen.rs`) uses a book generated in the test,
//! not a file. Own seed family ([`CALLREP_SEED`]).
//! **FROZEN** (`crates/cw-sim/tests/frozen.rs`): a changed cell, seed rule, draw order or text
//! rule means a new suite with a new name.

use crate::dist::sample_fist;
use crate::error::SimError;
use crate::fading::Fading;
use crate::keying::{key_text, Fist, FistKind};
use crate::rx::RxParams;
use crate::scenario::{QrmStation, Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};
use cw_core::token::encode;
use std::collections::HashSet;

/// Seed base of the suite (own family; the others are `20_261_115` ... `_126`, `_131` ... `_133`).
pub const CALLREP_SEED: u64 = 20_261_134;

/// Default number of clips per cell.
pub const CALLREP_CLIPS: u32 = 100;

/// Keying speed.
pub const CALLREP_WPM: f64 = 28.0;

/// SNRs of the suite in dB (2500 Hz band, SPEC §5).
pub const CALLREP_SNRS_DB: [f64; 4] = [-12.0, -9.0, -6.0, -3.0];

/// How many times the callsign is sent.
pub const CALLREP_REPEATS: [u32; 4] = [1, 2, 3, 4];

/// Noise after the last transmission.
pub const CALLREP_LEAD_OUT_S: f64 = 3.0;

/// Range of the gap between separate transmissions, in seconds (end of one to start of the next).
pub const CALLREP_GAP_S: (f64, f64) = (2.0, 6.0);

/// Shortest and longest callsign the suite uses (characters).
pub const CALLREP_LEN: (usize, usize) = (3, 7);

/// Attempts at finding a callsign of a group before the clip is reported as not generable.
const MAX_TRIES: usize = 1000;

/// Keying of the station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallrepKey {
    /// Machine keying, standard spacing, no jitter.
    Machine,
    /// Iambic paddle with the habits of `sample_fist`.
    Paddle,
}

impl CallrepKey {
    /// Both keys in suite order.
    pub const ALL: [CallrepKey; 2] = [CallrepKey::Machine, CallrepKey::Paddle];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            CallrepKey::Machine => "machine",
            CallrepKey::Paddle => "paddle",
        }
    }
}

/// Fading of the station's signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallrepFading {
    /// No fading.
    None,
    /// Rayleigh fading with a Doppler of 0.2-1 Hz (log-uniform, as the `qsb` condition).
    Rayleigh,
}

impl CallrepFading {
    /// Both in suite order.
    pub const ALL: [CallrepFading; 2] = [CallrepFading::None, CallrepFading::Rayleigh];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            CallrepFading::None => "none",
            CallrepFading::Rayleigh => "rayleigh",
        }
    }
}

/// Where the callsign of a clip comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallGroup {
    /// A callsign of the book.
    Book,
    /// A generated callsign (no `/`) that is not in the book.
    Random,
    /// Not in the book, edit distance 1 from a callsign of the book.
    Trap,
}

impl CallGroup {
    /// The groups in the order of `clip % 3`.
    pub const ALL: [CallGroup; 3] = [CallGroup::Book, CallGroup::Random, CallGroup::Trap];

    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            CallGroup::Book => "book",
            CallGroup::Random => "random",
            CallGroup::Trap => "trap",
        }
    }

    /// The group of clip `clip` (`clip % 3`).
    pub fn of_clip(clip: u32) -> CallGroup {
        CallGroup::ALL[(clip % 3) as usize]
    }
}

/// Whether the repetitions of clip `clip` are separate transmissions (`(clip / 3) % 2 == 1`);
/// always `false` for one repetition.
pub fn callrep_separate(clip: u32, repeats: u32) -> bool {
    repeats >= 2 && (clip / 3) % 2 == 1
}

/// `true` for a callsign the suite can send and score: 3-7 characters of `A-Z0-9` with at least
/// one digit and one letter.
pub fn is_plain_call(c: &str) -> bool {
    let n = c.chars().count();
    (CALLREP_LEN.0..=CALLREP_LEN.1).contains(&n)
        && c.chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
        && c.chars().any(|ch| ch.is_ascii_digit())
        && c.chars().any(|ch| ch.is_ascii_uppercase())
}

/// A callsign book as the suite uses it: the set of all entries (membership: what is "not in the
/// book") and the sorted list of the entries the suite can send ([`is_plain_call`]).
#[derive(Clone, Debug)]
pub struct CallrepBook {
    members: HashSet<String>,
    eligible: Vec<String>,
}

impl CallrepBook {
    /// Builds the book from callsigns (case is folded to upper case, duplicates dropped; entries
    /// that are not plain callsigns stay members but are never sent).
    pub fn new<S: AsRef<str>>(calls: &[S]) -> Self {
        let members: HashSet<String> = calls
            .iter()
            .map(|c| c.as_ref().trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .collect();
        let mut eligible: Vec<String> = members
            .iter()
            .filter(|c| is_plain_call(c))
            .cloned()
            .collect();
        eligible.sort();
        CallrepBook { members, eligible }
    }

    /// `true` when `call` (upper case) is an entry of the book.
    pub fn contains(&self, call: &str) -> bool {
        self.members.contains(call)
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.members.len()
    }

    /// `true` when the book has no entries.
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// The sorted entries the suite can send.
    pub fn eligible(&self) -> &[String] {
        &self.eligible
    }
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct CallrepCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `r2-9-machine-none`.
    pub name: String,
    /// SNR in dB.
    pub snr_db: f64,
    /// How many times the callsign is sent (1-4).
    pub repeats: u32,
    /// Keying.
    pub key: CallrepKey,
    /// Fading.
    pub fading: CallrepFading,
}

/// All 64 cells in suite order: SNR, repetitions, key, fading.
pub fn callrep_cells() -> Vec<CallrepCell> {
    let mut v = Vec::new();
    for (si, &snr_db) in CALLREP_SNRS_DB.iter().enumerate() {
        for &repeats in &CALLREP_REPEATS {
            for (ki, &key) in CallrepKey::ALL.iter().enumerate() {
                for (fi, &fading) in CallrepFading::ALL.iter().enumerate() {
                    v.push(CallrepCell {
                        id: (si as u64 + 1) * 1000
                            + u64::from(repeats) * 100
                            + ki as u64 * 10
                            + fi as u64,
                        name: format!("r{repeats}{snr_db:+.0}-{}-{}", key.name(), fading.name()),
                        snr_db,
                        repeats,
                        key,
                        fading,
                    });
                }
            }
        }
    }
    v
}

fn pick_book(book: &CallrepBook, rng: &mut Rng) -> Result<String, SimError> {
    let n = book.eligible.len();
    if n == 0 {
        return Err(SimError::Invalid(
            "the callsign book has no plain callsigns".to_string(),
        ));
    }
    Ok(book.eligible[rng.int_range(0, n as i64) as usize].clone())
}

fn pick_random(book: &CallrepBook, rng: &mut Rng) -> Result<String, SimError> {
    for _ in 0..MAX_TRIES {
        let c = gen_callsign(rng);
        if is_plain_call(&c) && !book.contains(&c) {
            return Ok(c);
        }
    }
    Err(SimError::Invalid(
        "no random callsign outside the book found".to_string(),
    ))
}

const ALNUM: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

fn pick_trap(book: &CallrepBook, rng: &mut Rng) -> Result<String, SimError> {
    for _ in 0..MAX_TRIES {
        let base = pick_book(book, rng)?;
        let mut v: Vec<u8> = base.bytes().collect();
        let kind = rng.int_range(0, 3);
        let at = rng.int_range(0, v.len() as i64 + i64::from(kind == 1)) as usize;
        let ch = ALNUM[rng.int_range(0, 36) as usize];
        match kind {
            0 => v[at] = ch,
            1 => v.insert(at, ch),
            _ => {
                v.remove(at);
            }
        }
        let c = String::from_utf8_lossy(&v).into_owned();
        if c != base && is_plain_call(&c) && !book.contains(&c) {
            return Ok(c);
        }
    }
    Err(SimError::Invalid(
        "no trap callsign outside the book found".to_string(),
    ))
}

/// Scenario of clip `clip` of `cell` for `book`. Deterministic: the seed comes from
/// `CALLREP_SEED`, the cell's `id` and the clip index only, and the callsign from the book. The
/// group is `CallGroup::of_clip(clip)`. `callsigns` holds the callsign of the clip.
///
/// # Errors
///
/// [`SimError::Invalid`] when the book cannot give a callsign of the group (an empty or tiny
/// book).
pub fn callrep_scenario(
    cell: &CallrepCell,
    clip: u32,
    book: &CallrepBook,
) -> Result<Scenario, SimError> {
    let s = mix(mix(mix(CALLREP_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1134);
    let freq = rng.range(400.0, 900.0);
    let lead_in_s = rng.range(6.0, 10.0);
    let call = match CallGroup::of_clip(clip) {
        CallGroup::Book => pick_book(book, &mut rng)?,
        CallGroup::Random => pick_random(book, &mut rng)?,
        CallGroup::Trap => pick_trap(book, &mut rng)?,
    };
    let fist = match cell.key {
        CallrepKey::Machine => Fist::machine(CALLREP_WPM),
        CallrepKey::Paddle => sample_fist(FistKind::Paddle, CALLREP_WPM, &mut rng),
    };
    let fading = match cell.fading {
        CallrepFading::None => Fading::None,
        CallrepFading::Rayleigh => Fading::Rayleigh {
            doppler_hz: rng.log_uniform(0.2, 1.0),
        },
    };
    let station = |text: String| Station {
        text,
        fist: fist.clone(),
        tx: TxParams::clean(freq),
        fading: fading.clone(),
    };
    let separate = callrep_separate(clip, cell.repeats);
    let mut qrm = Vec::new();
    let mut min_content_s = 0.0;
    let text = if separate {
        // the keying draws of the renderer: primary `root.fork(1)`, extra station i
        // `root.fork(100 + i).fork(1)`; the duration of a transmission is that of its keying
        let root = Rng::from_seed(s);
        let toks = encode(&call).map_err(|e| SimError::Invalid(format!("{e}")))?;
        let dur = |fork: Rng| key_text(&toks, &fist, &mut fork.fork(1)).duration_s;
        let mut end = lead_in_s + dur(root.clone());
        for i in 0..(cell.repeats - 1) {
            let start_s = end + rng.range(CALLREP_GAP_S.0, CALLREP_GAP_S.1);
            end = start_s + dur(root.fork(100 + u64::from(i)));
            qrm.push(QrmStation {
                station: station(call.clone()),
                rel_db: 0.0,
                start_s,
            });
        }
        min_content_s = end - lead_in_s;
        call.clone()
    } else {
        vec![call.as_str(); cell.repeats as usize].join(" ")
    };
    Ok(Scenario {
        seed: s,
        lead_in_s,
        lead_out_s: CALLREP_LEAD_OUT_S,
        min_content_s,
        primary: station(text),
        callsigns: vec![call],
        snr_db: cell.snr_db,
        qrm,
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    })
}

/// A deterministic book of `n` generated plain callsigns (no file needed): for tests and the
/// freeze test. Not a model of a real book.
pub fn generated_book(n: usize, seed: u64) -> CallrepBook {
    let mut rng = Rng::from_seed(seed);
    let mut calls = Vec::with_capacity(n);
    while calls.len() < n {
        let c = gen_callsign(&mut rng);
        if is_plain_call(&c) {
            calls.push(c);
        }
    }
    CallrepBook::new(&calls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render;
    use cw_core::score::edit_distance;

    fn book() -> CallrepBook {
        generated_book(3000, 7)
    }

    fn cell(name: &str) -> CallrepCell {
        callrep_cells()
            .into_iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("no cell {name}"))
    }

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = callrep_cells();
        assert_eq!(cells.len(), 4 * 4 * 2 * 2);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (64, 64));
        assert!(names.contains("r2-9-machine-none") && names.contains("r4-12-paddle-rayleigh"));
    }

    #[test]
    fn plain_calls_and_the_book() {
        assert!(is_plain_call("SP9ABC") && is_plain_call("K1A") && is_plain_call("DL1ABCD"));
        assert!(!is_plain_call("SP9ABC/P") && !is_plain_call("ABCDEF") && !is_plain_call("123"));
        assert!(!is_plain_call("K1") && !is_plain_call("DL1ABCDE") && !is_plain_call("sp9abc"));
        let b = CallrepBook::new(&["sp9abc", "SP9ABC", "OH2BH/P", " dl1x ", ""]);
        assert_eq!(b.len(), 3);
        assert!(b.contains("SP9ABC") && b.contains("OH2BH/P") && b.contains("DL1X"));
        assert_eq!(b.eligible(), ["DL1X".to_string(), "SP9ABC".to_string()]);
        assert!(!b.is_empty() && CallrepBook::new::<&str>(&[]).is_empty());
    }

    #[test]
    fn the_groups_follow_their_definition() {
        let b = book();
        let mut counts = [0u32; 3];
        for c in callrep_cells().iter().step_by(5) {
            for clip in 0..30 {
                let s = callrep_scenario(c, clip, &b).unwrap();
                let call = &s.callsigns[0];
                assert!(is_plain_call(call), "{call}");
                let g = CallGroup::of_clip(clip);
                counts[(clip % 3) as usize] += 1;
                match g {
                    CallGroup::Book => assert!(b.contains(call), "{call}"),
                    CallGroup::Random => assert!(!b.contains(call), "{call}"),
                    CallGroup::Trap => {
                        assert!(!b.contains(call), "{call}");
                        let near = b
                            .eligible()
                            .iter()
                            .filter(|e| edit_distance(e.as_bytes(), call.as_bytes()) == 1);
                        assert!(near.count() >= 1, "{call} is not next to a book callsign");
                    }
                }
            }
        }
        assert!(counts[0] == counts[1] && counts[1] == counts[2]);
        // a hundred clips split 34 / 33 / 33
        let n = |g: CallGroup| (0..100).filter(|&k| CallGroup::of_clip(k) == g).count();
        assert_eq!(
            (n(CallGroup::Book), n(CallGroup::Random), n(CallGroup::Trap)),
            (34, 33, 33)
        );
    }

    #[test]
    fn scenarios_follow_the_definition() {
        let b = book();
        for c in callrep_cells() {
            for clip in 0..12 {
                let s = callrep_scenario(&c, clip, &b).unwrap();
                assert!(s.validate().is_ok(), "{}", c.name);
                let f = s.primary.tx.freq_hz;
                assert!((400.0..=900.0).contains(&f) && (6.0..=10.0).contains(&s.lead_in_s));
                assert_eq!(s.snr_db, c.snr_db);
                assert_eq!(s.callsigns.len(), 1);
                let call = &s.callsigns[0];
                let separate = callrep_separate(clip, c.repeats);
                if separate {
                    assert_eq!(s.primary.text, *call);
                    assert_eq!(s.qrm.len(), c.repeats as usize - 1);
                    for q in &s.qrm {
                        assert_eq!(q.station.text, *call);
                        assert_eq!(q.rel_db, 0.0);
                        assert_eq!(q.station.tx.freq_hz, f);
                        assert_eq!(q.station.fist, s.primary.fist);
                    }
                } else {
                    let w: Vec<&str> = s.primary.text.split(' ').collect();
                    assert_eq!(w.len(), c.repeats as usize);
                    assert!(w.iter().all(|x| x == call));
                    assert!(s.qrm.is_empty() && s.min_content_s == 0.0);
                }
                match c.fading {
                    CallrepFading::None => assert_eq!(s.primary.fading, Fading::None),
                    CallrepFading::Rayleigh => assert!(matches!(
                        s.primary.fading,
                        Fading::Rayleigh { doppler_hz } if (0.2..=1.0).contains(&doppler_hz)
                    )),
                }
                match c.key {
                    CallrepKey::Machine => assert_eq!(s.primary.fist, Fist::machine(28.0)),
                    CallrepKey::Paddle => assert_eq!(s.primary.fist.wpm, 28.0),
                }
            }
        }
    }

    #[test]
    fn separate_transmissions_are_two_to_six_seconds_apart_and_do_not_overlap() {
        let b = book();
        for name in [
            "r4-9-machine-none",
            "r3-6-paddle-rayleigh",
            "r2-12-paddle-none",
        ] {
            let c = cell(name);
            let mut seen = 0;
            for clip in 0..24 {
                if !callrep_separate(clip, c.repeats) {
                    continue;
                }
                seen += 1;
                let s = callrep_scenario(&c, clip, &b).unwrap();
                let root = Rng::from_seed(s.seed);
                let toks = encode(&s.callsigns[0]).unwrap();
                let mut end =
                    s.lead_in_s + key_text(&toks, &s.primary.fist, &mut root.fork(1)).duration_s;
                for (i, q) in s.qrm.iter().enumerate() {
                    let gap = q.start_s - end;
                    assert!(
                        (CALLREP_GAP_S.0 - 1e-9..=CALLREP_GAP_S.1 + 1e-9).contains(&gap),
                        "{name} clip {clip}: gap {gap}"
                    );
                    let r = root.fork(100 + i as u64);
                    end = q.start_s + key_text(&toks, &q.station.fist, &mut r.fork(1)).duration_s;
                }
                // the content reaches the end of the last transmission, so nothing is cut off
                assert!((s.lead_in_s + s.min_content_s - end).abs() < 1e-9);
            }
            assert!(seen > 0);
        }
    }

    #[test]
    fn the_suite_is_defined_for_a_book_and_is_deterministic() {
        let b = book();
        let c = cell("r3-9-paddle-rayleigh");
        let x = callrep_scenario(&c, 4, &b).unwrap();
        assert_eq!(x, callrep_scenario(&c, 4, &b).unwrap());
        let (a1, _) = render(&x);
        let (a2, _) = render(&callrep_scenario(&c, 4, &b).unwrap());
        assert!(a1.iter().zip(&a2).all(|(p, q)| p.to_bits() == q.to_bits()));
        // another book: the clip's timing and tone are the same, the callsign differs
        let other = generated_book(3000, 8);
        let y = callrep_scenario(&c, 0, &other).unwrap();
        let z = callrep_scenario(&c, 0, &b).unwrap();
        assert_ne!(y.callsigns, z.callsigns);
        assert_eq!(y.primary.tx.freq_hz, z.primary.tx.freq_hz);
        assert!(callrep_scenario(&c, 0, &CallrepBook::new::<&str>(&[])).is_err());
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in callrep_cells() {
            for clip in 0..CALLREP_CLIPS {
                let s = mix(mix(mix(CALLREP_SEED) ^ c.id) ^ u64::from(clip));
                assert!(seen.insert(s), "{}", c.name);
            }
        }
    }
}
