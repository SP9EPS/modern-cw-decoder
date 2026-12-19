#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.19 thresholds R2 (detection of RTTY pairs in the window) and R3 (no RTTY found among CW stations or in noise); `docs/QUESTIONS.md`.
//!   cargo test -p cw-iq --release --test rttyscout -- --ignored --nocapture --test-threads=1

use cw_core::rng::Rng;
use cw_iq::rttyscout::RttyScout;
use cw_iq::spectrum::{WideSpectrum, USABLE_FRACTION};
use cw_sim::iq::{render_iq, IqScene, IqStation};

const RATE: u32 = 384_000;
const SIGMA: f64 = 0.01; // per I and Q

/// One RTTY station: offset (Hz from the window centre), baud, peak-to-floor SNR of a tone in a spectrum bin, dB.
struct Rtty {
    offset_hz: f64,
    baud: f64,
    snr_db: f64,
}

fn rtty_iq(stations: &[Rtty], secs: f64, spec: &WideSpectrum, seed: u64) -> Vec<(f32, f32)> {
    let fs = f64::from(RATE);
    let n = (secs * fs) as usize;
    let floor_bin = 2.0 * SIGMA * SIGMA * spec.noise_bandwidth_hz() / fs;
    let mut rng = Rng::from_seed(seed);
    let mut out: Vec<(f32, f32)> = (0..n)
        .map(|_| ((SIGMA * rng.normal()) as f32, (SIGMA * rng.normal()) as f32))
        .collect();
    for (si, s) in stations.iter().enumerate() {
        let a = (10f64.powf(s.snr_db / 10.0) * floor_bin).sqrt();
        let mut r = Rng::from_seed(seed ^ (0x9e37 + si as u64));
        let spb = fs / s.baud;
        let (mut bit, mut next, mut phase) = (true, 0.0f64, 0.0f64);
        for (i, o) in out.iter_mut().enumerate() {
            if i as f64 >= next {
                bit = r.bool(0.5);
                next += spb;
            }
            let f = s.offset_hz + if bit { 85.0 } else { -85.0 };
            phase += 2.0 * std::f64::consts::PI * f / fs;
            let (sn, cs) = phase.sin_cos();
            o.0 += (a * cs) as f32;
            o.1 += (a * sn) as f32;
        }
        let _ = si;
    }
    out
}

fn run(iq: &[(f32, f32)]) -> Vec<cw_iq::rttyscout::RttyFind> {
    let mut spec = WideSpectrum::new(RATE).unwrap();
    let mut sc = RttyScout::new(
        f64::from(RATE),
        spec.n,
        spec.hop,
        USABLE_FRACTION * f64::from(RATE),
        &[170.0],
    );
    for c in iq.chunks(16_384) {
        spec.process(c, &mut |start, row| sc.push_row(start, row));
    }
    sc.finds()
}

#[test]
#[ignore = "heavy"]
fn r2_rtty_pairs_are_found_across_the_window() {
    for seed in [11, 12, 13] {
        r2_once(seed);
    }
}

fn r2_once(seed: u64) {
    let spec = WideSpectrum::new(RATE).unwrap();
    let bauds = [45.45, 50.0, 75.0];
    let st: Vec<Rtty> = (0..41)
        .map(|i| Rtty {
            offset_hz: -180_000.0 + 9_000.0 * i as f64 + 37.0 * (i % 5) as f64,
            baud: bauds[i % 3],
            snr_db: 14.0,
        })
        .collect();
    let iq = rtty_iq(&st, 16.0, &spec, seed);
    let finds = run(&iq);
    let (mut hit, mut late) = (0, 0);
    for s in &st {
        if let Some(f) = finds.iter().find(|f| {
            (f.center_bb_hz - s.offset_hz).abs() <= 15.0 && (f.shift_hz - 170.0).abs() < 1.0
        }) {
            hit += 1;
            println!(
                "found {:+9.1} Hz ({:.2} Bd) at {:.1} s, corr {:.2}, snr {:.1}",
                s.offset_hz, s.baud, f.t_first_s, f.corr, f.snr_db
            );
            if f.t_first_s > 10.0 {
                late += 1;
            }
        } else {
            println!("MISSED {:+9.1} Hz ({:.2} Bd)", s.offset_hz, s.baud);
        }
    }
    println!(
        "R2 seed {seed}: {hit} of {} found ({late} of them after 10 s); {} finds in all",
        st.len(),
        finds.len()
    );
    assert!((hit - late) as f64 >= 0.9 * st.len() as f64);
}

#[test]
#[ignore = "heavy"]
fn r3_no_rtty_among_cw_stations_or_in_noise() {
    let calls = [
        "SP9ABC", "DL1XYZ", "K1ABC", "OH2BH", "JA1ZZZ", "EA5QQ", "G4ABC", "PY2XX",
    ];
    let stations = (0..40)
        .map(|k| IqStation {
            text: format!("CQ TEST {} {}", calls[k % 8], calls[k % 8]),
            wpm: 18.0 + (k % 7) as f64 * 3.0,
            // pairs 170 Hz apart on purpose: two independent CW stations
            offset_hz: -170_000.0
                + (k / 2) as f64 * 17_000.0
                + if k % 2 == 1 { 170.0 } else { 0.0 },
            snr_db: 14.0,
            start_s: 0.2 * (k % 5) as f64,
            repeat_gap_s: Some(1.0),
            carrier: false,
        })
        .collect();
    let scene = IqScene {
        seed: 5,
        sample_rate: RATE,
        duration_s: 30.0,
        noise_dbfs: -40.0,
        stations,
    };
    let iq = render_iq(&scene);
    let finds = run(&iq);
    println!(
        "R3 CW: {} false RTTY finds among 40 CW stations (20 pairs 170 Hz apart)",
        finds.len()
    );
    assert!(finds.is_empty());
    // noise only, 100 s
    let spec = WideSpectrum::new(RATE).unwrap();
    let iq = rtty_iq(&[], 100.0, &spec, 3);
    let finds = run(&iq);
    println!("R3 noise: {} false finds in 100 s", finds.len());
    assert!(finds.len() <= 1);
}

/// What the scout adds to the spectrum of one window, in cores of a real-time stream.
#[test]
#[ignore = "measurement"]
fn scout_cost() {
    let spec0 = WideSpectrum::new(RATE).unwrap();
    let iq = rtty_iq(&[], 40.0, &spec0, 9);
    let secs = iq.len() as f64 / f64::from(RATE);
    let time = |with: bool| {
        let mut spec = WideSpectrum::new(RATE).unwrap();
        let mut sc = RttyScout::new(
            f64::from(RATE),
            spec.n,
            spec.hop,
            USABLE_FRACTION * f64::from(RATE),
            &[170.0],
        );
        let t = std::time::Instant::now();
        for c in iq.chunks(16_384) {
            spec.process(c, &mut |start, row| {
                if with {
                    sc.push_row(start, row);
                }
            });
        }
        t.elapsed().as_secs_f64() / secs
    };
    let (a, b) = (time(false), time(true));
    println!(
        "scout cost: spectrum {a:.4} core, spectrum + scout {b:.4} core, scout {:.4} core",
        b - a
    );
}
