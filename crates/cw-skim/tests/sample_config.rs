#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC1.4a: the sample `skimmer.toml` parses and agrees with the recorder's `radiod@cwrec.conf`.

use cw_skim::SkimFile;
use std::path::Path;

const SAMPLE: &str = include_str!("../skimmer.toml");

/// `7m02` -> 7 020 000.
fn hertz(s: &str) -> f64 {
    let (whole, frac) = s.split_once('m').unwrap();
    format!("{whole}.{frac}").parse::<f64>().unwrap() * 1e6
}

#[test]
fn the_sample_has_nine_bands_inside_their_channels() {
    let f = SkimFile::parse(SAMPLE).unwrap();
    assert_eq!(f.bands.len(), 9);
    for b in &f.bands {
        let (lo, hi) = b.owned_hz.unwrap();
        // the usable part of the channel: 85 % of the rate
        let half = 0.425 * f64::from(b.sample_rate);
        assert!(
            lo >= b.center_hz - half - 1e-6 && hi <= b.center_hz + half + 1e-6,
            "{}",
            b.name
        );
        assert!(b.device.as_deref().unwrap().starts_with("helper:"));
    }
}

#[test]
fn centres_and_rates_are_those_of_the_radiod_configuration() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/recorder/radiod@cwrec.conf");
    // the recorder's files are not part of every copy of the repository
    let Ok(conf) = std::fs::read_to_string(path) else {
        eprintln!("SKIP: radiod@cwrec.conf is not here");
        return;
    };
    let mut channels = Vec::new();
    let mut rate = None;
    for line in conf.lines() {
        let line = line.split('#').next().unwrap().trim();
        match line.split_once('=') {
            Some((k, v)) if k.trim() == "samprate" => rate = v.trim().parse::<u32>().ok(),
            Some((k, v)) if k.trim() == "freq" => {
                channels.push((hertz(v.trim().trim_matches('"')), rate.take().unwrap()));
            }
            _ => {}
        }
    }
    let f = SkimFile::parse(SAMPLE).unwrap();
    let ours: Vec<(f64, u32)> = f
        .bands
        .iter()
        .map(|b| (b.center_hz, b.sample_rate))
        .collect();
    assert_eq!(channels.len(), 9);
    for (a, b) in ours.iter().zip(&channels) {
        assert!((a.0 - b.0).abs() < 0.5 && a.1 == b.1, "{a:?} {b:?}");
    }
}
