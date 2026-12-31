#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.19 thresholds R4 (decoding accuracy, IQ path against the audio path), R5 (budget), R6 (the default band is unchanged),
//! R7 (determinism) and the text of CW tracks next to RTTY (R3); `docs/QUESTIONS.md`. The heavy ones are ignored:
//!   cargo test -p cw-iq --release --test rttyband -- --ignored --nocapture --test-threads=1

use cw_core::decoder::chars_to_string;
use cw_core::rng::Rng;
use cw_core::{ita2, token};
use cw_engine::EngineEvent;
use cw_iq::live::{CloseReason, LiveBand, LiveConfig, LiveEvent};
use cw_iq::rttyband::{CW_KEEP_OUT_HZ, RTTY_ID_BASE};
use cw_iq::spectrum::WideSpectrum;
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use cw_rtty::{Decision, RttyConfig, RttyDecoder};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::path::PathBuf;
use std::sync::Arc;

const RATE: u32 = 384_000;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One RTTY station.
#[derive(Clone)]
struct Rtty {
    offset_hz: f64,
    baud: f64,
    /// Peak-to-floor SNR of a tone in a spectrum bin (the scale of the scout's tests), dB.
    snr_db: f64,
    text: String,
}

/// `(end time, mark)` runs of the keying of `text` after `lead_s` of mark; the text ends at the returned time.
fn runs_of(text: &str, baud: f64, lead_s: f64, total_s: f64) -> Vec<(f64, bool)> {
    let tokens = token::encode_lossy(text);
    let codes = ita2::encode_lossy(&tokens, true);
    let tb = 1.0 / baud;
    let mut runs = vec![(lead_s, true)];
    let mut t = lead_s;
    for c in codes {
        runs.push((t + tb, false));
        for i in 0..5 {
            runs.push((t + (2 + i) as f64 * tb, (c >> i) & 1 == 1));
        }
        runs.push((t + 7.5 * tb, true));
        t += 7.5 * tb;
    }
    runs.push((total_s.max(t), true));
    runs
}

fn mark_at(runs: &[(f64, bool)], t: f64, cur: &mut usize) -> bool {
    while *cur + 1 < runs.len() && runs[*cur].0 <= t {
        *cur += 1;
    }
    runs[*cur].1
}

/// Complex RTTY signal at `RATE`; mark is the upper tone, as on the air, noise not included.
fn rtty_signal(st: &Rtty, secs: f64, floor_bin: f64, add_to: &mut [(f32, f32)]) {
    let fs = f64::from(RATE);
    let a = (10f64.powf(st.snr_db / 10.0) * floor_bin).sqrt();
    let runs = runs_of(&st.text, st.baud, 0.5, secs);
    let (mut cur, mut phase) = (0usize, 0.0f64);
    for (i, o) in add_to.iter_mut().enumerate() {
        let mark = mark_at(&runs, i as f64 / fs, &mut cur);
        let f = st.offset_hz + if mark { 85.0 } else { -85.0 };
        phase += 2.0 * std::f64::consts::PI * f / fs;
        let (sn, cs) = phase.sin_cos();
        o.0 += (a * cs) as f32;
        o.1 += (a * sn) as f32;
    }
}

fn noise(n: usize, sigma: f64, seed: u64) -> Vec<(f32, f32)> {
    let mut rng = Rng::from_seed(seed);
    (0..n)
        .map(|_| ((sigma * rng.normal()) as f32, (sigma * rng.normal()) as f32))
        .collect()
}

fn floor_bin(sigma: f64) -> f64 {
    let spec = WideSpectrum::new(RATE).unwrap();
    2.0 * sigma * sigma * spec.noise_bandwidth_hz() / f64::from(RATE)
}

fn model() -> Arc<cw_decode::Model> {
    load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap()
}

