#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.6: mode "Band" (`cw_iq::live`) against the file path, on synthetic scenes.

use cw_engine::EngineEvent;
use cw_iq::decode::{decode_tracks, mark_gaps, DecodeOptions, TxLine};
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::live::{CloseReason, LiveBand, LiveConfig, LiveEvent};
use cw_iq::progress::no_progress;
use cw_iq::scan::{scan_reader, track_line};
use cw_iq::stats::file_stats;
use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
use cw_sim::iq::{preset_scene, render_iq, IqPreset, IqScene, IqStation, PresetParams};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn station(offset: f64, text: &str, start_s: f64, snr: f64) -> IqStation {
    IqStation {
        text: text.into(),
        wpm: 22.0,
        offset_hz: offset,
        snr_db: snr,
        start_s,
        repeat_gap_s: Some(1.5),
        carrier: false,
    }
}

fn three() -> IqScene {
    IqScene {
        seed: 7,
        sample_rate: 96_000,
        duration_s: 30.0,
        noise_dbfs: -50.0,
        stations: vec![
            station(-20_000.0, "CQ CQ CQ DE DL1ABC DL1ABC K", 1.0, 25.0),
            station(5_000.0, "CQ CQ CQ DE SP5XYZ SP5XYZ K", 2.0, 25.0),
            station(31_000.0, "CQ CQ DE OK1ABC OK1ABC K", 4.0, 25.0),
        ],
    }
}

/// Writes the scene as a 32-bit float file and returns the frames as the file path reads them.
fn write_file(sc: &IqScene, name: &str) -> (PathBuf, Vec<(f32, f32)>) {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-live-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let frames = render_iq(sc);
    let p = d.join("scene.wav");
    let spec = IqHeader {
        sample_rate: sc.sample_rate,
        format: SampleFormat::F32,
        center_hz: Some(7_048_000.0),
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&frames).unwrap();
    w.finish().unwrap();
    (p, frames)
}

