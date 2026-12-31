#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC2.6: what the Chaser hears on mode "Band", on synthetic scenes.

use cw_iq::ears::BandEars;
use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use cw_lang::chase::{heard_of, judge, Free, Group, Heard, LeftOut, Station, Worth};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::reception::Spot;
use cw_sim::iq::{render_iq, tx_duration_s, IqScene, IqStation};
use std::path::PathBuf;

const CENTER_HZ: f64 = 14_040_000.0;
const RATE: u32 = 96_000;

fn new_band(max_tracks: usize) -> LiveBand {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cfg = LiveConfig::new(RATE, Some(CENTER_HZ));
    cfg.max_tracks = max_tracks;
    LiveBand::new(cfg, load_model(&root.join(DEFAULT_MODEL_DIR)).unwrap()).unwrap()
}

fn station(offset: f64, text: &str, start_s: f64, gap: f64, snr: f64) -> IqStation {
    IqStation {
        text: text.into(),
        wpm: 24.0,
        offset_hz: offset,
        snr_db: snr,
        start_s,
        repeat_gap_s: Some(gap),
        carrier: false,
    }
}

fn spot(call: &str, offset: f64) -> Spot {
    Spot {
        call: call.into(),
        freq_khz: (CENTER_HZ + offset) / 1000.0,
        t_s: 0.0,
        worth: Worth::Mult,
        by_others: true,
    }
}

/// Runs the scene and gives the stations of every half second.
fn run(scene: &IqScene, spots: &[Spot]) -> Vec<(f64, Vec<Station>)> {
    let frames = render_iq(scene);
    let mut band = new_band(32);
    let mut ears = BandEars::new(Some(CENTER_HZ));
    ears.configure(ExchangeFormat::RstZone, "SP9TEST");
    let mut out = Vec::new();
    for b in frames.chunks(RATE as usize / 2) {
        let mut ev = Vec::new();
        band.push(b, &mut ev).unwrap();
        ev.iter().for_each(|e| ears.apply(e));
        ears.observe(&band, false, spots);
        let now = band.time_s();
        out.push((now, ears.stations(now, spots, |_| true)));
    }
    out
}

#[test]
fn the_rows_have_the_frequency_of_the_radio() {
    let scene = IqScene {
        seed: 5,
        sample_rate: RATE,
        duration_s: 14.0,
        noise_dbfs: -45.0,
        stations: vec![station(
            30_000.0,
            "CQ TEST DL1ABC DL1ABC TEST",
            0.5,
            4.0,
            25.0,
        )],
    };
    let mut band = new_band(8);
    let mut ears = BandEars::new(Some(CENTER_HZ));
    ears.configure(ExchangeFormat::RstZone, "SP9TEST");
    for b in render_iq(&scene).chunks(RATE as usize / 2) {
        let mut ev = Vec::new();
        band.push(b, &mut ev).unwrap();
        ev.iter().for_each(|e| ears.apply(e));
        ears.observe(&band, false, &[]);
    }
    let rows = ears.rows(band.time_s());
    let r = rows
        .iter()
        .find(|r| r.row.call.as_ref().is_some_and(|c| c.text == "DL1ABC"))
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert!((r.freq_khz - 14_070.0).abs() < 0.03, "{}", r.freq_khz);
    assert!(BandEars::new(None).rows(1.0).is_empty());
    // the receiver was away for 60 s after the letters: they are so much older by the clock, and nothing else changed
    let now = band.time_s();
    let age = |rows: &[cw_lang::reception::HeardRow]| rows[0].row.age_s.unwrap();
    let before = age(&rows);
    ears.set_ages(cw_engine::utc::Ages::new(None, 60.0));
    let after = age(&ears.rows(now));
    assert!((after - before - 60.0).abs() < 1e-6, "{before} {after}");
}

