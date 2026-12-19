//! The `leak-v1` suite (T26.3, phase 1): does a channel next to a strong station repeat its text?
//!
//! In `Mode::Multi` a channel opened next to a strong station sometimes decodes the strong
//! station's text again (an adjacent copy, a "leak"). The suite measures how often that happens
//! in the simulator and whether a genuinely different, weak station at a small distance is still
//! read (SPEC §15.12). Every clip lasts about 48 s (5 s of noise, at least 40 s of
//! keyed text, 3 s of silence), so channels open and close as in real use.
//!
//! Cell kinds: `alone` (one strong station: SNR x keying x speed, and variants with key clicks,
//! chirp and drift, or slow fading), `pair` (the strong station plus a weak hand-keyed station at
//! `delta` Hz, whose text is independent of the strong one) and `empty` (noise only). The text
//! is made of contest-like units, so every station sends its own callsign several times; the
//! strong station's units (`CQ TEST C C`, `X 5NN n`, `X DE C 5NN n`, `C TU`) and the weak
//! station's (`CQ DX C C`, `X UR 599 n`, `X DE C UR 599 n`, `C 73`) share no word but `CQ` and `DE`, so
//! that the text of a channel tells the two stations apart. Own seed family ([`LEAK_SEED`]). **FROZEN**
//! (`crates/cw-sim/tests/frozen.rs`): a changed cell, seed rule or text rule means a new suite
//! with a new name. Every number below is *(preliminary)* until it is decided.

use crate::dist::sample_fist;
use crate::fading::Fading;
use crate::keying::{key_text, CharSpan, Fist, FistKind};
use crate::render::render;
use crate::rx::RxParams;
use crate::scenario::{Labels, QrmStation, Scenario, Station};
use crate::textgen::{gen_callsign, keyed_duration_s};
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};
use cw_core::token::encode_lossy;

/// Seed base of the suite (own family; `fist-v1` has `20_261_136`).
pub const LEAK_SEED: u64 = 20_261_137;

/// Default number of clips per cell.
pub const LEAK_CLIPS: u32 = 50;

/// Silence before the strong station starts (the detector is warm when it starts).
pub const LEAK_LEAD_IN_S: f64 = 5.0;

/// Nominal keyed length of the strong station's text, at least.
pub const LEAK_CONTENT_S: f64 = 40.0;

/// Silence after the strong station's last character.
pub const LEAK_LEAD_OUT_S: f64 = 3.0;

/// Range of the strong station's tone: the weak one is up to 150 Hz away on either side and stays
/// inside 400-900 Hz.
pub const LEAK_FREQ_HZ: (f64, f64) = (550.0, 750.0);

/// Distances of the weak station from the strong one in Hz.
pub const LEAK_DELTAS_HZ: [f64; 6] = [20.0, 30.0, 40.0, 60.0, 80.0, 150.0];

/// SNRs of the very strong `alone` cells (a local station, S9 + 40 dB and more).
pub const LEAK_VERY_STRONG_SNRS_DB: [f64; 2] = [50.0, 60.0];

/// SNRs of the weak station in dB (2500 Hz band, SPEC §5): 20, 10 and 0 dB below a +30 dB
/// strong station.
pub const LEAK_WEAK_SNRS_DB: [f64; 3] = [10.0, 20.0, 30.0];

/// Smallest gap between characters of a hand fist in dits (as in `fist-v1`).
pub const LEAK_MIN_CHAR_GAP: f64 = 2.5;

/// Rise and fall time of a clean transmitter in ms (as `TxParams::clean`).
pub const LEAK_RISE_CLEAN_MS: f64 = 5.0;

/// Rise and fall time of a transmitter with key clicks in ms.
pub const LEAK_RISE_CLICK_MS: f64 = 1.5;

/// Keying speed of the `alone` cells with an impairment.
pub const LEAK_IMPAIRED_WPM: f64 = 24.0;

/// Chirp at key-down of the `drift` cells in Hz (decays with [`LEAK_CHIRP_TAU_MS`]).
pub const LEAK_CHIRP_HZ: f64 = 10.0;

/// Decay constant of that chirp in ms.
pub const LEAK_CHIRP_TAU_MS: f64 = 10.0;