fn offline(p: &std::path::Path) -> (usize, Vec<TxLine>) {
    let mut reader = IqReader::open(p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let scan = scan_reader(&mut reader, &mut no_progress).unwrap();
    let meta = reader.meta().clone();
    let tracks: Vec<_> = scan
        .tracks
        .iter()
        .map(|t| track_line(t, &meta, &stats.gaps))
        .collect();
    let found = tracks
        .iter()
        .filter(|t| t.hits >= cw_iq::decode::MIN_HITS)
        .count();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut out = decode_tracks(
        &mut reader,
        &tracks,
        &model,
        &DecodeOptions::default(),
        &mut no_progress,
    )
    .unwrap();
    mark_gaps(&mut out.tx, &stats.gaps, meta.sample_rate);
    (found, out.tx)
}

fn live(
    frames: &[(f32, f32)],
    rate: u32,
    block: usize,
    max_tracks: usize,
) -> (u64, Vec<LiveEvent>) {
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut cfg = LiveConfig::new(rate, Some(7_048_000.0));
    cfg.max_tracks = max_tracks;
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut out = Vec::new();
    for b in frames.chunks(block) {
        band.push(b, &mut out).unwrap();
    }
    band.finish(&mut out).unwrap();
    (band.found_tracks(), out)
}

fn tx_of(ev: &[LiveEvent]) -> Vec<TxLine> {
    ev.iter()
        .filter_map(|e| match e {
            LiveEvent::Closed { tx, .. } => Some(tx.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Fraction of the offline transmissions that have a live one at the same frequency (+-30 Hz), overlapping in time, with the same text.
fn matched(off: &[TxLine], on: &[TxLine]) -> (usize, usize) {
    let hit = off
        .iter()
        .filter(|a| {
            on.iter().any(|b| {
                (a.bb_hz - b.bb_hz).abs() <= 30.0
                    && b.t_start < a.t_end
                    && a.t_start < b.t_end
                    && a.text == b.text
            })
        })
        .count();
    (hit, off.len())
}

#[test]
fn a_live_band_gives_the_transmissions_of_the_file_path_on_three_stations() {
    let sc = three();
    let (p, frames) = write_file(&sc, "three");
    let (found_off, off) = offline(&p);
    let (found_on, ev) = live(&frames, 96_000, 4096, 32);
    let on = tx_of(&ev);
    assert!(off.len() >= 6, "{}", off.len());
    let (hit, n) = matched(&off, &on);
    let brief = |v: &[TxLine]| {
        v.iter()
            .map(|t| format!("{:.2}-{:.2} {:.0} {}", t.t_start, t.t_end, t.bb_hz, t.text))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(hit, n, "offline\n{}\nlive\n{}", brief(&off), brief(&on));
    assert_eq!(found_on as usize, found_off);
    assert!(ev.iter().any(|e| matches!(e, LiveEvent::Opened { .. })));
    assert!(ev.iter().any(|e| matches!(e, LiveEvent::Engine(_))));
    assert!(ev
        .iter()
        .all(|e| !matches!(e, LiveEvent::Closed { reason, .. } if *reason == CloseReason::Shed)));
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

fn per_track(ev: &[LiveEvent]) -> BTreeMap<u32, Vec<String>> {
    let mut m: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for e in ev {
        let t = match e {
            LiveEvent::Opened { track, .. }
            | LiveEvent::Closed { track, .. }
            | LiveEvent::Skipped { track, .. } => *track,
            LiveEvent::Engine(t) => t.track,
            _ => 0,
        };
        m.entry(t).or_default().push(format!("{e:?}"));
    }
    m
}

#[test]
fn the_events_of_every_track_do_not_depend_on_how_the_input_is_cut() {
    let mut sc = three();
    sc.duration_s = 20.0;
    let (p, frames) = write_file(&sc, "cuts");
    let (_, a) = live(&frames, 96_000, 65_536, 32);
    let want = per_track(&a);
    assert!(want.len() >= 3);
    for block in [997usize, 4096] {
        let (_, b) = live(&frames, 96_000, block, 32);
        let got = per_track(&b);
        assert_eq!(
            got.keys().collect::<Vec<_>>(),
            want.keys().collect::<Vec<_>>(),
            "block {block}"
        );
        for (t, w) in &want {
            let g = &got[t];
            if let Some(i) = (0..w.len().min(g.len())).find(|&i| w[i] != g[i]) {
                panic!(
                    "block {block} track {t}: event {i} of {}/{}:\n{}\n{}",
                    w.len(),
                    g.len(),
                    &w[i][..w[i].len().min(400)],
                    &g[i][..g[i].len().min(400)]
                );
            }
            assert_eq!(
                w.len(),
                g.len(),
                "block {block} track {t}: number of events"
            );
        }
    }
    std::fs::remove_dir_all(p.parent().unwrap()).ok();
}

#[test]
fn at_most_the_limit_of_tracks_is_decoded_and_the_strong_ones_stay() {
    let stations: Vec<IqStation> = (0..8)
        .map(|k| IqStation {
            snr_db: if k < 4 { 24.0 } else { 12.0 },
            ..station(
                -35_000.0 + k as f64 * 8_000.0,
                "CQ TEST DL1ABC DL1ABC",
                0.5 + 0.3 * k as f64,
                0.0,
            )
        })
        .collect();
    let sc = IqScene {
        seed: 3,
        sample_rate: 96_000,
        duration_s: 24.0,
        noise_dbfs: -50.0,
        stations,
    };
    let frames = render_iq(&sc);
    let (_, ev) = live(&frames, 96_000, 8192, 4);
    let (mut open, mut peak) = (0i32, 0i32);
    for e in &ev {
        match e {
            LiveEvent::Opened { .. } => open += 1,
            LiveEvent::Closed { .. } => open -= 1,
            _ => {}
        }
        peak = peak.max(open);
    }
    assert!(peak <= 4, "{peak}");
    assert!(
        ev.iter().any(|e| matches!(e, LiveEvent::Skipped { .. })),
        "the weak ones were not opened"
    );
    let opened: Vec<f64> = ev
        .iter()
        .filter_map(|e| match e {
            LiveEvent::Opened { snr_db, .. } => Some(*snr_db),
            _ => None,
        })
        .collect();
    assert!(opened.iter().filter(|&&s| s > 18.0).count() >= 4);
}

#[test]
fn a_gap_and_a_retune_end_the_tracks_and_the_band_goes_on() {
    let mut sc = three();
    sc.duration_s = 24.0;
    let frames = render_iq(&sc);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut band = LiveBand::new(LiveConfig::new(96_000, Some(7_048_000.0)), model).unwrap();
    let mut out = Vec::new();
    let cut = 12 * 96_000;
    for b in frames[..cut].chunks(8192) {
        band.push(b, &mut out).unwrap();
    }
    let open_before = band.active_tracks();
    assert!(open_before >= 2, "{open_before}");
    band.gap(Some(4800), &mut out).unwrap();
    assert_eq!(band.active_tracks(), 0);
    assert!(out.iter().any(|e| matches!(
        e,
        LiveEvent::Closed {
            reason: CloseReason::Gap,
            ..
        }
    )));
    assert!(out.iter().any(|e| matches!(
        e,
        LiveEvent::Gap {
            lost: Some(4800),
            ..
        }
    )));
    for b in frames[cut..cut + 6 * 96_000].chunks(8192) {
        band.push(b, &mut out).unwrap();
    }
    // T44.43: a word that was open at the gap is cut at its end, and the first one of a new track that begins in the middle of a transmission has no beginning
    let cuts = |start: bool| {
        let cut = |e: &&LiveEvent| matches!(e, LiveEvent::Engine(t) if matches!(t.event, EngineEvent::WordCut { start: s, .. } if s == start));
        out.iter().filter(cut).count()
    };
    assert!(cuts(false) >= 1 && cuts(true) >= 1);
    band.retune(7_050_000.0, &mut out).unwrap();
    assert!(out.iter().any(|e| matches!(
        e,
        LiveEvent::Closed {
            reason: CloseReason::Retune,
            ..
        }
    )));
    for b in frames[cut + 6 * 96_000..].chunks(8192) {
        band.push(b, &mut out).unwrap();
    }
    band.finish(&mut out).unwrap();
    // tracks after the restart got new numbers
    let ids: Vec<u32> = out
        .iter()
        .filter_map(|e| {
            if let LiveEvent::Opened { track, .. } = e {
                Some(*track)
            } else {
                None
            }
        })
        .collect();
    let mut u = ids.clone();
    u.sort_unstable();
    u.dedup();
    assert_eq!(u.len(), ids.len(), "{ids:?}");
    assert!(
        (band.time_s() - (24.0 + 0.05)).abs() < 1e-6,
        "{}",
        band.time_s()
    );
}

/// R1 measurement: `cargo test -p cw-iq --release --test live r1 -- --ignored --nocapture`.
#[test]
#[ignore]
fn r1() {
    for (name, spacing, seed) in [
        ("A (spacing 400 Hz)", 400.0, 1u64),
        ("B (dense, spacing 150 Hz)", 150.0, 2),
    ] {
        let sc = preset_scene(&PresetParams {
            preset: IqPreset::Crowd,
            stations: 60,
            min_spacing_hz: spacing,
            sample_rate: 96_000,
            duration_s: 60.0,
            noise_dbfs: -40.0,
            seed,
        });
        let (p, frames) = write_file(&sc, &format!("r1{seed}"));
        let (found_off, off) = offline(&p);
        let (found_on, ev) = live(&frames, 96_000, 4096, 64);
        let on = tx_of(&ev);
        let (hit, n) = matched(&off, &on);
        println!(
            "R1 {name}: transmissions matched {hit} / {n} = {:.2} %, live-only {}; tracks found offline {found_off}, live {found_on} ({:+.2} pp of offline)",
            100.0 * hit as f64 / n as f64,
            on.len().saturating_sub(hit),
            100.0 * (found_on as f64 - found_off as f64) / found_off as f64
        );
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }
}

#[test]
fn a_long_track_is_decoded_in_segments_that_continue_each_other() {
    let sc = IqScene {
        seed: 5,
        sample_rate: 96_000,
        duration_s: 40.0,
        noise_dbfs: -50.0,
        stations: vec![station(12_000.0, "CQ TEST DL1ABC DL1ABC", 0.5, 25.0)],
    };
    let frames = render_iq(&sc);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let run = |segment_s: f64| {
        let mut cfg = LiveConfig::new(96_000, Some(7_048_000.0));
        cfg.segment_s = segment_s;
        let mut band = LiveBand::new(cfg, model.clone()).unwrap();
        let mut out = Vec::new();
        for b in frames.chunks(8192) {
            band.push(b, &mut out).unwrap();
        }
        band.finish(&mut out).unwrap();
        out
    };
    let cut = run(12.0);
    let segs = cut
        .iter()
        .filter(|e| {
            matches!(
                e,
                LiveEvent::Closed {
                    reason: CloseReason::Segment,
                    ..
                }
            )
        })
        .count();
    assert!(segs >= 2, "{segs}");
    let tracks: std::collections::BTreeSet<u32> = tx_of(&cut).iter().map(|t| t.track).collect();
    assert_eq!(tracks.len(), 1, "one track number across the segments");
    // the same stretch of text is read as without the cuts, up to a transmission damaged at each join
    let whole = tx_of(&run(1000.0))
        .iter()
        .map(|t| t.text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    let parts = tx_of(&cut)
        .iter()
        .map(|t| t.text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    let calls = |s: &str| s.matches("DL1ABC").count();
    assert!(calls(&parts) + segs >= calls(&whole), "{parts} / {whole}");
    // and the cut does not depend on the cut of the input
    let mut cfg = LiveConfig::new(96_000, Some(7_048_000.0));
    cfg.segment_s = 12.0;
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut other = Vec::new();
    for b in frames.chunks(997) {
        band.push(b, &mut other).unwrap();
    }
    band.finish(&mut other).unwrap();
    assert_eq!(per_track(&other), per_track(&cut));
}