/// Runs the frames through a band in pieces of `piece` frames; returns every event.
fn run_band(iq: &[(f32, f32)], cfg: LiveConfig, piece: usize) -> Vec<LiveEvent> {
    let mut band = LiveBand::new(cfg, model()).unwrap();
    let mut out = Vec::new();
    let mut peak = 0usize;
    for c in iq.chunks(piece) {
        band.push(c, &mut out).unwrap();
        peak = peak.max(band.active_tracks());
    }
    band.finish(&mut out).unwrap();
    let _ = peak;
    out
}

fn config(rtty: bool) -> LiveConfig {
    let mut c = LiveConfig::new(RATE, Some(7_048_000.0));
    c.rtty = rtty;
    c
}

/// The text of the RTTY tracks of the events, by track.
fn rtty_texts(ev: &[LiveEvent]) -> Vec<(u32, String)> {
    let mut by: std::collections::BTreeMap<u32, Vec<cw_core::decoder::DecodedChar>> =
        Default::default();
    for e in ev {
        if let LiveEvent::Engine(t) = e {
            if t.track >= RTTY_ID_BASE {
                if let EngineEvent::Char { ch, .. } = &t.event {
                    by.entry(t.track).or_default().push(ch.clone());
                }
            }
        }
    }
    by.into_iter()
        .map(|(k, v)| (k, chars_to_string(&v)))
        .collect()
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn levenshtein(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    cw_core::score::edit_distance_by(&a, &b, |x, y| x == y)
}

fn accuracy(sent: &str, got: &str) -> f64 {
    let (s, g) = (squeeze(sent), squeeze(got));
    1.0 - (levenshtein(&s, &g) as f64 / s.len().max(1) as f64).min(1.0)
}

const TEXT: &str = "CQ CQ TEST DE SP9ABC SP9ABC K  RTTY RY RY RY THE QUICK BROWN FOX 599 001 DE DL1XYZ K  CQ CQ DE OH2BH OH2BH PSE K";

fn long_text() -> String {
    let mut t = String::new();
    while t.len() < 230 {
        t.push_str(TEXT);
        t.push_str("  ");
    }
    t
}

/// The same keying as audio at 8 kHz, pair centred on 2000 Hz, noise such that the SNR per hertz equals that of the IQ signal.
fn audio_accuracy(st: &Rtty, secs: f64, sigma: f64, seed: u64) -> f64 {
    let fs = f64::from(RATE);
    let a2 = 10f64.powf(st.snr_db / 10.0) * floor_bin(sigma); // power of the complex tone
    let snr_density = a2 * fs / (2.0 * sigma * sigma);
    let amp = 0.5;
    let var = (amp * amp / 2.0) * 4000.0 / snr_density;
    let runs = runs_of(&st.text, st.baud, 0.5, secs);
    let n = (secs * 8000.0) as usize;
    let mut rng = Rng::from_seed(seed);
    let (mut cur, mut phase) = (0usize, 0.0f64);
    let audio: Vec<f32> = (0..n)
        .map(|i| {
            let mark = mark_at(&runs, i as f64 / 8000.0, &mut cur);
            let f = 2000.0 + if mark { -85.0 } else { 85.0 };
            phase += 2.0 * std::f64::consts::PI * f / 8000.0;
            (amp * phase.sin() + var.sqrt() * rng.normal()) as f32
        })
        .collect();
    let cfg = RttyConfig {
        center_hz: 2000.0,
        shift_hz: 170.0,
        baud: st.baud,
        reverse: false,
        usos: true,
    };
    let mut d = RttyDecoder::new(&cfg, Decision::Plain).unwrap();
    let mut out = Vec::new();
    d.process(&audio, &mut out);
    d.flush(&mut out);
    let chars: Vec<_> = out.iter().filter_map(|c| c.decoded()).collect();
    let g = chars_to_string(&chars);
    if st.snr_db == 24.0 {
        let (a, b) = (squeeze(&st.text), squeeze(&g));
        println!(
            "SENT ..{}\nGOT  ..{}",
            &a[a.len() - 50..],
            &b[b.len().saturating_sub(50)..]
        );
    }
    accuracy(&st.text, &g)
}

#[test]
#[ignore = "heavy"]
fn r4_iq_path_decodes_like_the_audio_path() {
    let sigma = 0.01;
    let secs = 66.0;
    let n = (secs * f64::from(RATE)) as usize;
    let mut rows = Vec::new();
    for snr in [14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0] {
        let st = Rtty {
            offset_hz: 23_456.0,
            baud: 45.45,
            snr_db: snr,
            text: long_text(),
        };
        let mut iq = noise(n, sigma, 3);
        rtty_signal(&st, secs, floor_bin(sigma), &mut iq);
        let ev = run_band(&iq, config(true), 16_384);
        let texts = rtty_texts(&ev);
        let got = texts
            .iter()
            .map(|t| t.1.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let acc_iq = if texts.is_empty() {
            0.0
        } else {
            accuracy(&st.text, &got)
        };
        let acc_audio = audio_accuracy(&st, secs, sigma, 4);
        println!(
            "SNR {snr:4.1} dB: audio {:.1} %, IQ {:.1} % ({} RTTY tracks)",
            100.0 * acc_audio,
            100.0 * acc_iq,
            texts.len()
        );
        rows.push((snr, acc_audio, acc_iq));
    }
    // R4: where the audio path has >= 95 %, the IQ path has >= 95 % and is within 2 points
    let mut checked = 0;
    for (snr, a, i) in rows {
        if a >= 0.95 {
            checked += 1;
            assert!(i >= 0.95, "IQ path {i:.3} at {snr} dB");
            assert!(a - i <= 0.02, "difference {:.3} at {snr} dB", a - i);
        }
    }
    assert!(checked > 0, "no level with an audio accuracy of 95 %");
}

fn cw_scene(seed: u64, secs: f64, n: usize, first: f64, snr_db: f64) -> IqScene {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    IqScene {
        seed,
        sample_rate: RATE,
        duration_s: secs,
        noise_dbfs: -40.0,
        stations: (0..n)
            .map(|k| IqStation {
                text: format!("CQ TEST DE {} {} K", calls[k % 8], calls[k % 8]),
                wpm: 20.0 + (k % 4) as f64 * 3.0,
                offset_hz: first + k as f64 * 23_000.0,
                snr_db,
                start_s: 0.3 * (k % 5) as f64,
                repeat_gap_s: Some(1.5),
                carrier: false,
            })
            .collect(),
    }
}

/// Texts of the CW tracks (track number -> serialized transmissions) of the events.
fn cw_closed(ev: &[LiveEvent]) -> Vec<(u32, String, CloseReason)> {
    ev.iter()
        .filter_map(|e| match e {
            LiveEvent::Closed { track, reason, tx } if *track < RTTY_ID_BASE => {
                Some((*track, serde_json::to_string(tx).unwrap(), *reason))
            }
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "heavy"]
fn r3_r6_r7_mixed_scene() {
    let secs = 66.0;
    let sigma = (1e-4f64 / 2.0).sqrt();
    let mut iq = render_iq(&cw_scene(9, secs, 6, -150_000.0, 20.0));
    let rtty: Vec<Rtty> = (0..3)
        .map(|i| Rtty {
            offset_hz: -140_000.0 + 23_000.0 * (2 * i) as f64 + 11_500.0,
            baud: 45.45,
            snr_db: 18.0,
            text: long_text(),
        })
        .collect();
    for r in &rtty {
        rtty_signal(r, secs, floor_bin(sigma), &mut iq);
    }
    // R6: without the option the band is what it was (no RTTY events, same transmissions as before the option)
    let off = run_band(&iq, config(false), 16_384);
    assert!(off.iter().all(|e| !matches!(e, LiveEvent::RttyInfo { .. })));
    assert!(rtty_texts(&off).is_empty());
    // R7: the same events for any cut of the input
    let on_a = run_band(&iq, config(true), 16_384);
    let on_b = run_band(&iq, config(true), 5_000);
    let key = |ev: &[LiveEvent]| -> Vec<String> {
        ev.iter()
            .filter(|e| match e {
                LiveEvent::Engine(t) => t.track >= RTTY_ID_BASE,
                LiveEvent::Opened { track, .. } | LiveEvent::Closed { track, .. } => {
                    *track >= RTTY_ID_BASE
                }
                LiveEvent::RttyInfo { .. } => true,
                _ => false,
            })
            .map(|e| match e {
                // the times of characters agree to a microsecond (the decoder sums its time in pieces of the audio it was given)
                LiveEvent::Engine(t) => match &t.event {
                    EngineEvent::Char { ch, .. } => {
                        format!(
                            "{} {} {:.5} {:.4}",
                            t.track, ch.token, ch.time_s, ch.confidence
                        )
                    }
                    other => format!("{other:?}"),
                },
                _ => format!("{e:?}"),
            })
            .collect()
    };
    let (ka, kb) = (key(&on_a), key(&on_b));
    if let Some(i) = (0..ka.len().min(kb.len())).find(|&i| ka[i] != kb[i]) {
        panic!(
            "first difference at {i} of {}/{}:\n{}\n{}",
            ka.len(),
            kb.len(),
            ka[i],
            kb[i]
        );
    }
    assert_eq!(
        ka.len(),
        kb.len(),
        "RTTY events depend on the cut of the input"
    );
    assert_eq!(cw_closed(&on_a), cw_closed(&on_b));
    // the RTTY signals are found and decoded
    let texts = rtty_texts(&on_a);
    println!("RTTY tracks: {}", texts.len());
    for (id, t) in &texts {
        println!(
            "  {id:#x}: {:.1} % {}",
            100.0 * accuracy(&long_text(), t),
            &squeeze(t)[..40.min(squeeze(t).len())]
        );
    }
    assert_eq!(texts.len(), 3, "three RTTY signals");
    for (_, t) in &texts {
        assert!(accuracy(&long_text(), t) >= 0.95);
    }
    // R3: CW tracks that are not under a pair have the same transmissions with and without RTTY
    let a = cw_closed(&off);
    let b = cw_closed(&on_a);
    let (mut same, mut under) = (0, 0);
    for (id, tx, _) in &a {
        if b.iter().any(|x| x.0 == *id && x.1 == *tx) {
            same += 1;
            continue;
        }
        // a track that changed or was never opened lies on the tones of an RTTY signal
        let bb = off
            .iter()
            .find_map(|e| match e {
                LiveEvent::Opened { track, bb_hz, .. } if track == id => Some(*bb_hz),
                _ => None,
            })
            .unwrap();
        assert!(
            rtty.iter()
                .any(|r| (bb - r.offset_hz).abs() <= 85.0 + CW_KEEP_OUT_HZ),
            "the CW track at {bb} Hz changed and is under no RTTY signal"
        );
        under += 1;
    }
    println!(
        "CW tracks: {} without RTTY; with: {same} identical, {under} under an RTTY signal",
        a.len()
    );
    assert!(same >= 6);
}

#[test]
#[ignore = "heavy"]
fn r5_budget_is_shared() {
    let secs = 30.0;
    let sigma = (1e-4f64 / 2.0).sqrt();
    let mut iq = render_iq(&cw_scene(10, secs, 6, -150_000.0, 12.0));
    for i in 0..4 {
        rtty_signal(
            &Rtty {
                offset_hz: -138_000.0 + 46_000.0 * i as f64,
                baud: 45.45,
                snr_db: 38.0,
                text: long_text(),
            },
            secs,
            floor_bin(sigma),
            &mut iq,
        );
    }
    let mut cfg = config(true);
    cfg.max_tracks = 5;
    let mut band = LiveBand::new(cfg, model()).unwrap();
    let mut out = Vec::new();
    let (mut peak, mut rtty_seen, mut cw_seen) = (0, false, false);
    for c in iq.chunks(16_384) {
        band.push(c, &mut out).unwrap();
        peak = peak.max(band.active_tracks());
    }
    println!("tracks at the end: {:?}", band.track_snrs());
    for e in &out {
        if let LiveEvent::Opened { track, .. } = e {
            if *track >= RTTY_ID_BASE {
                rtty_seen = true;
            } else {
                cw_seen = true;
            }
        }
    }
    println!("peak {peak} tracks of 5; RTTY opened {rtty_seen}, CW opened {cw_seen}");
    assert!(peak <= 5);
    assert!(rtty_seen && cw_seen);
}

/// T69.5: the mark is the upper tone on the air, and a contest is short transmissions with pauses. Not ignored: it is small.
#[test]
fn short_transmissions_with_the_mark_above_are_read() {
    let rate = 48_000u32;
    let fs = f64::from(rate);
    let mut iq = noise((42.0 * fs) as usize, 0.01, 6);
    for (k, from) in [1.0, 9.0, 17.0, 25.0, 33.0].into_iter().enumerate() {
        let text = format!("CQ TEST SP{k}ABC SP{k}ABC CQ");
        let runs = runs_of(&text, 45.45, 0.2, 0.0);
        let len = runs.last().unwrap().0;
        let (mut cur, mut phase) = (0usize, 0.0f64);
        let at = (from * fs) as usize;
        for (i, o) in iq[at..at + (len * fs) as usize].iter_mut().enumerate() {
            let mark = mark_at(&runs, i as f64 / fs, &mut cur);
            phase += 2.0 * std::f64::consts::PI * (7_000.0 + if mark { 85.0 } else { -85.0 }) / fs;
            o.0 += (0.02 * phase.cos()) as f32;
            o.1 += (0.02 * phase.sin()) as f32;
        }
    }
    let mut cfg = LiveConfig::new(rate, Some(14_080_000.0));
    cfg.rtty = true;
    let ev = run_band(&iq, cfg, 4096);
    let texts = rtty_texts(&ev);
    assert_eq!(texts.len(), 1, "{texts:?}");
    for k in 0..5 {
        let cq = format!("CQ TEST SP{k}ABC SP{k}ABC CQ");
        assert!(squeeze(&texts[0].1).contains(&cq), "{cq}: {texts:?}");
    }
}

#[test]
fn the_exclusive_mode_ignores_cw_and_works_without_a_neural_model() {
    use cw_iq::bandpool::{BandPool, BandStep};

    let secs = 16.0;
    let sigma = (1e-4f64 / 2.0).sqrt();
    let mut iq = render_iq(&cw_scene(22, secs, 2, -60_000.0, 25.0));
    let station = Rtty {
        offset_hz: 20_000.0,
        baud: 45.45,
        snr_db: 26.0,
        text: long_text(),
    };
    rtty_signal(&station, secs, floor_bin(sigma), &mut iq);
    let cw = run_band(&iq, config(false), RATE as usize / 10);
    assert!(cw
        .iter()
        .any(|e| matches!(e, LiveEvent::Opened { track, .. } if *track < RTTY_ID_BASE)));

    let run = |workers| {
        let cfg = config(false);
        let mut band = LiveBand::new_rtty(cfg).unwrap();
        let mut pool = BandPool::new(workers);
        let mut events = Vec::new();
        for frames in iq.chunks(RATE as usize / 10) {
            pool.step(
                vec![BandStep {
                    band: &mut band,
                    frames,
                    max_tracks: 32,
                }],
                &mut events,
            )
            .unwrap();
        }
        pool.finish(vec![&mut band], &mut events).unwrap();
        let events: Vec<_> = events.into_iter().map(|(_, event)| event).collect();
        assert!(events
            .iter()
            .any(|e| matches!(e, LiveEvent::Opened { track, .. } if *track >= RTTY_ID_BASE)));
        assert!(events
            .iter()
            .all(|e| !matches!(e, LiveEvent::Opened { track, .. } if *track < RTTY_ID_BASE)));
        assert!(!rtty_texts(&events).is_empty());
        rtty_texts(&events)
    };
    assert_eq!(run(0), run(2));
}

/// Two or three RTTY pairs for the tests of the wanted one: each `(offset, peak-to-floor ratio, first second)`.
fn pairs(secs: f64, stations: &[(f64, f64, f64)]) -> Vec<(f32, f32)> {
    let sigma = (1e-4f64 / 2.0).sqrt();
    let fs = f64::from(RATE);
    let mut iq = noise((secs * fs) as usize, sigma, 4438);
    for &(offset_hz, snr_db, from_s) in stations {
        let st = Rtty {
            offset_hz,
            baud: 45.45,
            snr_db,
            text: long_text(),
        };
        let at = (from_s * fs) as usize;
        rtty_signal(&st, secs - from_s, floor_bin(sigma), &mut iq[at..]);
    }
    iq
}

/// Pushes `iq` into an RTTY-only band of `max_tracks` decoders that wants `wanted`, then takes decoders away until `shed_to` are left
/// (when given). Returns the offsets in kHz of the pairs decoded at the end and of those that ever got a decoder.
fn decoded_pairs(
    iq: &[(f32, f32)],
    max_tracks: usize,
    wanted: &[f64],
    shed_to: Option<usize>,
) -> (Vec<i64>, Vec<i64>) {
    let mut cfg = config(false);
    cfg.max_tracks = max_tracks;
    let mut band = LiveBand::new_rtty(cfg).unwrap();
    band.set_wanted(wanted.to_vec());
    let mut ev = Vec::new();
    for c in iq.chunks(RATE as usize / 10) {
        band.push(c, &mut ev).unwrap();
    }
    if let Some(n) = shed_to {
        band.shed_to(n, &mut ev).unwrap();
    }
    let khz = |hz: f64| (hz / 1000.0).round() as i64;
    let mut now: Vec<i64> = band
        .signals()
        .iter()
        .filter(|s| s.decoded)
        .map(|s| khz(s.bb_hz))
        .collect();
    let mut ever: Vec<i64> = ev
        .iter()
        .filter_map(|e| match e {
            LiveEvent::Opened { bb_hz, .. } => Some(khz(*bb_hz)),
            _ => None,
        })
        .collect();
    now.sort_unstable();
    ever.sort_unstable();
    ever.dedup();
    (now, ever)
}

/// T44.36: with all decoders busy a wanted pair keeps its own, gets one when it has none, and is not pushed out by a newcomer that is
/// weaker than all the others.
#[test]
fn a_wanted_rtty_pair_keeps_its_decoder_or_gets_one() {
    let (weak, strong) = (-40_000.0, 20_000.0);
    let two = pairs(12.0, &[(weak, 28.0, 0.0), (strong, 40.0, 0.0)]);
    // taken away: the wanted one stays
    assert_eq!(decoded_pairs(&two, 2, &[], Some(1)).0, [20]);
    assert_eq!(decoded_pairs(&two, 2, &[weak], Some(1)).0, [-40]);
    // given out: the wanted one of two waiting pairs gets the only decoder
    assert_eq!(decoded_pairs(&two, 1, &[], None).0, [20]);
    assert_eq!(decoded_pairs(&two, 1, &[weak], None).0, [-40]);
    // a newcomer, clearly stronger than the wanted pair and weaker than the other one
    let three = pairs(
        24.0,
        &[
            (weak, 26.0, 0.0),
            (strong, 44.0, 0.0),
            (60_000.0, 36.0, 10.0),
        ],
    );
    assert_eq!(decoded_pairs(&three, 2, &[], None).1, [-40, 20, 60]);
    assert_eq!(decoded_pairs(&three, 2, &[weak], None).1, [-40, 20]);
}
