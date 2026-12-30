#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Long-run test (Q5): 2 hours of stream time in Multi mode with appearing/disappearing
//! stations, QSB and QRN. Run with `cargo test --release -p cw-engine -- --ignored soak`.

use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_core::rng::Rng;
use cw_core::score::CerAccum;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::noise::Qrn;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Labels, QrmStation, Scenario, Station};
use cw_sim::textgen::{gen_text_for_duration, nominal_duration_s};
use cw_sim::tx::TxParams;
use std::collections::BTreeMap;
use std::time::Instant;

const SEGMENT_S: f64 = 600.0;
const SEGMENTS: usize = 12; // 2 hours
const PRIMARY_HZ: f64 = 600.0;
const WEIGHTS: [f64; 8] = [3.0, 3.0, 3.0, 1.5, 1.0, 0.0, 0.0, 1.0];

fn station(text: String, wpm: f64, freq: f64, fading: Fading) -> Station {
    Station {
        text,
        fist: Fist::machine(wpm),
        tx: TxParams::clean(freq),
        fading,
    }
}

/// One 10-minute segment: a primary station and five others that appear and vanish at random.
fn segment(k: usize) -> (Vec<f32>, Labels) {
    let mut rng = Rng::from_seed(1000 + k as u64);
    let primary_text =
        gen_text_for_duration(&WEIGHTS, 22.0, SEGMENT_S - 40.0, SEGMENT_S - 20.0, &mut rng).text;
    let mut qrm = Vec::new();
    for (i, f) in [850.0, 1100.0, 1400.0, 1700.0, 2000.0].iter().enumerate() {
        let wpm = rng.range(18.0, 30.0);
        let on_s = rng.range(60.0, 240.0);
        let text = gen_text_for_duration(&WEIGHTS, wpm, on_s, on_s + 20.0, &mut rng).text;
        let _ = nominal_duration_s(&text, wpm);
        qrm.push(QrmStation {
            station: station(
                text,
                wpm,
                *f,
                Fading::Rayleigh {
                    doppler_hz: 0.3 + 0.1 * i as f64,
                },
            ),
            rel_db: rng.range(-6.0, 3.0),
            start_s: rng.range(0.0, SEGMENT_S - 250.0),
        });
    }
    let sc = Scenario {
        seed: 5000 + k as u64,
        lead_in_s: 5.0,
        lead_out_s: 5.0,
        // content fills the segment: the clip lasts exactly SEGMENT_S
        min_content_s: SEGMENT_S - 10.0,
        primary: station(
            primary_text,
            22.0,
            PRIMARY_HZ,
            Fading::Rayleigh { doppler_hz: 0.2 },
        ),
        callsigns: vec![],
        snr_db: 12.0,
        qrm,
        qrn: vec![Qrn::Impulses {
            rate_hz: 1.0,
            level_db: 15.0,
            level_sigma_db: 3.0,
        }],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc)
}

