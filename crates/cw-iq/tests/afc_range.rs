#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T70.6: the lower gate of the detector and the limit of the AFC of a track, with neighbours and with tones that move.

use cw_engine::{ContextConfig, ContextProfile, SecondOpinion, SECOND_LM_FILE};
use cw_iq::decode::{decode_tracks, DecodeOptions, TxLine};
use cw_iq::detect::INSTANT_GATE_DB;
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::live::{LiveBand, LiveConfig, LiveEvent};
use cw_iq::progress::no_progress;
use cw_iq::scan::{scan_reader, scan_reader_gate, track_line};
use cw_iq::stats::file_stats;
use cw_iq::trackdec::{load_model, AfcRange, TrackContext, DEFAULT_MODEL_DIR};
use cw_lang::{CallBook, NgramModel};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const RATE: u32 = 32_000;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn station(offset_hz: f64, text: &str, snr_db: f64, start_s: f64) -> IqStation {
    IqStation {
        text: text.into(),
        wpm: 25.0,
        offset_hz,
        snr_db,
        start_s,
        repeat_gap_s: Some(2.5),
        carrier: false,
    }
}

/// The scene; the stations of `moving` are at `offset_hz + by(t)`.
fn frames(
    seed: u64,
    duration_s: f64,
    still: Vec<IqStation>,
    moving: Vec<IqStation>,
    by: &dyn Fn(f64) -> f64,
) -> Vec<(f32, f32)> {
    let scene = |stations, noise_dbfs| IqScene {
        seed,
        sample_rate: RATE,
        duration_s,
        noise_dbfs,
        stations,
    };
    let mut out = render_iq(&scene(still, -50.0));
    // the same scene with noise and without the stations, taken away: what is left are the stations alone
    let noise = render_iq(&scene(Vec::new(), -50.0));
    let with = render_iq(&scene(moving, -50.0));
    let mut phase = 0.0f64;
    for (n, o) in out.iter_mut().enumerate() {
        phase += std::f64::consts::TAU * by(n as f64 / f64::from(RATE)) / f64::from(RATE);
        let (s, c) = phase.sin_cos();
        let i = f64::from(with[n].0 - noise[n].0);
        let q = f64::from(with[n].1 - noise[n].1);
        o.0 += (i * c - q * s) as f32;
        o.1 += (i * s + q * c) as f32;
    }
    out
}

