#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.5, measurement A2: the engine on the audio of the SDR receiver mode against the engine on the audio of the per-signal converter
//! of the IQ file path (`cw_iq::ddc::Ddc`, `IqJob`), on the same synthetic scenes (`cw_sim::iq`).
//! `cargo test -p cw-sdr --release --test rx_a2 -- --ignored --nocapture` prints the tables.

use cw_core::score::CerAccum;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_iq::ddc::Ddc;
use cw_sdr::rx::SsbConverter;
use cw_sim::iq::{render_iq, station_starts, tx_duration_s, IqScene, IqStation};
use std::collections::BTreeMap;

pub const RATE: u32 = 96_000;
pub const CENTER: f64 = 7_010_000.0;
pub const TUNE: f64 = CENTER - 300.0;

fn cfg(mode: Mode) -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode,
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    }
}

/// The text each channel decoded.
pub fn decode(audio: &[f32], mode: Mode) -> Vec<String> {
    let mut e = Engine::new(cfg(mode)).unwrap();
    let mut ev = Vec::new();
    for c in audio.chunks(4096) {
        e.push_audio(c, &mut ev);
    }
    e.finish(&mut ev);
    let mut by: BTreeMap<u32, Vec<cw_core::decoder::DecodedChar>> = BTreeMap::new();
    for x in ev {
        if let EngineEvent::Char { channel, ch } = x {
            by.entry(channel).or_default().push(ch);
        }
    }
    by.values()
        .map(|v| cw_core::decoder::chars_to_string(v))
        .collect()
}

/// What a station sent in the scene: its text once per complete transmission.
pub fn reference(st: &IqStation, duration_s: f64) -> String {
    let d = tx_duration_s(&st.text, st.wpm);
    let n = station_starts(st, duration_s)
        .iter()
        .filter(|&&t| t + d <= duration_s)
        .count()
        .max(1);
    vec![st.text.clone(); n].join(" ")
}

pub fn scene(seed: u64, snr: f64) -> IqScene {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let a = calls[(seed % 8) as usize];
    let b = calls[((seed / 3 + 1) % 8) as usize];
    let st = |text: &str, wpm: f64, off: f64, start: f64| IqStation {
        text: format!("CQ TEST {text} {text}"),
        wpm,
        offset_hz: off,
        snr_db: snr,
        start_s: start,
        repeat_gap_s: Some(3.0),
        carrier: false,
    };
    IqScene {
        seed,
        sample_rate: RATE,
        duration_s: 24.0,
        noise_dbfs: -40.0,
        stations: vec![st(a, 24.0, 400.0, 0.5), st(b, 30.0, 1000.0, 1.7)],
    }
}

/// Best CER of the stations' references against the texts decoded.
pub fn score(sc: &IqScene, texts: &[String], acc: &mut CerAccum) {
    for st in &sc.stations {
        let r = reference(st, sc.duration_s);
        let best = texts
            .iter()
            .map(|t| {
                let mut a = CerAccum::default();
                a.add(&r, t);
                (a.errors, t)
            })
            .min_by_key(|x| x.0);
        match best {
            Some((_, t)) => acc.add(&r, t),
            None => acc.add(&r, ""),
        }
    }
}

pub fn wide_audio(iq: &[(f32, f32)]) -> Vec<f32> {
    let mut c = SsbConverter::new(RATE, CENTER, TUNE, true, 1.0).unwrap();
    let mut out = Vec::new();
    for b in iq.chunks(8192) {
        c.process(b, &mut out);
    }
    out
}

pub fn ddc_audio(iq: &[(f32, f32)], offset: f64, gain: f64) -> Vec<f32> {
    let mut d = Ddc::new(RATE, offset, 600.0, 700.0, gain).unwrap();
    let mut out = Vec::new();
    for b in iq.chunks(8192) {
        d.process(b, &mut out);
    }
    d.finish(&mut out);
    out
}

#[test]
#[ignore]
fn measure() {
    let seeds: Vec<u64> = std::env::var("SEEDS")
        .map(|s| s.split(',').map(|x| x.parse().unwrap()).collect())
        .unwrap_or_else(|_| (1..=12).collect());
    for snr in [20.0, 12.0, 8.0] {
        let (mut a, mut b, mut c) = (
            CerAccum::default(),
            CerAccum::default(),
            CerAccum::default(),
        );
        for &seed in &seeds {
            let sc = scene(seed, snr);
            let iq = render_iq(&sc);
            let w = wide_audio(&iq);
            score(&sc, &decode(&w, Mode::Multi { max_channels: 8 }), &mut a);
            for st in &sc.stations {
                let r = reference(st, sc.duration_s);
                let wide = decode(
                    &w,
                    Mode::Fixed {
                        freq_hz: st.offset_hz + 300.0,
                    },
                );
                let best = wide
                    .iter()
                    .map(|t| {
                        let mut x = CerAccum::default();
                        x.add(&r, t);
                        (x.errors, t.clone())
                    })
                    .min_by_key(|x| x.0);
                c.add(&r, best.map(|x| x.1).as_deref().unwrap_or(""));
                let n = ddc_audio(&iq, st.offset_hz, 30.0);
                let r = reference(st, sc.duration_s);
                let texts = decode(&n, Mode::Fixed { freq_hz: 600.0 });
                let best = texts
                    .iter()
                    .map(|t| {
                        let mut x = CerAccum::default();
                        x.add(&r, t);
                        (x.errors, t.clone())
                    })
                    .min_by_key(|x| x.0);
                b.add(&r, best.map(|x| x.1).as_deref().unwrap_or(""));
            }
        }
        println!("SNR {snr}: receiver mode, tuned (Fixed) CER {:.4} ({} / {}); receiver mode, Multi CER {:.4} ({} / {}); per-signal converter CER {:.4} ({} / {})", c.cer(), c.errors, c.ref_len, a.cer(), a.errors, a.ref_len, b.cer(), b.errors, b.ref_len);
    }
}

/// The verdict: fresh seeds 101..116, thresholds A2a/A2b of `docs/QUESTIONS.md` (2026-12-10, T44.5).
#[test]
#[ignore]
fn verdict() {
    for snr in [20.0, 12.0, 8.0] {
        let (mut c, mut b) = (CerAccum::default(), CerAccum::default());
        for seed in 101..=116u64 {
            let sc = scene(seed, snr);
            let iq = render_iq(&sc);
            let w = wide_audio(&iq);
            for st in &sc.stations {
                let r = reference(st, sc.duration_s);
                let pick = |texts: Vec<String>| {
                    texts
                        .iter()
                        .map(|t| {
                            let mut x = CerAccum::default();
                            x.add(&r, t);
                            (x.errors, t.clone())
                        })
                        .min_by_key(|x| x.0)
                        .map(|x| x.1)
                        .unwrap_or_default()
                };
                c.add(
                    &r,
                    &pick(decode(
                        &w,
                        Mode::Fixed {
                            freq_hz: st.offset_hz + 300.0,
                        },
                    )),
                );
                b.add(
                    &r,
                    &pick(decode(
                        &ddc_audio(&iq, st.offset_hz, 30.0),
                        Mode::Fixed { freq_hz: 600.0 },
                    )),
                );
            }
        }
        let gap_pp = (c.cer() - b.cer()) * 100.0;
        println!("VERDICT SNR {snr}: tuned receiver mode CER {:.4}, per-signal CER {:.4}, difference {gap_pp:.2} pp", c.cer(), b.cer());
        assert!(gap_pp <= 1.0, "A2b failed at SNR {snr}: {gap_pp:.2} pp");
    }
}
