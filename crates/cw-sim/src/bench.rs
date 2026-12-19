//! The `synthetic-v1` benchmark suite (T3.5). The suite is frozen: do not change.

use crate::dist::sample_fist;
use crate::fading::Fading;
use crate::keying::{Fist, FistKind};
use crate::noise::Qrn;
use crate::profile_text::{gen_traffic, Traffic, TrafficText};
use crate::rx::{Agc, RxFilter, RxParams};
use crate::scenario::{QrmStation, Scenario, Station};
use crate::textgen::{gen_callsign, gen_text_for_duration, nominal_duration_s};
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};
use serde::{Deserialize, Serialize};

/// SNR grid in dB.
pub const BENCH_SNRS: [f64; 9] = [-12.0, -9.0, -6.0, -3.0, 0.0, 3.0, 6.0, 10.0, 20.0];
/// Speed grid in WPM.
pub const BENCH_WPMS: [f64; 5] = [12.0, 20.0, 28.0, 36.0, 45.0];

/// Benchmark condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchCond {
    /// Clean AWGN channel, machine keying.
    Awgn,
    /// Hand keying (bug or straight key).
    Hand,
    /// Rayleigh fading.
    Qsb,
    /// Two interfering stations.
    Qrm,
    /// Impulsive and crash noise.
    Qrn,
    /// Receiver filter and AGC with paddle keying.
    Rx,
}

/// All conditions in suite order.
pub const BENCH_CONDS: [BenchCond; 6] = [
    BenchCond::Awgn,
    BenchCond::Hand,
    BenchCond::Qsb,
    BenchCond::Qrm,
    BenchCond::Qrn,
    BenchCond::Rx,
];

const WEIGHTS: [f64; 8] = [3.0, 3.0, 3.0, 1.5, 1.0, 0.0, 0.0, 1.0];

fn cond_index(c: BenchCond) -> u64 {
    BENCH_CONDS.iter().position(|&x| x == c).unwrap_or(0) as u64
}

/// Scenario for one benchmark clip.
///
/// Panics-free: out-of-range indices are clamped to the last grid entry.
pub fn bench_scenario(cond: BenchCond, snr_idx: usize, wpm_idx: usize, clip: u32) -> Scenario {
    seeded_scenario(BENCH_SEED, cond, snr_idx, wpm_idx, clip)
}

/// Seed base of `synthetic-v1` (frozen).
pub const BENCH_SEED: u64 = 20_261_115;
/// Seed base of the `oov-v1` suite (T8.6).
pub const OOV_SEED: u64 = 20_261_117;
/// Seed base of the tuning (validation) set of T8.6; never used for a reported result.
pub const VAL_SEED: u64 = 20_261_119;