fn reader_of(frames: &[(f32, f32)], name: &str) -> (PathBuf, IqReader) {
    let d = std::env::temp_dir().join(format!("cw-iq-afc-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("scene.wav");
    let spec = IqHeader {
        sample_rate: RATE,
        format: SampleFormat::F32,
        center_hz: Some(7_030_000.0),
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(frames).unwrap();
    w.finish().unwrap();
    (d, IqReader::open(&p).unwrap())
}

/// The texts by the frequency of their track, and the tracks, for each limit of the AFC.
fn texts(frames: &[(f32, f32)], name: &str, ranges: &[Option<f64>]) -> Vec<Vec<(f64, String)>> {
    let (d, mut r) = reader_of(frames, name);
    let stats = file_stats(&mut r).unwrap();
    let meta = r.meta().clone();
    let scan = scan_reader(&mut r, &mut no_progress).unwrap();
    let tracks: Vec<_> = scan
        .tracks
        .iter()
        .map(|t| track_line(t, &meta, &stats.gaps))
        .collect();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let out = ranges
        .iter()
        .map(|&range| {
            let o = DecodeOptions {
                jobs: 2,
                afc: AfcRange(range),
                ..DecodeOptions::default()
            };
            decode_tracks(&mut r, &tracks, &model, &o, &mut no_progress)
                .unwrap()
                .tx
                .iter()
                .map(|t| (t.bb_hz, t.text.clone()))
                .collect()
        })
        .collect();
    std::fs::remove_dir_all(d).ok();
    out
}

/// How often `call` was read within 60 Hz of `hz`.
fn count(tx: &[(f64, String)], call: &str, hz: f64) -> usize {
    tx.iter()
        .filter(|(f, _)| (f - hz).abs() < 60.0)
        .map(|(_, t)| t.split_whitespace().filter(|w| *w == call).count())
        .sum()
}

/// A weaker station 45 Hz beside a strong one: without the limit its decoder goes over to the strong one.
#[test]
fn a_decoder_beside_a_strong_station_stays_with_its_own() {
    let f = frames(
        1,
        40.0,
        vec![
            station(3000.0, "CQ TEST DL1ABC DL1ABC", 20.0, 0.5),
            station(3045.0, "SP5XYZ SP5XYZ 599 15", 2.0, 0.5),
        ],
        Vec::new(),
        &|_| 0.0,
    );
    let t = texts(&f, "beside", &[None, Some(8.0)]);
    // the transmissions of the weak track in which its own station, or the strong one, is heard
    let heard = |tx: &[(f64, String)], what: &str| {
        tx.iter()
            .filter(|(f, s)| (f - 3045.0).abs() < 10.0 && s.contains(what))
            .count()
    };
    let (free, held) = (heard(&t[0], "5XYZ"), heard(&t[1], "5XYZ"));
    assert!(held >= 3 && free <= 1, "{free} {held}: {t:?}");
    assert!(heard(&t[0], "DL1ABC") >= 2, "{t:?}");
    assert_eq!(heard(&t[1], "DL1ABC"), 0, "{t:?}");
}

/// The gate of a scan is 11 dB; a higher one finds fewer tracks.
#[test]
fn the_gate_of_the_scan_can_be_set() {
    let calls = |k: u32| {
        station(
            -10_000.0 + 1000.0 * f64::from(k),
            "OK1ABC OK1ABC",
            -12.0,
            1.0,
        )
    };
    let f = frames(2, 40.0, (0..20).map(calls).collect(), Vec::new(), &|_| 0.0);
    let (d, mut r) = reader_of(&f, "gate");
    let mut n = |db| {
        scan_reader_gate(&mut r, db, &mut no_progress)
            .unwrap()
            .tracks
    };
    let (low, twelve, high) = (n(11.0), n(12.0), n(40.0));
    let usual = scan_reader(&mut r, &mut no_progress).unwrap().tracks;
    assert_eq!(usual, low);
    let hits = |t: &[cw_iq::detect::WideTrack]| t.iter().map(|t| t.hits).sum::<u32>();
    println!("tracks {} {} {}", low.len(), twelve.len(), high.len());
    assert!(
        hits(&low) > hits(&twelve),
        "{} {}",
        hits(&low),
        hits(&twelve)
    );
    assert!(high.is_empty(), "{}", high.len());
    std::fs::remove_dir_all(d).ok();
}

/// Tones that move: a slow drift and a jump of the radio. What each limit reads is printed (the table in `docs/results/t706-*.md`);
/// the rule: the default reads the audible stations (15 and -6 dB) with a drift of 5 Hz a minute and with a jump of 30 Hz as often as before,
/// less one text at the cut.
#[test]
fn stations_that_drift_or_jump_are_still_read() {
    let ranges = [None, Some(15.0), Some(8.0)];
    let mut table = Vec::new();
    type Move = (&'static str, f64, fn(f64) -> f64);
    let moves: [Move; 6] = [
        ("still", 150.0, |_| 0.0),
        ("5 Hz a minute", 300.0, |t| 5.0 * t / 60.0),
        ("20 Hz a minute", 150.0, |t| 20.0 * t / 60.0),
        ("60 Hz a minute", 60.0, |t| t),
        (
            "a jump of 15 Hz",
            150.0,
            |t| if t < 75.0 { 0.0 } else { 15.0 },
        ),
        (
            "a jump of 30 Hz",
            150.0,
            |t| if t < 75.0 { 0.0 } else { 30.0 },
        ),
    ];
    for (k, (name, seconds, by)) in moves.into_iter().enumerate() {
        let calls = ["DL1ABC", "SP5XYZ", "OK1ABC", "F5XYZ", "LY2ABC", "S57ABC"];
        let levels = [15.0, -6.0, -12.0];
        let at = |i: usize| -9000.0 + 3500.0 * i as f64;
        let st =
            |(i, c): (usize, &&str)| station(at(i), &format!("CQ TEST {c}"), levels[i % 3], 1.0);
        let moving = calls.iter().enumerate().map(st).collect();
        let f = frames(10 + k as u64, seconds, Vec::new(), moving, &by);
        let t = texts(&f, &format!("move{k}"), &ranges);
        let read = |tx: &[(f64, String)], l: usize| -> usize {
            [l, l + 3]
                .iter()
                .map(|&i| count(tx, calls[i], at(i) + 20.0))
                .sum()
        };
        let row: Vec<[usize; 3]> = t.iter().map(|tx| [0, 1, 2].map(|l| read(tx, l))).collect();
        println!("{name}: [15, -6, -12 dB] without a limit, 15 Hz, 8 Hz: {row:?}");
        table.push(row);
    }
    for k in [0, 1, 5] {
        for l in 0..2 {
            assert!(table[k][2][l] + 1 >= table[k][0][l], "{table:?}");
        }
    }
}

/// Everything mode "Band" reports of the frames, for every track on its own: the order between tracks is not promised.
fn live_events(f: &[(f32, f32)], cfg: LiveConfig, cut: usize) -> BTreeMap<u32, Vec<LiveEvent>> {
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut ev = Vec::new();
    for block in f.chunks(cut) {
        band.push(block, &mut ev).unwrap();
    }
    band.finish(&mut ev).unwrap();
    let mut of: BTreeMap<u32, Vec<LiveEvent>> = BTreeMap::new();
    for e in ev {
        let id = match &e {
            LiveEvent::Opened { track, .. }
            | LiveEvent::Skipped { track, .. }
            | LiveEvent::Moved { track, .. }
            | LiveEvent::Closed { track, .. } => *track,
            LiveEvent::Engine(t) => t.track,
            _ => continue,
        };
        of.entry(id).or_default().push(e);
    }
    of
}

/// A station that drifts is reported at its new tones, with the radio frequency, the same however the input was cut; with the settings of
/// before T70.6 nothing is reported.
#[test]
fn the_new_tone_of_a_station_is_reported() {
    let by = |t: f64| 60.0 * t / 60.0;
    let st = vec![station(3000.0, "CQ TEST DL1ABC DL1ABC", 10.0, 1.0)];
    let f = frames(11, 150.0, Vec::new(), st, &by);
    let cfg = |afc| {
        let mut c = LiveConfig::new(RATE, Some(7_030_000.0));
        (c.segment_s, c.afc) = (50.0, afc);
        c
    };
    let a = live_events(&f, cfg(AfcRange::default()), 8192);
    let b = live_events(&f, cfg(AfcRange::default()), 100_003);
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
    let moved = |of: &BTreeMap<u32, Vec<LiveEvent>>| -> Vec<(f64, f64, Option<f64>)> {
        of.values()
            .flatten()
            .filter_map(|e| match e {
                LiveEvent::Moved {
                    at_s, bb_hz, rf_hz, ..
                } => Some((*at_s, *bb_hz, *rf_hz)),
                _ => None,
            })
            .collect()
    };
    let m = moved(&a);
    assert!(m.len() >= 4, "{m:?}");
    for (at, hz, rf) in m {
        // the median of the last 10 s is about 5 s old
        assert!((hz - 3000.0 - by(at - 5.0)).abs() < 8.0, "{at}: {hz}");
        assert_eq!(rf, Some(7_030_000.0 + hz));
    }
    assert!(moved(&live_events(&f, cfg(AfcRange(None)), 8192)).is_empty());
}

/// A track that waited for a decoder opens at the tone at which its station is then, not at the median since it was first heard.
#[test]
fn a_track_that_waited_opens_at_its_present_tone() {
    let mut cfg = LiveConfig::new(RATE, None);
    cfg.max_tracks = 1;
    // a strong station has the only decoder until it ends after 60 s
    let mut strong = station(
        -5000.0,
        "CQ TEST SP9ABC SP9ABC CQ TEST SP9ABC SP9ABC CQ TEST SP9ABC SP9ABC",
        20.0,
        0.2,
    );
    strong.repeat_gap_s = None;
    let weak = vec![station(3000.0, "CQ TEST DL1ABC DL1ABC", 5.0, 1.0)];
    let f = frames(12, 120.0, vec![strong], weak, &|t| 80.0 * t / 60.0);
    let of = live_events(&f, cfg, 8192);
    let opened: Vec<f64> = of
        .values()
        .flatten()
        .filter_map(|e| match e {
            LiveEvent::Opened { bb_hz, .. } if *bb_hz > 0.0 => Some(*bb_hz),
            _ => None,
        })
        .collect();
    println!("opened {opened:?}");
    assert_eq!(opened.len(), 1);
    // it was heard from 3000 Hz on; the strong one ended after about 40 s, and the median of all its hits would be 25 Hz or more behind
    assert!(opened[0] > 3000.0 + 40.0, "{opened:?}");
}

/// How many times mode "Band" reads the station that drifts by `by`, and the tone of each of its segments; the input cut into `cut` frames.
fn live_reads(
    f: &[(f32, f32)],
    segment_s: f64,
    range: Option<f64>,
    cut: usize,
) -> (usize, Vec<f64>) {
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut cfg = LiveConfig::new(RATE, None);
    cfg.segment_s = segment_s;
    cfg.afc = AfcRange(range);
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut ev = Vec::new();
    for block in f.chunks(cut) {
        band.push(block, &mut ev).unwrap();
    }
    band.finish(&mut ev).unwrap();
    let (mut n, mut tones) = (0, Vec::new());
    for e in &ev {
        if let LiveEvent::Closed { tx, .. } = e {
            n += tx
                .iter()
                .map(|t| t.text.matches("DL1ABC").count())
                .sum::<usize>();
            tones.extend(tx.first().map(|t| t.bb_hz));
        }
    }
    (n, tones)
}

/// Mode "Band" cuts a long track into segments. Each begins on the tone the station has then, so a station that has drifted farther
/// than the AFC may go is heard on, however the input was cut; and one long segment does not lose it either, for the limit follows it.
#[test]
fn a_segment_of_a_live_track_begins_on_the_tone_of_the_station() {
    let mut found = Vec::new();
    for (rate, snr) in [(20.0, 10.0), (40.0, 10.0), (20.0, -6.0), (40.0, -6.0)] {
        let st = vec![station(3000.0, "CQ TEST DL1ABC DL1ABC", snr, 1.0)];
        let f = frames(5, 240.0, Vec::new(), st, &|t| rate * t / 60.0);
        let cut = live_reads(&f, 40.0, Some(8.0), 8192);
        let whole = live_reads(&f, 300.0, Some(8.0), 8192);
        let free = live_reads(&f, 300.0, None, 8192);
        println!("{rate} Hz a minute, {snr} dB: segments of 40 s {cut:?}, one segment {whole:?}, without a limit {free:?}");
        assert!(cut.1.len() >= 5, "{cut:?}");
        for (k, tone) in cut.1.iter().enumerate().skip(1) {
            // the median of the last 10 s is about 5 s old
            let want = 3000.0 + rate * (40.0 * k as f64 - 5.0) / 60.0;
            assert!((tone - want).abs() < 6.0, "segment {k}: {tone}, {want}");
        }
        assert_eq!(cut, live_reads(&f, 40.0, Some(8.0), 100_003));
        found.push((cut.0, whole.0, free.0));
    }
    // 160 Hz in four minutes: one long segment lost the station until the limit followed it
    for (cut, whole, free) in &found {
        assert!(whole + 1 >= *cut && whole + 1 >= *free, "{found:?}");
    }
}

/// A context with the second opinion, as the program has it for a band; `in_parts`: with its transmissions cut into parts (`cw-lab iq decode`).
fn second(in_parts: bool) -> Arc<TrackContext> {
    let lm_path = root().join("models").join(SECOND_LM_FILE);
    let lm = NgramModel::load(&lm_path).unwrap();
    let config = ContextConfig {
        lm_path: lm_path.clone(),
        scp_path: None,
        active_path: None,
        cty_path: None,
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::General,
        length_bonus: 0.0,
        beam: cw_engine::DEFAULT_BEAM,
        n_best: cw_engine::DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: Some(SecondOpinion {
            lm_path,
            at_once: 0,
            talk: false,
            in_parts,
            later_sound: false,
            one_station: false,
            foreign: None,
        }),
    };
    let book = CallBook::from_bytes(b"SP9ABC\nDL1ABC\n");
    Arc::new(TrackContext::from_memory(config, lm, Some(book), None).unwrap())
}

/// How many times the callsign of the station is read from `f`, live or as a file, by the program of today or as before T70.6.
fn reads(
    f: &[(f32, f32)],
    name: &str,
    live: bool,
    ctx: Option<Arc<TrackContext>>,
    before: bool,
) -> usize {
    let afc = if before {
        AfcRange(None)
    } else {
        AfcRange::default()
    };
    let gate = if before { 12.0 } else { INSTANT_GATE_DB };
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let of = |tx: &[TxLine]| {
        tx.iter()
            .map(|t| t.text.matches("DL1ABC").count())
            .sum::<usize>()
    };
    if live {
        let mut cfg = LiveConfig::new(RATE, None);
        (cfg.afc, cfg.gate_db, cfg.context) = (afc, gate, ctx);
        let mut band = LiveBand::new(cfg, model).unwrap();
        let mut ev = Vec::new();
        for block in f.chunks(8192) {
            band.push(block, &mut ev).unwrap();
        }
        band.finish(&mut ev).unwrap();
        return ev
            .iter()
            .map(|e| match e {
                LiveEvent::Closed { tx, .. } => of(tx),
                _ => 0,
            })
            .sum();
    }
    let (d, mut r) = reader_of(f, name);
    let stats = file_stats(&mut r).unwrap();
    let meta = r.meta().clone();
    let scan = scan_reader_gate(&mut r, gate, &mut no_progress).unwrap();
    let tracks: Vec<_> = scan
        .tracks
        .iter()
        .map(|t| track_line(t, &meta, &stats.gaps))
        .collect();
    let o = DecodeOptions {
        jobs: 1,
        afc,
        context: ctx,
        ..DecodeOptions::default()
    };
    let n = of(
        &decode_tracks(&mut r, &tracks, &model, &o, &mut no_progress)
            .unwrap()
            .tx,
    );
    std::fs::remove_dir_all(d).ok();
    n
}

/// Threshold 2 of the repair (`docs/QUESTIONS.md`, T70.6): one station that drifts for `minutes`, in every row at least 95 % of the reads
/// of the program before T70.6. Prints the table.
fn drifting(minutes: f64, rates: &[f64], levels: &[f64], seconds: &[bool]) {
    let ctx = second(false);
    let mut rows = Vec::new();
    for &rate in rates {
        for &snr in levels {
            for live in [true, false] {
                rows.extend(seconds.iter().map(|&with| (rate, snr, live, with)));
            }
        }
    }
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::SeqCst);
                let Some(&(rate, snr, live, with)) = rows.get(k) else {
                    break;
                };
                let st = vec![station(3000.0, "CQ TEST DL1ABC DL1ABC", snr, 1.0)];
                let f = frames(7, 60.0 * minutes, Vec::new(), st, &|t| rate * t / 60.0);
                let n = [true, false].map(|b| {
                    let name = format!("drift{minutes}-{k}-{b}");
                    reads(&f, &name, live, with.then(|| ctx.clone()), b)
                });
                out.lock().unwrap().push((k, n));
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort();
    println!("| Hz/min | dB | | second opinion | before | now |");
    for &(k, [before, now]) in &out {
        let (rate, snr, live, with) = rows[k];
        println!(
            "| {rate} | {snr} | {} | {with} | {before} | {now} |",
            if live { "live" } else { "file" }
        );
    }
    assert_eq!(out.len(), rows.len());
    assert!(out
        .iter()
        .all(|(_, [before, now])| *now as f64 >= 0.95 * *before as f64));
}

/// Four minutes of the fastest drift with and without the second opinion.
#[test]
fn a_station_that_drifts_is_read_as_before() {
    drifting(4.0, &[40.0], &[10.0], &[false, true]);
}

/// A part of a transmission that began before the move is read at the tone of its last letter or of its first one: a station that never
/// stops while it drifts is read in parts as often as before T70.6.
#[test]
fn a_part_that_began_before_the_move_is_read_as_before() {
    let ctx = second(true);
    let mut st = station(3000.0, "TEST DL1ABC DL1ABC", 10.0, 1.0);
    st.repeat_gap_s = Some(0.4); // one long transmission: every move is in the middle of it
    let f = frames(9, 150.0, Vec::new(), vec![st], &|t| 40.0 * t / 60.0);
    for live in [true, false] {
        let [before, now] =
            [true, false].map(|b| reads(&f, &format!("part{live}{b}"), live, Some(ctx.clone()), b));
        println!("live {live}: before {before}, now {now}");
        assert!(
            before > 10 && now + 1 >= before,
            "live {live}: {before}, {now}"
        );
    }
}

/// The whole table: 10 minutes, the rates of the threshold (10, 20 and 40 Hz a minute) and slower ones; `cargo test --release -p cw-iq --test afc_range -- --ignored --nocapture the_whole_table`.
#[test]
#[ignore = "minutes"]
fn the_whole_table_of_stations_that_drift() {
    drifting(
        10.0,
        &[4.0, 6.0, 8.0, 10.0, 20.0, 40.0],
        &[10.0, 0.0, -6.0],
        &[false, true],
    );
}

/// Mode "Band" with more signals than places: the weak ones, which are there first, do not keep a place from the strong ones.
#[test]
fn weak_tracks_take_no_place_from_stronger_ones_when_the_limit_is_reached() {
    let mut st: Vec<IqStation> = (0..6)
        .map(|k| {
            station(
                -12_000.0 + 1500.0 * f64::from(k),
                "OK1ABC OK1ABC",
                -6.0,
                0.5,
            )
        })
        .collect();
    st.extend((0..4).map(|k| station(1000.0 + 1500.0 * f64::from(k), "CQ TEST DL1ABC", 10.0, 9.0)));
    let f = frames(3, 45.0, st, Vec::new(), &|_| 0.0);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut cfg = LiveConfig::new(RATE, None);
    cfg.max_tracks = 4;
    let mut band = LiveBand::new(cfg, model).unwrap();
    let mut open: BTreeMap<u32, f64> = BTreeMap::new();
    let mut weak_seen = 0;
    for (n, block) in f.chunks(8192).enumerate() {
        let mut ev = Vec::new();
        band.push(block, &mut ev).unwrap();
        for e in &ev {
            match e {
                LiveEvent::Opened { track, bb_hz, .. } => {
                    open.insert(*track, *bb_hz);
                }
                LiveEvent::Closed { track, .. } => {
                    open.remove(track);
                }
                _ => {}
            }
        }
        assert!(open.len() <= 4);
        weak_seen = weak_seen.max(open.values().filter(|&&f| f < 0.0).count());
        // six seconds after the strong ones began they have all the places, and they keep them
        if n as f64 * 8192.0 / f64::from(RATE) > 25.0 {
            assert_eq!(open.values().filter(|&&f| f > 0.0).count(), 4, "{open:?}");
        }
    }
    assert!(weak_seen > 0, "the weak ones had places first");
}