#[test]
#[ignore = "two hours of stream time; run manually in --release"]
fn soak_two_hours() {
    let t0 = Instant::now();
    let mut e = Engine::new(EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Multi { max_channels: 8 },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    })
    .unwrap();
    let mut events = Vec::new();
    let mut offsets = Vec::new(); // (stream start, stream end, labels) per segment
    let mut start = 0.0;
    let mut bytes_10min = 0usize;
    let mut peak_open = 0usize;
    let mut max_bytes = 0usize;
    for k in 0..SEGMENTS {
        let (audio, labels) = segment(k);
        let end = start + audio.len() as f64 / 8000.0;
        offsets.push((start, end, labels));
        for b in audio.chunks(1024) {
            e.push_audio(b, &mut events);
            peak_open = peak_open.max(e.channels().len());
            max_bytes = max_bytes.max(e.debug_buffer_bytes());
        }
        start += audio.len() as f64 / 8000.0;
        if k == 0 {
            bytes_10min = e.debug_buffer_bytes();
        }
    }
    e.finish(&mut events);
    assert!(
        (start - 7200.0).abs() < 0.01,
        "stream lasted {start} s, expected 7200 s"
    );
    let bytes_end = max_bytes;

    // per-channel invariants
    let mut last_time: BTreeMap<u32, f64> = BTreeMap::new();
    let (mut opened, mut closed) = (0usize, 0usize);
    let mut open_now = 0i64;
    let mut chars_by_channel: BTreeMap<u32, Vec<(f64, DecodedChar)>> = BTreeMap::new();
    let mut freq_of: BTreeMap<u32, f64> = BTreeMap::new();
    for ev in &events {
        match ev {
            EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } => {
                opened += 1;
                open_now += 1;
                assert!(open_now <= 8, "more than 8 channels open");
                freq_of.insert(*channel, *freq_hz);
            }
            EngineEvent::ChannelClosed { .. } => {
                closed += 1;
                open_now -= 1;
            }
            EngineEvent::Char { channel, ch } => {
                let t = last_time.entry(*channel).or_insert(f64::MIN);
                assert!(
                    ch.time_s >= *t - 1e-9,
                    "char times went backwards in channel {channel}"
                );
                *t = ch.time_s;
                chars_by_channel
                    .entry(*channel)
                    .or_default()
                    .push((ch.time_s, ch.clone()));
            }
            EngineEvent::CallCandidate(c) => {
                assert!(c.seen >= 1 && c.t_first <= c.t_last, "{c:?}");
                assert!(c.text.chars().count() >= 3, "{c:?}");
            }
            EngineEvent::FinalText { .. } => panic!("no second opinion here"),
            EngineEvent::WordCut { start: false, .. } => {
                panic!("the sound came to its end by itself")
            }
            EngineEvent::WordCut { time_s, .. } => assert!(time_s.is_finite()),
            EngineEvent::Spectrum { .. }
            | EngineEvent::Status { .. }
            | EngineEvent::RecordingStarted { .. }
            | EngineEvent::RecordingStopped
            | EngineEvent::Features { .. }
            | EngineEvent::Settled { .. }
            | EngineEvent::Revision { .. }
            | EngineEvent::ZoneWarnings { .. }
            | EngineEvent::KeyRun { .. }
            | EngineEvent::KeyDown { .. }
            | EngineEvent::PileupWord(_)
            | EngineEvent::PileupReset
            | EngineEvent::DialTurned { .. }
            | EngineEvent::Error(_)
            | EngineEvent::DecoderStopped(_) => {}
        }
    }
    assert_eq!(opened, closed, "every opened channel must be closed");
    assert_eq!(open_now, 0);
    assert!(peak_open <= 8);
    assert!(
        opened >= 12,
        "scene produced only {opened} channel openings"
    );

    // memory must stay bounded
    assert!(
        bytes_end as f64 <= 1.5 * bytes_10min.max(1) as f64,
        "buffers grew: {bytes_10min} -> {bytes_end}"
    );

    // no degradation: CER of the primary station in the first and the last segment
    let cer = |k: usize| {
        let (s0, s1, labels) = &offsets[k];
        let mut chars: Vec<DecodedChar> = Vec::new();
        for (id, list) in &chars_by_channel {
            let f = freq_of[id];
            if (f - PRIMARY_HZ).abs() <= 20.0 {
                chars.extend(
                    list.iter()
                        .filter(|(t, _)| *t >= *s0 && *t < *s1)
                        .map(|(_, c)| c.clone()),
                );
            }
        }
        chars.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        let mut acc = CerAccum::default();
        acc.add(&labels.text, &chars_to_string(&chars));
        acc.cer()
    };
    let (first, last) = (cer(0), cer(SEGMENTS - 1));
    eprintln!(
        "soak: wall {:.1} s, openings {opened}, peak open {peak_open}, buffers {bytes_10min} -> {bytes_end} B, CER first {first:.3} last {last:.3}",
        t0.elapsed().as_secs_f64()
    );
    assert!(
        last <= first + 0.03,
        "degradation: CER {first:.3} -> {last:.3}"
    );
}