/// Linear drift of the `drift` cells in Hz/s (the sign is drawn per clip): 12 Hz in 40 s.
pub const LEAK_DRIFT_HZ_PER_S: f64 = 0.3;

/// Maximum Doppler shift of the Rayleigh fading of the `qsb` cells in Hz.
pub const LEAK_QSB_DOPPLER_HZ: f64 = 0.3;

/// Range of the keying speed of the strong station of a `pair` cell (machine).
pub const LEAK_PAIR_STRONG_WPM: (f64, f64) = (22.0, 30.0);

/// Range of the keying speed of the weak station (a hand fist).
pub const LEAK_WEAK_WPM: (f64, f64) = (16.0, 26.0);

/// Range of the start of the weak station, seconds after the clip start (it starts before or after the
/// strong one, which starts at [`LEAK_LEAD_IN_S`]).
pub const LEAK_WEAK_START_S: (f64, f64) = (1.0, 14.0);

/// Length of a `empty` clip (noise only), seconds.
pub const LEAK_EMPTY_S: f64 = 48.0;

/// The keying of a station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeakKey {
    /// Computer keying, nominal timing.
    Machine,
    /// A hand fist: `sample_fist` of a paddle.
    Hand,
}

impl LeakKey {
    /// Name in tables and JSON.
    pub fn name(self) -> &'static str {
        match self {
            LeakKey::Machine => "machine",
            LeakKey::Hand => "hand",
        }
    }
}

/// What is wrong with the strong station's transmitter or path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeakImpair {
    /// Nothing: rise and fall 5 ms, a fixed tone, no fading.
    Clean,
    /// Key clicks: rise and fall [`LEAK_RISE_CLICK_MS`].
    Click,
    /// Chirp at key-down and a linear drift of the tone.
    Drift,
    /// Slow Rayleigh fading of the station.
    Qsb,
}

impl LeakImpair {
    /// Name suffix in tables and JSON (`""` for `Clean`).
    pub fn suffix(self) -> &'static str {
        match self {
            LeakImpair::Clean => "",
            LeakImpair::Click => "-click",
            LeakImpair::Drift => "-drift",
            LeakImpair::Qsb => "-qsb",
        }
    }

    /// Name in JSON.
    pub fn name(self) -> &'static str {
        match self {
            LeakImpair::Clean => "clean",
            LeakImpair::Click => "click",
            LeakImpair::Drift => "drift",
            LeakImpair::Qsb => "qsb",
        }
    }
}

/// What a cell contains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LeakKind {
    /// One strong station, nothing else.
    Alone,
    /// The strong station and a weak one `delta_hz` away, at `weak_snr_db`.
    Pair {
        /// Distance in Hz (the side is drawn per clip).
        delta_hz: f64,
        /// SNR of the weak station in dB (2500 Hz band).
        weak_snr_db: f64,
    },
    /// Noise only.
    Empty,
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct LeakCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON, e.g. `pair-d40-w+20-s+30`.
    pub name: String,
    /// What the clip contains.
    pub kind: LeakKind,
    /// SNR of the strong station in dB (2500 Hz band, SPEC §5).
    pub strong_snr_db: f64,
    /// Keying of the strong station.
    pub key: LeakKey,
    /// Speed of the strong station; 0 = drawn per clip from [`LEAK_PAIR_STRONG_WPM`].
    pub wpm: f64,
    /// The strong station's impairment.
    pub impair: LeakImpair,
}