#[test]
fn the_scene_gives_a_free_a_busy_an_unheard_and_an_unchecked_station() {
    // a station that calls CQ and answers in turn, one that only calls CQ, an empty frequency and one outside the window
    let (cq, ex) = ("CQ TEST SP5XYZ SP5XYZ", "OK1ABC 5NN 15");
    let (a, b) = (tx_duration_s(cq, 24.0), tx_duration_s(ex, 24.0));
    let (listen, reply) = (3.0, 5.0);
    let period = a + listen + b + reply;
    let scene = IqScene {
        seed: 5,
        sample_rate: RATE,
        duration_s: 75.0,
        noise_dbfs: -50.0,
        stations: vec![
            station(-20_000.0, "CQ TEST DL1ABC DL1ABC", 1.0, 3.0, 25.0),
            station(5_000.0, cq, 1.0, period - a, 25.0),
            station(5_000.0, ex, 1.0 + a + listen, period - b, 25.0),
        ],
    };
    let spots = [
        spot("DL1ABC", -20_000.0),
        spot("SP5XYZ", 5_000.0),
        spot("ZL1ZZZ", 20_000.0),
        spot("VK9AAA", 100_000.0),
    ];
    let log = run(&scene, &spots);
    let get = |v: &[Station], c: &str| v.iter().find(|s| s.call == c).cloned().unwrap();
    let (_, last) = log.last().unwrap();
    // the caller: heard and free from its second CQ on
    let settled: Vec<_> = log.iter().filter(|(t, _)| *t > 25.0).collect();
    for (t, v) in &settled {
        let x = judge(&get(v, "DL1ABC"), false).unwrap();
        assert_eq!((x.group, x.heard), (Group::HeardFree, Heard::Now), "{t}");
        assert!((x.freq_khz - 14_020.0).abs() < 0.05, "{}", x.freq_khz);
    }
    // the other one goes from free to busy and back
    let frees: Vec<Free> = settled
        .iter()
        .map(|(_, v)| judge(&get(v, "SP5XYZ"), false).unwrap().free)
        .collect();
    assert!(frees.contains(&Free::InContact), "{frees:?}");
    assert!(frees.iter().any(|f| f.is_free()), "{frees:?}");
    // after an exchange it is not called free before its next CQ
    let t_ex = 1.0 + period + a + listen + b;
    let at = log.iter().find(|(t, _)| *t > t_ex + 1.0).unwrap();
    assert_eq!(
        judge(&get(&at.1, "SP5XYZ"), false).unwrap().group,
        Group::HeardBusy
    );
    // the empty frequency and the one that is not received
    assert_eq!(judge(&get(last, "ZL1ZZZ"), false), Err(LeftOut::NotHeard));
    let far = get(last, "VK9AAA");
    assert_eq!(heard_of(&far), Heard::NotChecked);
    assert_eq!(judge(&far, false).unwrap().group, Group::Unchecked);
}

#[test]
fn a_wanted_frequency_gets_a_decoder_before_stronger_signals() {
    let mut stations: Vec<IqStation> = (0..4)
        .map(|k| {
            let f = -30_000.0 + 10_000.0 * f64::from(k);
            station(f, "CQ TEST DL1ABC DL1ABC", 0.5, 2.0, 26.0)
        })
        .collect();
    stations.push(station(25_000.0, "CQ TEST ZL1ZZZ ZL1ZZZ", 0.5, 2.0, 14.0));
    let frames = render_iq(&IqScene {
        seed: 9,
        sample_rate: RATE,
        duration_s: 20.0,
        noise_dbfs: -50.0,
        stations,
    });
    let decoded = |wanted: Vec<f64>| {
        let mut band = new_band(3);
        band.set_wanted(wanted);
        let mut ev = Vec::new();
        for b in frames.chunks(9_600) {
            band.push(b, &mut ev).unwrap();
        }
        let s = band.signals();
        assert_eq!(s.iter().filter(|s| s.decoded).count(), 3);
        assert_eq!(s.len(), 5);
        // the event keeps the measured level
        assert!(ev
            .iter()
            .all(|e| !matches!(e, LiveEvent::Opened { snr_db, .. } if *snr_db > 100.0)));
        s.iter()
            .any(|s| s.decoded && (s.bb_hz - 25_000.0).abs() < 100.0)
    };
    assert!(!decoded(Vec::new()), "the weakest has none");
    assert!(decoded(vec![25_100.0]));
}

#[test]
fn while_transmitting_and_after_a_retune_nothing_false_is_said() {
    let frames = vec![(1e-3f32, 0.0f32); RATE as usize / 2];
    let spots = [spot("ZL1ZZZ", 20_000.0)];
    let mut band = new_band(4);
    let mut ears = BandEars::new(Some(CENTER_HZ));
    let mut ev = Vec::new();
    for k in 0..130 {
        band.push(&frames, &mut ev).unwrap();
        ears.observe(&band, k < 125, &spots);
    }
    let now = band.time_s();
    let s = ears.stations(now, &spots, |_| true);
    assert!(s[0].listened_s < 3.0, "{}", s[0].listened_s);
    ev.clear();
    band.retune(7_010_000.0, &mut ev).unwrap();
    ev.iter().for_each(|e| ears.apply(e));
    let wanted = ears.wanted_bb_hz(&spots);
    assert!((wanted[0] - (14_060_000.0 - 7_010_000.0)).abs() < 1.0);
}

