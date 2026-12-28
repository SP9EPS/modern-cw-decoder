#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// the fingerprints are bit-exact hashes of float output, which differs between platforms (libm), so the test runs off Windows only
#![cfg(not(windows))]
//! T44.30 N1: [`LiveBand`] reports the same events in the same order as before its step was split into jobs of tracks. The scenes go
//! through what the fingerprints of the skimmer and of the track do not: tracks replaced by stronger ones, tracks opened long after
//! their first hit (the history no longer reaches it), segments, a gap, a change of the centre, RTTY next to CW, a budget changed
//! from outside; the input is cut into pieces of random sizes.
//!
//! Two fingerprints (FNV-1a) per scene. The asserted one is of what the detector and the bookkeeping decide (openings, ends,
//! skipped tracks, in order), taken from the code before the change (`d7cee75`). The other one also covers the characters; it depends on the
//! matrix kernels the processor gets (as in `track_golden.rs`), so it is only printed, to compare two builds on one machine:
//!   cargo test -p cw-iq --release --test live_golden -- --nocapture

use cw_core::rng::Rng;
use cw_core::{ita2, token};
use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::trackdec::{load_model, AfcRange};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::collections::BTreeMap;
use std::path::Path;

type Iq = Vec<(f32, f32)>;

fn fnv(h: &mut u64, s: &str) {
    for b in s.bytes() {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

/// `(what the detector and the bookkeeping decide, everything)`; everything track by track, for the order between tracks is not promised.
fn fingerprints(ev: &[LiveEvent]) -> (u64, u64) {
    let (mut a, mut b) = (0xcbf2_9ce4_8422_2325u64, 0xcbf2_9ce4_8422_2325u64);
    let mut of = BTreeMap::new();
    for e in ev {
        let track = match e {
            LiveEvent::Engine(t) => t.track,
            LiveEvent::Closed { track, .. } => *track,
            _ => u32::MAX,
        };
        fnv(of.entry(track).or_insert(b), &format!("{e:?}"));
        match e {
            LiveEvent::Engine(_) => {}
            LiveEvent::Closed { track, reason, .. } => {
                fnv(&mut a, &format!("closed {track} {reason:?}"));
            }
            e => fnv(&mut a, &format!("{e:?}")),
        }
    }
    fnv(&mut b, &format!("{of:?}"));
    (a, b)
}

/// The characters and the transmissions of every track. Not the confidences, whose last bits depend on the kernels of the processor.
fn texts(ev: &[LiveEvent]) -> u64 {
    let mut of: BTreeMap<u32, String> = BTreeMap::new();
    for e in ev {
        match e {
            LiveEvent::Engine(t) => {
                if let cw_engine::EngineEvent::Char { ch, .. } = &t.event {
                    of.entry(t.track)
                        .or_default()
                        .push_str(&format!("{} ", ch.token));
                }
            }
            LiveEvent::Closed { track, tx, .. } => {
                let said: Vec<&str> = tx.iter().map(|t| t.text.as_str()).collect();
                of.entry(*track).or_default().push_str(&format!("{said:?}"));
            }
            _ => {}
        }
    }
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    fnv(&mut h, &format!("{of:?}"));
    h
}

fn st(text: &str, wpm: f64, offset_hz: f64, snr_db: f64, start_s: f64, again: bool) -> IqStation {
    IqStation {
        text: text.into(),
        wpm,
        offset_hz,
        snr_db,
        start_s,
        repeat_gap_s: again.then_some(1.0),
        carrier: false,
    }
}

fn scene(seed: u64, sample_rate: u32, duration_s: f64, stations: Vec<IqStation>) -> Iq {
    render_iq(&IqScene {
        seed,
        sample_rate,
        duration_s,
        noise_dbfs: -45.0,
        stations,
    })
}

/// Every scene runs as before T70.6 (gate of 12 dB, no limit of the AFC), with the fingerprints of that time, and as it is now.
const BOTH: [bool; 2] = [true, false];

fn band(mut cfg: LiveConfig, before: bool) -> LiveBand {
    if before {
        cfg.gate_db = 12.0;
        cfg.afc = AfcRange(None);
    }
    LiveBand::new(
        cfg,
        load_model(Path::new("../../models/cw-v1-s-v7")).unwrap(),
    )
    .unwrap()
}

/// Pushes `iq` in pieces of random sizes up to `most`.
fn push_all(
    b: &mut LiveBand,
    iq: &[(f32, f32)],
    most: i64,
    rng: &mut Rng,
    out: &mut Vec<LiveEvent>,
) {
    let mut at = 0usize;
    while at < iq.len() {
        let n = (rng.int_range(1, most) as usize).min(iq.len() - at);
        b.push(&iq[at..at + n], out).unwrap();
        at += n;
    }
}

fn check(tag: &str, ev: &[LiveEvent], before: bool, want: [(u64, u64); 2]) {
    let ((a, b), c) = (fingerprints(ev), texts(ev));
    let count = |f: &dyn Fn(&LiveEvent) -> bool| ev.iter().filter(|e| f(e)).count();
    println!(
        "LIVE {tag} before {before}: opened {}, closed {}, skipped {}, events {}; decisions {a:#018x}, texts {c:#018x}, everything {b:#018x}",
        count(&|e| matches!(e, LiveEvent::Opened { .. })),
        count(&|e| matches!(e, LiveEvent::Closed { .. })),
        count(&|e| matches!(e, LiveEvent::Skipped { .. })),
        ev.len()
    );
    assert_eq!(
        (a, c),
        want[usize::from(!before)],
        "{tag}, before T70.6: {before}"
    );
}

/// Four strong stations hold the decoders for half a minute; the weaker ones, heard from the start, get theirs only then: the
/// frames before their first hit are long gone.
#[test]
fn tracks_opened_long_after_their_first_hit() {
    BOTH.into_iter()
        .for_each(tracks_opened_long_after_their_first_hit_of);
}

fn tracks_opened_long_after_their_first_hit_of(before: bool) {
    let long = "CQ TEST DE SP9ABC SP9ABC K CQ TEST DE SP9ABC SP9ABC K CQ TEST DE SP9ABC";
    let mut s: Vec<IqStation> = (0..4)
        .map(|k| {
            st(
                long,
                26.0,
                -18_000.0 + 3_100.0 * k as f64,
                26.0,
                0.5 + 0.2 * k as f64,
                false,
            )
        })
        .collect();
    for k in 0..5 {
        s.push(st(
            "CQ DE OH2BH K",
            20.0 + k as f64,
            1_000.0 + 2_700.0 * k as f64,
            14.0,
            1.0,
            true,
        ));
    }
    let iq = scene(301, 48_000, 72.0, s);
    let mut cfg = LiveConfig::new(48_000, Some(7_020_000.0));
    cfg.max_tracks = 4;
    let (mut b, mut out) = (band(cfg, before), Vec::new());
    push_all(&mut b, &iq, 30_000, &mut Rng::from_seed(1), &mut out);
    b.finish(&mut out).unwrap();
    check("late", &out, before, LATE);
}

/// More stations than decoders, stronger ones coming later, short segments, a band that owns only a part, and a budget that is
/// changed from outside as the skimmer does.
#[test]
fn a_crowd_with_segments_and_a_changing_budget() {
    BOTH.into_iter()
        .for_each(a_crowd_with_segments_and_a_changing_budget_of);
}

fn a_crowd_with_segments_and_a_changing_budget_of(before: bool) {
    let calls = [
        "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let s: Vec<IqStation> = (0..16)
        .map(|k| {
            let c = calls[k % 7];
            st(
                &format!("CQ TEST {c} {c}"),
                18.0 + 3.0 * (k % 5) as f64,
                -40_000.0 + 5_100.0 * k as f64,
                10.0 + 18.0 * ((k * 5) % 16) as f64 / 16.0,
                (k * 7 % 16) as f64 * 1.3,
                true,
            )
        })
        .collect();
    let iq = scene(302, 96_000, 42.0, s);
    let mut cfg = LiveConfig::new(96_000, None);
    cfg.max_tracks = 5;
    cfg.segment_s = 9.0;
    cfg.own_bb_hz = Some((-36_000.0, 33_000.0));
    let (mut b, mut out, mut rng) = (band(cfg, before), Vec::new(), Rng::from_seed(2));
    let part = iq.len() / 6;
    for (i, c) in iq.chunks(part).enumerate() {
        let n = [5usize, 3, 7, 0, 6, 4, 5][i];
        b.set_max_tracks(n);
        b.shed_to(n, &mut out).unwrap();
        push_all(&mut b, c, 60_000, &mut rng, &mut out);
        fnv_tracks(&mut b, &mut out);
    }
    b.finish(&mut out).unwrap();
    check("crowd", &out, before, CROWD);
}

/// Puts what the band says of its tracks into the events (as skipped tracks), so that the fingerprint covers it.
fn fnv_tracks(b: &mut LiveBand, out: &mut Vec<LiveEvent>) {
    for (track, snr_db, active) in b.track_snrs() {
        out.push(LiveEvent::Skipped {
            track,
            bb_hz: f64::from(u8::from(active)),
            snr_db,
        });
    }
}

/// A gap and a new centre in the middle of transmissions, at frame numbers that are not multiples of anything.
#[test]
fn a_gap_and_a_new_centre() {
    BOTH.into_iter().for_each(a_gap_and_a_new_centre_of);
}

fn a_gap_and_a_new_centre_of(before: bool) {
    let iq = scene(
        303,
        96_000,
        36.0,
        vec![
            st("CQ CQ DE DL1ABC DL1ABC K", 22.0, -20_000.0, 20.0, 1.0, true),
            st("CQ TEST SP5XYZ SP5XYZ", 28.0, 5_000.0, 18.0, 0.3, true),
            st("OK1ABC 5NN 15", 19.0, 31_000.0, 22.0, 2.0, true),
        ],
    );
    let (mut b, mut out, mut rng) = (
        band(LiveConfig::new(96_000, Some(7_048_000.0)), before),
        Vec::new(),
        Rng::from_seed(3),
    );
    let (c1, c2, c3) = (1_100_003, 2_300_777, 3_000_001);
    push_all(&mut b, &iq[..c1], 50_000, &mut rng, &mut out);
    b.gap(Some(12_345), &mut out).unwrap();
    push_all(&mut b, &iq[c1..c2], 50_000, &mut rng, &mut out);
    b.retune(7_030_000.0, &mut out).unwrap();
    push_all(&mut b, &iq[c2..c3], 50_000, &mut rng, &mut out);
    b.gap(None, &mut out).unwrap();
    push_all(&mut b, &iq[c3..], 50_000, &mut rng, &mut out);
    b.finish(&mut out).unwrap();
    check("gap", &out, before, GAP);
}

/// Input in pieces longer than the whole history, up to everything in one call: rows are made of all the frames, but the tracks get
/// only those the history holds at the end of the call.
#[test]
fn pieces_longer_than_the_history() {
    BOTH.into_iter().for_each(pieces_longer_than_the_history_of);
}

fn pieces_longer_than_the_history_of(before: bool) {
    let texts = [
        "CQ CQ DE SP9ABC SP9ABC K",
        "CQ TEST DL1XYZ DL1XYZ",
        "K1ABC 5NN 14",
    ];
    let s: Vec<IqStation> = (0..10)
        .map(|k| {
            st(
                texts[k % 3],
                18.0 + 2.5 * (k % 5) as f64,
                -20_000.0 + 3_900.0 * k as f64,
                12.0 + ((k * 7) % 12) as f64,
                0.5 + 6.3 * k as f64,
                k % 4 != 3,
            )
        })
        .collect();
    let iq = scene(305, 48_000, 70.0, s);
    let mut out = Vec::new();
    for piece in [iq.len(), iq.len() / 2 + 1, 700_001] {
        let mut cfg = LiveConfig::new(48_000, Some(7_020_000.0));
        cfg.max_tracks = 6;
        cfg.own_bb_hz = Some((-19_000.0, 17_000.0));
        let mut b = band(cfg, before);
        for c in iq.chunks(piece) {
            b.push(c, &mut out).unwrap();
        }
        fnv_tracks(&mut b, &mut out);
        b.finish(&mut out).unwrap();
    }
    check("long", &out, before, LONG);
}

/// Adds an RTTY signal (170 Hz, 45.45 Bd, the mark is the upper tone) of amplitude `a` from `from_s` on.
fn add_rtty(iq: &mut Iq, rate: f64, offset_hz: f64, a: f64, from_s: f64, text: &str) {
    let mut bits = vec![(0.5, true)];
    let tb = 1.0 / 45.45;
    for c in ita2::encode_lossy(&token::encode_lossy(text), true) {
        bits.push((tb, false));
        bits.extend((0..5).map(|i| (tb, (c >> i) & 1 == 1)));
        bits.push((1.5 * tb, true));
    }
    let mut ends = Vec::new();
    let mut t = from_s;
    for (d, m) in bits {
        t += d;
        ends.push((t, m));
    }
    let (mut cur, mut phase) = (0usize, 0.0f64);
    for (i, o) in iq.iter_mut().enumerate().skip((from_s * rate) as usize) {
        let now = i as f64 / rate;
        while cur + 1 < ends.len() && ends[cur].0 <= now {
            cur += 1;
        }
        let f = offset_hz + if ends[cur].1 { 85.0 } else { -85.0 };
        phase += 2.0 * std::f64::consts::PI * f / rate;
        o.0 += (a * phase.cos()) as f32;
        o.1 += (a * phase.sin()) as f32;
    }
}

/// RTTY signals next to CW, fewer decoders than signals: RTTY tracks take the place of CW tracks and the other way round.
#[test]
fn rtty_next_to_cw() {
    BOTH.into_iter().for_each(rtty_next_to_cw_of);
}

fn rtty_next_to_cw_of(before: bool) {
    let s: Vec<IqStation> = (0..6)
        .map(|k| {
            st(
                "CQ TEST K1ABC K1ABC",
                24.0,
                -38_000.0 + 6_300.0 * k as f64,
                12.0 + 2.0 * k as f64,
                0.4 * k as f64,
                true,
            )
        })
        .collect();
    let mut iq = scene(304, 96_000, 34.0, s);
    let text = "RYRYRYRY CQ CQ CQ DE DL1XYZ DL1XYZ PSE K TEST 599 001 ".repeat(4);
    for (k, a) in [0.02, 0.035, 0.012].iter().enumerate() {
        add_rtty(
            &mut iq,
            96_000.0,
            4_000.0 + 11_000.0 * k as f64,
            *a,
            1.0 + 6.0 * k as f64,
            &text,
        );
    }
    let mut cfg = LiveConfig::new(96_000, Some(14_080_000.0));
    cfg.rtty = true;
    cfg.max_tracks = 5;
    let (mut b, mut out) = (band(cfg, before), Vec::new());
    push_all(&mut b, &iq, 45_000, &mut Rng::from_seed(4), &mut out);
    fnv_tracks(&mut b, &mut out);
    b.finish(&mut out).unwrap();
    check("rtty", &out, before, RTTY);
}

/// The decisions and the texts, before T70.6 and now. The decisions of before are the values of that time, unchanged. Those of now were taken
/// anew when the limit of the AFC began to follow the station: a track that waited opens at its present tone (late, long), and new tones
/// are reported at the cuts (crowd).
const LATE: [(u64, u64); 2] = [
    (0xe6e3_7089_06c8_5989, 0x9fd0_a735_f558_1881),
    (0xf065_5327_7f72_b7df, 0x9fd0_a735_f558_1881),
];
const CROWD: [(u64, u64); 2] = [
    (0xd797_b2e8_ffc9_ceb7, 0xa9c0_0834_8b17_fbaa),
    (0xf7d7_3ba8_1859_dbef, 0xa9c0_0834_8b17_fbaa),
];
const GAP: [(u64, u64); 2] = [
    (0xf376_5ced_15e6_2137, 0x2333_495d_9913_c3e3),
    (0xeefa_8d2a_1637_35d4, 0x2333_495d_9913_c3e3),
];
/// This one was taken anew in T69.5, which changed the search for RTTY; the four without RTTY stayed.
const RTTY: [(u64, u64); 2] = [
    (0x9940_809f_37ce_5003, 0xfefd_88e6_0f0e_1b94),
    (0xc1e1_dfa3_aef0_9103, 0xfefd_88e6_0f0e_1b94),
];
const LONG: [(u64, u64); 2] = [
    (0x6712_46f6_20b5_8ea1, 0x570f_0241_4533_8c48),
    (0xdab2_a512_5bd3_f9ec, 0x570f_0241_4533_8c48),
];