/// All cells in suite order (47): 12 `alone` clean (SNR 20/30/40 x keying x 18/28 WPM); 12
/// `alone` impaired (click, drift, qsb x SNR 30/40 x keying, 24 WPM); 15 `pair` (strong +30 dB,
/// machine, clean; delta 20/30/40/80/150 x weak SNR +10/+20/+30); 4 `pair` click (strong +40 dB,
/// hand; delta 30/40 x weak +20/+30); 3 `pair` drift (strong +30 dB, machine; delta 30/40/80,
/// weak +20); `empty`.
pub fn leak_cells() -> Vec<LeakCell> {
    let mut v: Vec<LeakCell> = Vec::new();
    let mut add = |name: String, kind, strong_snr_db, key, wpm, impair| {
        let id = v.len() as u64 + 1;
        v.push(LeakCell {
            id,
            name,
            kind,
            strong_snr_db,
            key,
            wpm,
            impair,
        });
    };
    for snr in [20.0, 30.0, 40.0] {
        for key in [LeakKey::Machine, LeakKey::Hand] {
            for wpm in [18.0, 28.0] {
                let name = format!("alone-s{snr:+.0}-{}-{wpm:.0}wpm", key.name());
                add(name, LeakKind::Alone, snr, key, wpm, LeakImpair::Clean);
            }
        }
    }
    for impair in [LeakImpair::Click, LeakImpair::Drift, LeakImpair::Qsb] {
        for snr in [30.0, 40.0] {
            for key in [LeakKey::Machine, LeakKey::Hand] {
                let name = format!("alone-s{snr:+.0}-{}{}", key.name(), impair.suffix());
                add(name, LeakKind::Alone, snr, key, LEAK_IMPAIRED_WPM, impair);
            }
        }
    }
    for snr in LEAK_VERY_STRONG_SNRS_DB {
        for key in [LeakKey::Machine, LeakKey::Hand] {
            let name = format!("alone-s{snr:+.0}-{}-24wpm", key.name());
            add(
                name,
                LeakKind::Alone,
                snr,
                key,
                LEAK_IMPAIRED_WPM,
                LeakImpair::Clean,
            );
            let name = format!("alone-s{snr:+.0}-{}-click", key.name());
            add(
                name,
                LeakKind::Alone,
                snr,
                key,
                LEAK_IMPAIRED_WPM,
                LeakImpair::Click,
            );
        }
    }
    let pair = |delta_hz, weak_snr_db| LeakKind::Pair {
        delta_hz,
        weak_snr_db,
    };
    for delta in LEAK_DELTAS_HZ {
        for weak in LEAK_WEAK_SNRS_DB {
            let name = format!("pair-d{delta:.0}-w{weak:+.0}-s+30");
            add(
                name,
                pair(delta, weak),
                30.0,
                LeakKey::Machine,
                0.0,
                LeakImpair::Clean,
            );
        }
    }
    for delta in [30.0, 40.0] {
        for weak in [20.0, 30.0] {
            let name = format!("pair-d{delta:.0}-w{weak:+.0}-s+40-click");
            add(
                name,
                pair(delta, weak),
                40.0,
                LeakKey::Hand,
                0.0,
                LeakImpair::Click,
            );
        }
    }
    for delta in [30.0, 40.0, 80.0] {
        let name = format!("pair-d{delta:.0}-w+20-s+30-drift");
        add(
            name,
            pair(delta, 20.0),
            30.0,
            LeakKey::Machine,
            0.0,
            LeakImpair::Drift,
        );
    }
    add(
        "empty".to_string(),
        LeakKind::Empty,
        20.0,
        LeakKey::Machine,
        0.0,
        LeakImpair::Clean,
    );
    v
}

/// Which station a text is for: the two sets of units have no word in common.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeakStyle {
    /// `CQ TEST C C`, `X 5NN n`, `X DE C 5NN n`, `C TU`.
    Strong,
    /// `CQ DX C C`, `X UR 599 n`, `X DE C UR 599 n`, `C 73`.
    Weak,
}

/// Contest-like text of at least `min_s` seconds (nominal timing at `wpm`) that contains `own`
/// in its first unit (a CQ) and in about every second one; `X` are random callsigns and `n`
/// serial numbers.
pub fn leak_text(own: &str, style: LeakStyle, wpm: f64, min_s: f64, rng: &mut Rng) -> String {
    let (cq, rep, tail) = match style {
        LeakStyle::Strong => ("CQ TEST", "5NN", "TU"),
        LeakStyle::Weak => ("CQ DX", "UR 599", "73"),
    };
    let mut units: Vec<String> = Vec::new();
    loop {
        let kind = if units.is_empty() {
            0
        } else {
            rng.int_range(0, 4)
        };
        let unit = match kind {
            0 => format!("{cq} {own} {own}"),
            1 => format!("{} {rep} {}", gen_callsign(rng), rng.int_range(1, 1000)),
            2 => format!(
                "{} DE {own} {rep} {}",
                gen_callsign(rng),
                rng.int_range(1, 1000)
            ),
            _ => format!("{own} {tail}"),
        };
        units.push(unit);
        let text = units.join(" ");
        if keyed_duration_s(&text, wpm, 3.0, 7.0) >= min_s {
            return text;
        }
    }
}