#[test]
fn the_own_transmission_is_no_station() {
    let scene = IqScene {
        seed: 6,
        sample_rate: RATE,
        duration_s: 16.0,
        noise_dbfs: -45.0,
        // it gives the callsign of the one that sends: one that is only called (`DL1ABC 5NN 15`) names no row
        stations: vec![station(12_000.0, "CQ TEST DL1ABC DL1ABC", 0.5, 2.0, 25.0)],
    };
    let frames = render_iq(&scene);
    let heard = |sending: bool| {
        let mut band = new_band(8);
        let mut ears = BandEars::new(Some(CENTER_HZ));
        let mut calls = Vec::new();
        for (i, b) in frames.chunks(RATE as usize / 4).enumerate() {
            let mut ev = Vec::new();
            band.push(b, &mut ev).unwrap();
            ev.iter().for_each(|e| ears.apply(e));
            // the operator sends for the first 12 seconds
            ears.observe(&band, sending && i < 48, &[]);
            if i < 52 {
                let rows = ears.rows(band.time_s());
                calls.extend(rows.into_iter().filter_map(|r| r.row.call));
            }
        }
        calls.len()
    };
    assert!(heard(false) > 0);
    assert_eq!(heard(true), 0);
}

/// T67.16: the row of a track with a second opinion has the callsign of the first reading until the final text is there, then that of the final text; what the
/// operator sent himself gives no row in either.
#[test]
fn a_row_says_what_the_second_opinion_reads() {
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;
    use cw_engine::EngineEvent;
    use cw_iq::decode::TrackEvent;
    let chars = |text: &str, t0: f64| -> Vec<DecodedChar> {
        let of = |(i, token)| DecodedChar::new(token, t0 + 0.2 * i as f64, 0.95);
        let tokens = encode(text).unwrap().into_iter();
        tokens.enumerate().map(of).collect()
    };
    let engine = |time_s: f64, event: EngineEvent| {
        LiveEvent::Engine(TrackEvent {
            track: 4,
            time_s,
            event,
        })
    };
    let last = |t: f64, chars: Vec<DecodedChar>| {
        let event = EngineEvent::FinalText {
            channel: 4,
            t,
            chars,
            calls: Vec::new(),
        };
        engine(t, event)
    };
    let row = |ears: &BandEars, now: f64| -> Vec<String> {
        let rows = ears.rows(now).into_iter();
        rows.filter_map(|r| r.row.call.map(|c| c.text)).collect()
    };
    for own in [false, true] {
        let mut ears = BandEars::new(Some(CENTER_HZ));
        ears.configure(ExchangeFormat::RstZone, "SP9TEST");
        let mut band = new_band(2);
        for _ in 0..16 {
            let half = vec![(1e-3f32, 0.0f32); RATE as usize / 2];
            band.push(&half, &mut Vec::new()).unwrap();
            ears.observe(&band, own, &[]);
        }
        ears.apply(&LiveEvent::Opened {
            track: 4,
            bb_hz: 12_000.0,
            rf_hz: None,
            t_first: 0.5,
            snr_db: 20.0,
        });
        ears.apply(&last(0.5, Vec::new()));
        for ch in chars("CQ TEST DL1ABD DL1ABD TEST ", 1.0) {
            ears.apply(&engine(ch.time_s, EngineEvent::Char { channel: 4, ch }));
        }
        let first = row(&ears, 6.5);
        ears.apply(&last(7.0, chars("CQ TEST DL1ABC DL1ABC TEST ", 1.0)));
        let both = [first, row(&ears, 7.0)].concat();
        let want: &[&str] = if own { &[] } else { &["DL1ABD", "DL1ABC"] };
        assert_eq!(both, want);
    }
}

/// T44.36: the decoders that are taken away go by the rank, so a wanted weak station keeps its own and the next weakest loses it.
#[test]
fn a_wanted_station_keeps_its_decoder_when_decoders_are_taken_away() {
    let frames = render_iq(&IqScene {
        seed: 4437,
        sample_rate: RATE,
        duration_s: 12.0,
        noise_dbfs: -50.0,
        stations: vec![
            station(-20_000.0, "CQ TEST DL1ABC DL1ABC", 0.5, 2.0, 36.0),
            station(5_000.0, "CQ TEST OK1ABC OK1ABC", 0.5, 2.0, 24.0),
            station(25_000.0, "CQ TEST ZL1ZZZ ZL1ZZZ", 0.5, 2.0, 14.0),
        ],
    });
    let left = |wanted: Vec<f64>| {
        let mut band = new_band(3);
        let mut ev = Vec::new();
        for b in frames.chunks(9_600) {
            band.push(b, &mut ev).unwrap();
        }
        assert_eq!(band.active_tracks(), 3);
        band.set_wanted(wanted);
        band.shed_to(2, &mut ev).unwrap();
        let mut left: Vec<i64> = band
            .signals()
            .iter()
            .filter(|s| s.decoded)
            .map(|s| (s.bb_hz / 1000.0).round() as i64)
            .collect();
        left.sort_unstable();
        left
    };
    assert_eq!(left(Vec::new()), [-20, 5], "by the level: the weakest goes");
    assert_eq!(left(vec![25_100.0]), [-20, 25]);
}