/// Like [`bench_scenario`] with another seed base: same conditions, different clips.
pub fn seeded_scenario(
    seed_base: u64,
    cond: BenchCond,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
) -> Scenario {
    let snr_idx = snr_idx.min(BENCH_SNRS.len() - 1);
    let wpm_idx = wpm_idx.min(BENCH_WPMS.len() - 1);
    // `synthetic-v1` keeps its frozen derivation; other families hash the base first so that
    // `base ^ cond_index` cannot coincide with a clip of another family.
    let mut s = if seed_base == BENCH_SEED {
        mix(seed_base ^ cond_index(cond))
    } else {
        mix(mix(seed_base) ^ cond_index(cond))
    };
    s = mix(s ^ snr_idx as u64);
    s = mix(s ^ wpm_idx as u64);
    s = mix(s ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(901);
    let wpm = BENCH_WPMS[wpm_idx];
    let freq = rng.range(450.0, 800.0);
    let tune_err_hz = rng.range(-10.0, 10.0);
    let msg = gen_text_for_duration(&WEIGHTS, wpm, 6.0, 10.0, &mut rng);
    let (lead_in_s, lead_out_s) = (1.5, 1.0);
    let mut fist = Fist::machine(wpm);
    let mut fading = Fading::None;
    let mut qrm = Vec::new();
    let mut qrn = Vec::new();
    let mut rx = RxParams::normalized();
    match cond {
        BenchCond::Awgn => {}
        BenchCond::Hand => {
            let kind = if rng.bool(0.5) {
                FistKind::Bug
            } else {
                FistKind::Straight
            };
            fist = sample_fist(kind, wpm, &mut rng);
        }
        BenchCond::Qsb => {
            fading = Fading::Rayleigh {
                doppler_hz: rng.log_uniform(0.2, 1.0),
            };
        }
        BenchCond::Qrm => {
            let total_s = lead_in_s + nominal_duration_s(&msg.text, wpm) + lead_out_s;
            for _ in 0..2 {
                let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
                let off = sign * rng.range(60.0, 150.0);
                let rel_db = rng.range(0.0, 10.0);
                let w = rng.range(18.0, 35.0);
                // the station starts at -2 s, so cover the whole clip plus 5 s
                let text =
                    gen_text_for_duration(&WEIGHTS, w, total_s + 5.0, total_s + 10.0, &mut rng)
                        .text;
                qrm.push(QrmStation {
                    station: Station {
                        text,
                        fist: Fist::machine(w),
                        tx: TxParams::clean(freq + off),
                        fading: Fading::None,
                    },
                    rel_db,
                    start_s: -2.0,
                });
            }
        }
        BenchCond::Qrn => {
            qrn.push(Qrn::Impulses {
                rate_hz: 5.0,
                level_db: 25.0,
                level_sigma_db: 3.0,
            });
            qrn.push(Qrn::Crashes {
                rate_hz: 0.5,
                dur_ms_min: 20.0,
                dur_ms_max: 200.0,
                level_db: 15.0,
            });
        }
        BenchCond::Rx => {
            fist = sample_fist(FistKind::Paddle, wpm, &mut rng);
            rx.filter = Some(RxFilter {
                center_hz: freq + rng.range(-50.0, 50.0),
                width_hz: 400.0,
            });
            rx.agc = Some(Agc {
                attack_ms: 2.0,
                decay_ms: 100.0,
                target: 0.1,
                max_gain_db: 40.0,
            });
        }
    }
    Scenario {
        seed: s,
        lead_in_s,
        lead_out_s,
        min_content_s: 0.0,
        primary: Station {
            text: msg.text,
            fist,
            tx: TxParams::clean(freq),
            fading,
        },
        callsigns: msg.callsigns,
        snr_db: BENCH_SNRS[snr_idx],
        qrm,
        qrn,
        carriers: Vec::new(),
        rx,
        tune_err_hz,
        noise: Default::default(),
    }
}

/// A scenario of the `oov-v1` family (AWGN like `synthetic-v1/awgn`) in which every callsign is a
/// fresh random one with a valid structure for which `is_known` is false (not in the callsign
/// book and not in the language-model corpus). `seed_base` is [`OOV_SEED`] for the reported suite
/// or [`VAL_SEED`] for tuning.
pub fn oov_scenario(
    seed_base: u64,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<Scenario> {
    let mut sc = seeded_scenario(seed_base, BenchCond::Awgn, snr_idx, wpm_idx, clip);
    let mut rng = Rng::from_seed(mix(sc.seed ^ 0x0000_F00D)).fork(902);
    let mut used: Vec<String> = sc.callsigns.clone();
    let fresh_call = |rng: &mut Rng, used: &mut Vec<String>| -> Option<String> {
        for _ in 0..100_000 {
            let c = gen_callsign(rng);
            if !is_known(&c) && !used.contains(&c) {
                used.push(c.clone());
                return Some(c);
            }
        }
        None
    };
    let mut words: Vec<String> = Vec::new();
    let mut mapped: Vec<(String, String)> = Vec::new();
    for w in sc.primary.text.split(' ') {
        let (core, q) = match w.strip_suffix('?') {
            Some(c) => (c, "?"),
            None => (w, ""),
        };
        // a word listed as a callsign, or a callsign-like word with `?` (template "{c}?")
        let is_call =
            sc.callsigns.iter().any(|c| c == core) || (!q.is_empty() && looks_like_callsign(core));
        if !is_call {
            words.push(w.to_string());
            continue;
        }
        let new = match mapped.iter().find(|m| m.0 == core) {
            Some(m) => m.1.clone(),
            None => {
                let n = fresh_call(&mut rng, &mut used)?;
                mapped.push((core.to_string(), n.clone()));
                n
            }
        };
        words.push(format!("{new}{q}"));
    }
    sc.callsigns = sc
        .callsigns
        .iter()
        .filter_map(|c| mapped.iter().find(|m| &m.0 == c).map(|m| m.1.clone()))
        .collect();
    sc.primary.text = words.join(" ");
    Some(sc)
}

/// A word with a letter and a digit, at least 3 long, that is not a signal report.
fn looks_like_callsign(w: &str) -> bool {
    w.len() >= 3
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_ascii_alphabetic())
        && !matches!(w, "5NN" | "9NN")
}

/// Seed base of the profile suites (T10.6).
pub const PROFILE_SEED: u64 = 20_261_123;

/// A clip of a profile suite (`contest-zone-v1`, `contest-serial-v1`, `dx-v1`, `ragchew-v1`):
/// the AWGN conditions of `synthetic-v1/awgn` with text of the given traffic. Callsigns of
/// stations (not of the expedition) are generated fresh, so a book does not know them.
pub fn profile_scenario(
    seed_base: u64,
    traffic: Traffic,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<(Scenario, TrafficText)> {
    let mut sc = seeded_scenario(seed_base, BenchCond::Awgn, snr_idx, wpm_idx, clip);
    let mut rng = Rng::from_seed(mix(sc.seed ^ 0x7A_FF1C)).fork(903);
    let mut t = gen_traffic(traffic, sc.primary.fist.wpm, 6.0, 10.0, &mut rng);
    // a station callsign the book (or the language-model corpus) knows is replaced by a fresh one
    // that it does not, as in `oov_scenario`: the suite measures the profile, not the book
    let mut used: Vec<String> = t.callsigns.clone();
    let mut map: Vec<(String, String)> = Vec::new();
    for c in &t.callsigns {
        if !is_known(c) {
            continue;
        }
        let mut fresh = None;
        for _ in 0..100_000 {
            let n = gen_callsign(&mut rng);
            if !is_known(&n) && !used.contains(&n) {
                fresh = Some(n);
                break;
            }
        }
        let n = fresh?;
        used.push(n.clone());
        map.push((c.clone(), n));
    }
    if !map.is_empty() {
        let words: Vec<String> = t
            .text
            .split(' ')
            .map(|w| {
                map.iter()
                    .find(|m| m.0 == w)
                    .map_or_else(|| w.to_string(), |m| m.1.clone())
            })
            .collect();
        t.text = words.join(" ");
        for c in &mut t.callsigns {
            if let Some(m) = map.iter().find(|m| m.0 == *c) {
                *c = m.1.clone();
            }
        }
    }
    sc.primary.text = t.text.clone();
    sc.callsigns = t.callsigns.clone();
    Some((sc, t))
}

/// Noise-only clip, 30 s.
pub fn bench_silence_scenario(clip: u32) -> Scenario {
    let s = mix(20_261_115 ^ 0xFFFF ^ u64::from(clip));
    Scenario {
        seed: s,
        lead_in_s: 1.0,
        lead_out_s: 1.0,
        min_content_s: 28.0,
        primary: Station {
            text: String::new(),
            fist: Fist::machine(20.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db: 0.0,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::normalized(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render;
    use std::collections::HashSet;

    #[test]
    fn deterministic_and_distinct_seeds() {
        assert_eq!(
            bench_scenario(BenchCond::Qsb, 3, 2, 1),
            bench_scenario(BenchCond::Qsb, 3, 2, 1)
        );
        let mut seeds = HashSet::new();
        for c in BENCH_CONDS {
            for si in 0..9 {
                for wi in 0..5 {
                    for clip in 0..10 {
                        assert!(seeds.insert(bench_scenario(c, si, wi, clip).seed));
                    }
                }
            }
        }
    }

    #[test]
    fn corner_cells_render() {
        for c in BENCH_CONDS {
            for si in [0usize, 8] {
                for wi in [0usize, 4] {
                    let sc = bench_scenario(c, si, wi, 0);
                    assert!((sc.snr_db - BENCH_SNRS[si]).abs() < 1e-12);
                    assert!((sc.primary.fist.wpm - BENCH_WPMS[wi]).abs() < 1e-12);
                    assert!(!sc.primary.text.is_empty());
                    let words: Vec<&str> = sc.primary.text.split(' ').collect();
                    assert!(sc.callsigns.iter().all(|c| words.contains(&c.as_str())));
                    sc.validate().unwrap();
                    let (x, l) = render(&sc);
                    assert!(x.iter().all(|v| v.is_finite()));
                    assert!(!l.tokens.is_empty());
                }
            }
        }
    }

    #[test]
    fn condition_contents() {
        let q = bench_scenario(BenchCond::Qrm, 4, 1, 0);
        assert_eq!(q.qrm.len(), 2);
        let rx = bench_scenario(BenchCond::Rx, 4, 1, 0);
        assert!(rx.rx.filter.is_some() && rx.rx.agc.is_some());
        let a = bench_scenario(BenchCond::Awgn, 4, 1, 0);
        assert!(a.qrm.is_empty() && a.qrn.is_empty() && a.carriers.is_empty());
        assert_eq!(a.primary.fading, Fading::None);
        assert!(a.rx.filter.is_none() && a.rx.agc.is_none());
        assert_eq!(bench_scenario(BenchCond::Qrn, 4, 1, 0).qrn.len(), 2);
        assert!(matches!(
            bench_scenario(BenchCond::Qsb, 4, 1, 0).primary.fading,
            Fading::Rayleigh { .. }
        ));
        let h = bench_scenario(BenchCond::Hand, 4, 1, 0).primary.fist.kind;
        assert!(matches!(h, FistKind::Bug | FistKind::Straight));
    }

    #[test]
    fn silence_clip() {
        let s = bench_silence_scenario(3);
        assert!(s.primary.text.is_empty());
        let (x, l) = render(&s);
        assert!((l.duration_s - 30.0).abs() < 1e-9);
        assert_eq!(x.len(), 240_000);
        assert_ne!(
            bench_silence_scenario(3).seed,
            bench_silence_scenario(4).seed
        );
    }

    #[test]
    fn oov_callsigns_are_fresh_and_the_text_follows() {
        let known = |c: &str| c.starts_with('S');
        for clip in 0..30 {
            let base = seeded_scenario(OOV_SEED, BenchCond::Awgn, 4, 1, clip);
            let sc = oov_scenario(OOV_SEED, 4, 1, clip, &known).unwrap();
            assert_eq!(Some(sc.clone()), oov_scenario(OOV_SEED, 4, 1, clip, &known));
            assert_eq!(sc.callsigns.len(), base.callsigns.len());
            let words: Vec<&str> = sc.primary.text.split(' ').collect();
            for c in &sc.callsigns {
                assert!(!known(c) && words.contains(&c.as_str()), "{c}");
                assert!(!base.callsigns.contains(c));
            }
            assert_eq!(words.len(), base.primary.text.split(' ').count());
            // no callsign-like word of the base text survives, `{c}?` included
            for w in base.primary.text.split(' ') {
                let core = w.trim_end_matches('?');
                if looks_like_callsign(core)
                    && (w.ends_with('?') || base.callsigns.contains(&core.to_string()))
                {
                    assert!(!words.contains(&w), "{w}");
                }
            }
            for w in &words {
                let core = w.trim_end_matches('?');
                if w.ends_with('?') && looks_like_callsign(core) {
                    assert!(!known(core), "{w}");
                }
            }
            sc.validate().unwrap();
        }
    }

    #[test]
    fn oov_gives_up_loudly_when_everything_is_known() {
        assert!(oov_scenario(OOV_SEED, 4, 1, 0, &|_| true).is_none());
    }

    #[test]
    fn profile_clips_never_hold_a_station_callsign_the_book_knows() {
        let known = |c: &str| c.starts_with('S') || c.starts_with('K');
        for t in [Traffic::ContestZone, Traffic::ContestSerial, Traffic::Dx] {
            for clip in 0..40 {
                let (sc, tt) = profile_scenario(PROFILE_SEED, t, 4, 1, clip, &known).unwrap();
                let words: Vec<&str> = sc.primary.text.split(' ').collect();
                for c in &tt.callsigns {
                    assert!(!known(c) && words.contains(&c.as_str()), "{c}");
                }
                assert_eq!(sc.primary.text, tt.text);
                if t == Traffic::Dx {
                    assert!(words.contains(&crate::profile_text::DX_CALL)); // not replaced
                }
            }
        }
        // when every callsign is known a clip that has station callsigns cannot be made
        let mut checked = 0;
        for clip in 0..30 {
            let (_, tt) =
                profile_scenario(PROFILE_SEED, Traffic::ContestZone, 4, 1, clip, &|_| false)
                    .unwrap();
            if !tt.callsigns.is_empty() {
                checked += 1;
                assert!(
                    profile_scenario(PROFILE_SEED, Traffic::ContestZone, 4, 1, clip, &|_| true)
                        .is_none()
                );
            }
        }
        assert!(checked > 5);
    }

    #[test]
    fn seed_families_never_share_a_clip() {
        let a = seeded_scenario(BENCH_SEED, BenchCond::Awgn, 4, 1, 0);
        assert_eq!(a, bench_scenario(BenchCond::Awgn, 4, 1, 0));
        let mut seen = HashSet::new();
        for base in [BENCH_SEED, OOV_SEED, VAL_SEED] {
            for c in BENCH_CONDS {
                for si in 0..9 {
                    for wi in 0..5 {
                        for clip in 0..10 {
                            assert!(seen.insert(seeded_scenario(base, c, si, wi, clip).seed));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn profile_clips_are_deterministic_render_and_leave_the_frozen_suites_alone() {
        for t in [
            Traffic::ContestZone,
            Traffic::ContestSerial,
            Traffic::Dx,
            Traffic::Ragchew,
        ] {
            let none = |_: &str| false;
            let (a, ta) = profile_scenario(PROFILE_SEED, t, 4, 1, 2, &none).unwrap();
            assert_eq!(
                (a.clone(), ta.clone()),
                profile_scenario(PROFILE_SEED, t, 4, 1, 2, &none).unwrap()
            );
            assert_eq!(a.primary.text, ta.text);
            assert!((a.snr_db - BENCH_SNRS[4]).abs() < 1e-12);
            a.validate().unwrap();
            let (x, l) = render(&a);
            assert!(x.iter().all(|v| v.is_finite()) && !l.tokens.is_empty());
        }
        let seeds: std::collections::HashSet<u64> = [BENCH_SEED, OOV_SEED, VAL_SEED, PROFILE_SEED]
            .iter()
            .map(|b| seeded_scenario(*b, BenchCond::Awgn, 4, 1, 0).seed)
            .collect();
        assert_eq!(seeds.len(), 4);
    }

    #[test]
    fn suite_is_frozen() {
        let s = bench_scenario(BenchCond::Awgn, 4, 1, 0);
        assert!((s.lead_in_s - 1.5).abs() < 1e-12 && (s.lead_out_s - 1.0).abs() < 1e-12);
        assert_eq!(s.seed, 7_572_027_606_497_655_076);
        assert_eq!(s.primary.text, "UR 5NN 07 07");
    }
}
