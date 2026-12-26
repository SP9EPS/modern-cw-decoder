#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC1.4a: from a `SkimSet` on a synthetic scene to stations and spots, with the speed of the tracks.

use cw_iq::trackdec::load_model;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_skim::{BandConfig, Collector, CollectorBand, SkimSet, SkimSetConfig};
use std::path::Path;

#[test]
fn a_set_tells_its_time_queue_and_the_speed_of_a_track() {
    const RATE: u32 = 16_000;
    const T0: f64 = 1_800_000_000.0;
    let x = render_iq(&IqScene {
        seed: 5,
        sample_rate: RATE,
        duration_s: 20.0,
        noise_dbfs: -40.0,
        stations: vec![IqStation {
            text: "CQ SP9ABC SP9ABC".into(),
            wpm: 30.0,
            offset_hz: 1_500.0,
            snr_db: 22.0,
            start_s: 0.3,
            repeat_gap_s: Some(3.0),
            carrier: false,
        }],
    });
    let model = load_model(Path::new("../../models/cw-v1-s-v7")).unwrap();
    let mut cfg = SkimSetConfig::new(vec![BandConfig::new("40m", 7_020_000.0, RATE)]);
    cfg.max_tracks = 8;
    let mut set = SkimSet::new(cfg, model).unwrap();
    let mut col = Collector::new(
        &[CollectorBand {
            name: "40m".into(),
            ppm: 0.0,
        }],
        8,
    );
    col.clock_mut(0).unwrap().anchor(0.0, T0);
    assert_eq!((set.stream_s(0), set.queued_s(0)), (Some(0.0), Some(0.0)));
    assert_eq!((set.stream_s(1), set.queued_s(1)), (None, None));
    set.push(0, &x).unwrap();
    assert!((set.queued_s(0).unwrap() - 20.0).abs() < 1e-9);
    let (mut ev, mut speeds) = (Vec::new(), Vec::new());
    while set.step(&mut ev).unwrap() {
        speeds.extend(set.track_wpm(0, 1));
        col.events(&ev, |band, track| set.track_wpm(band, track));
        ev.clear();
        col.advance(0, set.stream_s(0).unwrap());
    }
    assert!((set.stream_s(0).unwrap() - 20.0).abs() < 0.11);
    assert!(set.track_wpm(0, 999).is_none() && set.track_wpm(1, 1).is_none());
    let last = *speeds.last().expect("a speed while the track is decoded");
    assert!((25.0..35.0).contains(&last), "{last}");
    set.finish(&mut ev).unwrap();
    col.events(&ev, |_, _| None);
    col.finish();
    let spots = col.take_spots();
    assert_eq!(spots.len(), 1, "{spots:?}");
    let s = &spots[0].1;
    assert_eq!(s.call, "SP9ABC");
    assert!(s.n_reads >= 2 && s.cq, "{s:?}");
    assert!((25.0..35.0).contains(&s.wpm.unwrap()));
    assert!((s.rf_hz - 7_021_500.0).abs() < 15.0);
    assert!(col.book().list().iter().any(|st| st.call == "SP9ABC"));
}