fn fist_of(key: LeakKey, wpm: f64, rng: &mut Rng) -> Fist {
    match key {
        LeakKey::Machine => Fist::machine(wpm),
        LeakKey::Hand => {
            let mut f = sample_fist(FistKind::Paddle, wpm, rng);
            f.char_gap = f.char_gap.max(LEAK_MIN_CHAR_GAP);
            f
        }
    }
}

fn tx_of(freq_hz: f64, rise_ms: f64) -> TxParams {
    let mut tx = TxParams::clean(freq_hz);
    tx.rise_ms = rise_ms;
    tx.fall_ms = rise_ms;
    tx
}

/// Scenario of clip `clip` of `cell`. Deterministic; the seed comes from `LEAK_SEED`, the cell's
/// `id` and the clip index only. Draw order: the strong tone; (not in `empty`) its speed (pair
/// cells), callsign, fist (hand), text, the sign of the drift (every cell); then (pair cells)
/// the side of the weak station, its callsign (redrawn until it differs from the strong one),
/// speed, fist, text and start. The strong station is the primary; the weak one is the only
/// `qrm` station, with `rel_db` = weak SNR - strong SNR. `callsigns` lists the strong callsign,
/// then the weak one.
pub fn leak_scenario(cell: &LeakCell, clip: u32) -> Scenario {
    let s = mix(mix(mix(LEAK_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1137);
    let freq = rng.range(LEAK_FREQ_HZ.0, LEAK_FREQ_HZ.1);
    let rise = if cell.impair == LeakImpair::Click {
        LEAK_RISE_CLICK_MS
    } else {
        LEAK_RISE_CLEAN_MS
    };
    let mut base = Scenario {
        seed: s,
        lead_in_s: LEAK_LEAD_IN_S,
        lead_out_s: LEAK_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text: String::new(),
            fist: Fist::machine(20.0),
            tx: tx_of(freq, rise),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db: cell.strong_snr_db,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    if cell.kind == LeakKind::Empty {
        base.min_content_s = LEAK_EMPTY_S - LEAK_LEAD_IN_S - LEAK_LEAD_OUT_S;
        return base;
    }
    let wpm = if cell.wpm > 0.0 {
        cell.wpm
    } else {
        rng.range(LEAK_PAIR_STRONG_WPM.0, LEAK_PAIR_STRONG_WPM.1)
    };
    let call = gen_callsign(&mut rng);
    base.primary.fist = fist_of(cell.key, wpm, &mut rng);
    base.primary.text = leak_text(&call, LeakStyle::Strong, wpm, LEAK_CONTENT_S, &mut rng);
    base.callsigns = vec![call.clone()];
    let drift_sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
    match cell.impair {
        LeakImpair::Drift => {
            base.primary.tx.chirp_hz = LEAK_CHIRP_HZ;
            base.primary.tx.chirp_tau_ms = LEAK_CHIRP_TAU_MS;
            base.primary.tx.drift_hz_per_s = drift_sign * LEAK_DRIFT_HZ_PER_S;
        }
        LeakImpair::Qsb => {
            base.primary.fading = Fading::Rayleigh {
                doppler_hz: LEAK_QSB_DOPPLER_HZ,
            };
        }
        LeakImpair::Clean | LeakImpair::Click => {}
    }
    if let LeakKind::Pair {
        delta_hz,
        weak_snr_db,
    } = cell.kind
    {
        let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
        let mut wcall = gen_callsign(&mut rng);
        while wcall == call {
            wcall = gen_callsign(&mut rng);
        }
        let wwpm = rng.range(LEAK_WEAK_WPM.0, LEAK_WEAK_WPM.1);
        let wfist = fist_of(LeakKey::Hand, wwpm, &mut rng);
        let start_s = rng.range(LEAK_WEAK_START_S.0, LEAK_WEAK_START_S.1);
        let total = LEAK_LEAD_IN_S + LEAK_CONTENT_S + LEAK_LEAD_OUT_S;
        let wtext = leak_text(
            &wcall,
            LeakStyle::Weak,
            wwpm,
            (total - start_s + 2.0).max(10.0),
            &mut rng,
        );
        base.callsigns.push(wcall);
        base.qrm.push(QrmStation {
            station: Station {
                text: wtext,
                fist: wfist,
                tx: tx_of(freq + sign * delta_hz, LEAK_RISE_CLEAN_MS),
                fading: Fading::None,
            },
            rel_db: weak_snr_db - cell.strong_snr_db,
            start_s,
        });
    }
    base
}

/// Renders a clip (a convenience for the benchmark and the tests).
pub fn leak_clip(cell: &LeakCell, clip: u32) -> (Scenario, Vec<f32>, Labels) {
    let sc = leak_scenario(cell, clip);
    let (audio, labels) = render(&sc);
    (sc, audio, labels)
}

/// Character spans of the weak station of a scenario (clip time), `None` without one. Replays
/// the keying exactly as `render` does (`fork(100)`, then `fork(1)`, shifted by `start_s`).
pub fn weak_spans(sc: &Scenario) -> Option<Vec<CharSpan>> {
    let q = sc.qrm.first()?;
    let r = Rng::from_seed(sc.seed).fork(100);
    let toks = encode_lossy(&q.station.text);
    let k = key_text(&toks, &q.station.fist, &mut r.fork(1));
    Some(
        k.chars
            .iter()
            .map(|c| CharSpan {
                token: c.token,
                t_start: c.t_start + q.start_s,
                t_end: c.t_end + q.start_s,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn find(n: &str) -> LeakCell {
        leak_cells().into_iter().find(|c| c.name == n).unwrap()
    }

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = leak_cells();
        assert_eq!(cells.len(), 58);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (58, 58));
        for n in [
            "alone-s+20-machine-18wpm",
            "alone-s+40-hand-click",
            "alone-s+30-machine-drift",
            "alone-s+40-hand-qsb",
            "pair-d20-w+10-s+30",
            "pair-d150-w+30-s+30",
            "pair-d40-w+30-s+40-click",
            "pair-d80-w+20-s+30-drift",
            "empty",
        ] {
            assert!(names.contains(n), "{n}");
        }
        assert_eq!(cells[0].id, 1);
        assert_eq!(find("alone-s+40-hand-click").impair, LeakImpair::Click);
        assert_eq!(find("alone-s+40-hand-28wpm").impair, LeakImpair::Clean);
    }

    #[test]
    fn scenarios_follow_the_definition() {
        for c in leak_cells() {
            for clip in 0..4 {
                let s = leak_scenario(&c, clip);
                assert!(s.validate().is_ok(), "{}", c.name);
                assert!(s.qrn.is_empty() && s.carriers.is_empty());
                assert_eq!(s.snr_db, c.strong_snr_db);
                let tx = &s.primary.tx;
                let rise = if c.impair == LeakImpair::Click {
                    1.5
                } else {
                    5.0
                };
                assert_eq!((tx.rise_ms, tx.fall_ms), (rise, rise), "{}", c.name);
                if c.kind != LeakKind::Empty {
                    assert_eq!(tx.drift_hz_per_s.abs() > 0.0, c.impair == LeakImpair::Drift);
                    assert_eq!(
                        matches!(s.primary.fading, Fading::Rayleigh { .. }),
                        c.impair == LeakImpair::Qsb
                    );
                }
                match c.kind {
                    LeakKind::Empty => {
                        assert!(s.primary.text.is_empty() && s.qrm.is_empty());
                        assert!(s.callsigns.is_empty());
                    }
                    LeakKind::Alone => {
                        assert!(s.qrm.is_empty() && s.callsigns.len() == 1);
                        let f = tx.freq_hz;
                        assert!((LEAK_FREQ_HZ.0..=LEAK_FREQ_HZ.1).contains(&f));
                        let d = keyed_duration_s(&s.primary.text, s.primary.fist.wpm, 3.0, 7.0);
                        assert!(d >= 40.0);
                        let cq = format!("CQ TEST {0} {0}", s.callsigns[0]);
                        assert!(s.primary.text.starts_with(&cq));
                        if c.wpm > 0.0 {
                            assert_eq!(s.primary.fist.wpm, c.wpm);
                        }
                    }
                    LeakKind::Pair {
                        delta_hz,
                        weak_snr_db,
                    } => {
                        assert_eq!(s.qrm.len(), 1);
                        assert_eq!(s.callsigns.len(), 2);
                        assert_ne!(s.callsigns[0], s.callsigns[1]);
                        let q = &s.qrm[0];
                        let d = (q.station.tx.freq_hz - tx.freq_hz).abs();
                        assert!((d - delta_hz).abs() < 1e-9);
                        assert!((400.0..=900.0).contains(&q.station.tx.freq_hz));
                        assert!((q.rel_db - (weak_snr_db - c.strong_snr_db)).abs() < 1e-12);
                        assert_eq!(q.station.fist.kind, FistKind::Paddle);
                        assert!(q.station.text.starts_with("CQ DX "));
                        assert!(!s.primary.text.contains(&s.callsigns[1]));
                        assert!(q.station.text.contains(&s.callsigns[1]));
                        assert!((LEAK_WEAK_START_S.0..=LEAK_WEAK_START_S.1).contains(&q.start_s));
                    }
                }
            }
        }
    }

    #[test]
    fn the_two_styles_share_no_word_but_the_callsigns_and_numbers() {
        let mut rng = Rng::from_seed(5);
        let a = leak_text("DL1ABC", LeakStyle::Strong, 25.0, 60.0, &mut rng);
        let b = leak_text("SP9XYZ", LeakStyle::Weak, 25.0, 60.0, &mut rng);
        let words = |t: &str| -> HashSet<String> {
            t.split(' ')
                .filter(|w| !w.chars().any(|c| c.is_ascii_digit()))
                .map(str::to_string)
                .collect()
        };
        let mut common: Vec<String> = words(&a).intersection(&words(&b)).cloned().collect();
        common.sort();
        // only `CQ` and `DE` (callsigns and numbers have digits and are left out)
        assert_eq!(common, ["CQ", "DE"]);
        assert!(a.contains("TEST") && a.contains("5NN") && !a.contains("599"));
        assert!(b.contains("DX") && b.contains("599") && !b.contains("TEST"));
    }

    #[test]
    fn clips_are_long_deterministic_and_weak_spans_replay_the_keying() {
        let c = find("pair-d40-w+20-s+30");
        let (s, a, l) = leak_clip(&c, 1);
        assert!(l.duration_s >= 48.0, "{}", l.duration_s);
        let (b, _) = render(&leak_scenario(&c, 1));
        assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
        assert_ne!(leak_scenario(&c, 1), leak_scenario(&c, 2));
        let w = weak_spans(&s).unwrap();
        let n = s.qrm[0].station.text.chars().filter(|&x| x != ' ').count();
        assert_eq!(w.len(), n);
        assert!(w.windows(2).all(|p| p[0].t_end <= p[1].t_start + 1e-9));
        assert!((w[0].t_start - s.qrm[0].start_s).abs() < 1e-9);
        // the primary replays the same way (fork(1) of the root, shifted by the lead-in)
        let root = Rng::from_seed(s.seed);
        let toks = encode_lossy(&s.primary.text);
        let k = key_text(&toks, &s.primary.fist, &mut root.fork(1));
        assert!((k.chars[0].t_start + s.lead_in_s - l.chars[0].t_start).abs() < 1e-12);
        assert!(weak_spans(&leak_scenario(&find("empty"), 0)).is_none());
        // an empty clip is noise of the stated length
        let (_, _, e) = leak_clip(&find("empty"), 0);
        assert!((e.duration_s - LEAK_EMPTY_S).abs() < 1e-9 && e.chars.is_empty());
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in leak_cells() {
            for clip in 0..LEAK_CLIPS {
                assert!(seen.insert(leak_scenario(&c, clip).seed), "{}", c.name);
            }
        }
    }
}
