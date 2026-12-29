#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The job of T43.4a: the scan and the decoding in steps give what `scan_reader` and `decode_tracks` give, whatever the step
//! size and the number of threads, and hand out the events of the tracks.

use cw_engine::{ContextConfig, ContextProfile, EngineEvent, SecondOpinion, SECOND_LM_FILE};
use cw_iq::decode::{decode_tracks, mark_gaps, DecodeOptions, TracksDecoded};
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::job::{IqJob, JobOptions, JobStep};
use cw_iq::progress::no_progress;
use cw_iq::scan::{scan_reader, track_line, TrackLine};
use cw_iq::stats::file_stats;
use cw_iq::trackdec::{load_model, TrackContext, DEFAULT_MODEL_DIR};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn station(offset: f64, text: &str, start_s: f64) -> IqStation {
    IqStation {
        text: text.into(),
        wpm: 22.0,
        offset_hz: offset,
        snr_db: 25.0,
        start_s,
        repeat_gap_s: Some(1.5),
        carrier: false,
    }
}

/// Three stations in 30 s at 96 kHz, 16-bit, with a hole of 0.3 s of exact zeros in the middle.
fn write_scene(dir: &Path) -> PathBuf {
    let stations = vec![
        station(-20_000.0, "CQ CQ CQ DE DL1ABC DL1ABC K", 1.0),
        station(5_000.0, "CQ CQ CQ DE SP5XYZ SP5XYZ K", 2.0),
        station(31_000.0, "CQ CQ DE OK1ABC OK1ABC K", 4.0),
    ];
    write(dir, stations)
}

fn write(dir: &Path, stations: Vec<IqStation>) -> PathBuf {
    let sc = IqScene {
        seed: 7,
        sample_rate: 96_000,
        duration_s: 30.0,
        noise_dbfs: -50.0,
        stations,
    };
    let mut frames = render_iq(&sc);
    let (a, b) = (15 * 96_000, 15 * 96_000 + 28_800);
    for f in &mut frames[a..b] {
        *f = (0.0, 0.0);
    }
    let p = dir.join("job.wav");
    let spec = IqHeader {
        sample_rate: sc.sample_rate,
        format: SampleFormat::S16,
        center_hz: Some(7_048_000.0),
        start_unix: Some(1_795_824_000.0),
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&frames).unwrap();
    w.finish().unwrap();
    p
}

/// What `iq scan` then `iq decode` give: the reference of the job.
fn reference(
    p: &Path,
    jobs: usize,
    context: Option<Arc<TrackContext>>,
) -> (Vec<TrackLine>, TracksDecoded) {
    let mut reader = IqReader::open(p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let scan = scan_reader(&mut reader, &mut no_progress).unwrap();
    let meta = reader.meta().clone();
    let tracks: Vec<TrackLine> = scan
        .tracks
        .iter()
        .map(|t| track_line(t, &meta, &stats.gaps))
        .collect();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let opts = DecodeOptions {
        jobs,
        context,
        ..DecodeOptions::default()
    };
    let mut out = decode_tracks(&mut reader, &tracks, &model, &opts, &mut no_progress).unwrap();
    mark_gaps(&mut out.tx, &stats.gaps, meta.sample_rate);
    (tracks, out)
}

fn run_job(p: &Path, opts: JobOptions, step: u64) -> (IqJob<std::fs::File>, usize) {
    let mut reader = IqReader::open(p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut job = IqJob::new(reader, stats, model, opts).unwrap();
    let mut steps = 0;
    loop {
        steps += 1;
        match job.step(step).unwrap() {
            JobStep::Done => break,
            JobStep::More(_) => {}
        }
    }
    (job, steps)
}

#[test]
fn the_job_gives_the_tracks_and_the_transmissions_of_scan_and_decode() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let (ref_tracks, ref_tx) = reference(&p, 1, None);
    assert_eq!(ref_tracks.len(), 3, "{ref_tracks:?}");
    assert!(ref_tx.tx.iter().any(|t| t.gaps > 0), "the hole is marked");
    for (jobs, keep, step) in [(1, false, 1 << 20), (1, true, 1), (4, true, 1 << 18)] {
        let opts = JobOptions {
            jobs,
            keep_events: keep,

            ..JobOptions::default()
        };
        let (job, steps) = run_job(&p, opts, step);
        assert!(steps > 1, "the job goes in steps");
        assert_eq!(job.tracks().unwrap(), ref_tracks.as_slice());
        let out = job.finish();
        assert_eq!(out, ref_tx, "jobs {jobs}, keep {keep}, step {step}");
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_events_of_the_tracks_say_what_the_transmissions_say() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-ev-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let opts = JobOptions {
        jobs: 1,
        keep_events: true,

        ..JobOptions::default()
    };
    let mut reader = IqReader::open(&p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut job = IqJob::new(reader, stats, model, opts).unwrap();
    assert!(job.tracks().is_none());
    let mut events = Vec::new();
    let mut frontier = 0.0;
    loop {
        let done = job.step(1 << 18).unwrap() == JobStep::Done;
        events.extend(job.take_events());
        let f = job.decode_frontier_s();
        assert!(f >= frontier, "the frontier only grows: {f} < {frontier}");
        frontier = f;
        if done {
            break;
        }
    }
    assert!(frontier > 25.0, "{frontier}");
    let out = job.finish();
    assert_eq!(out.decoded, 3);
    for t in &out.tx {
        let chars: Vec<(f64, String)> = events
            .iter()
            .filter(|e| e.track == t.track)
            .filter_map(|e| match &e.event {
                EngineEvent::Char { channel, ch } => {
                    assert_eq!(*channel, t.track, "the channel is the track");
                    Some((
                        ch.time_s,
                        cw_core::token::token_str(ch.token)
                            .unwrap_or("?")
                            .to_string(),
                    ))
                }
                _ => None,
            })
            .filter(|(time, _)| *time >= t.t_start && *time <= t.t_end)
            .collect();
        let raw: Vec<String> = t.chars.iter().map(|c| c.c.clone()).collect();
        let got: Vec<String> = chars.iter().map(|(_, c)| c.clone()).collect();
        assert_eq!(
            got, raw,
            "the characters of the events are the ones of the transmission"
        );
        for (time, _) in &chars {
            assert!(*time >= 0.0 && *time <= 31.0, "file time: {time}");
        }
    }
    // each decoded track opened one channel, in file time (the window of a track starts 5 s before its first hit)
    let opened: Vec<u32> = events
        .iter()
        .filter_map(|e| match &e.event {
            EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
            _ => None,
        })
        .collect();
    assert_eq!(opened.len(), 3, "{opened:?}");
    assert!(events.iter().all(|e| e.time_s.is_finite()));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_band_and_a_stretch_select_the_tracks_that_are_decoded() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-sel-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let (ref_tracks, _) = reference(&p, 1, None);
    let opts = JobOptions {
        jobs: 1,
        band_hz: Some((0.0, 40_000.0)),
        ..JobOptions::default()
    };
    let (job, _) = run_job(&p, opts, 1 << 20);
    // the scan is of the whole band, the decoding of the sub-band
    assert_eq!(job.tracks().unwrap().len(), ref_tracks.len());
    let picked: Vec<f64> = job.decoding_tracks().iter().map(|t| t.bb_hz).collect();
    assert_eq!(picked.len(), 2, "{picked:?}");
    assert!(picked.iter().all(|&f| (0.0..=40_000.0).contains(&f)));
    let out = job.finish();
    assert_eq!(out.decoded, 2);
    assert!(out.tx.iter().all(|t| t.bb_hz >= 0.0));
    std::fs::remove_dir_all(&d).ok();
}

/// T43.7: the sub-band of the window gives the transmissions that `iq decode` over the whole band gives for the tracks of that band (the
/// tracks are decoded one by one, so the others do not change them): the same text, times and levels.
#[test]
fn a_band_gives_the_transmissions_of_the_whole_decoding_that_lie_in_it() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-band-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let (_, ref_tx) = reference(&p, 1, None);
    for band in [(0.0, 40_000.0), (-30_000.0, 10_000.0), (25_000.0, 45_000.0)] {
        let opts = JobOptions {
            jobs: 1,
            band_hz: Some(band),
            ..JobOptions::default()
        };
        let (job, _) = run_job(&p, opts, 1 << 20);
        let out = job.finish();
        let want: Vec<_> = ref_tx
            .tx
            .iter()
            .filter(|t| t.bb_hz >= band.0 && t.bb_hz <= band.1)
            .cloned()
            .collect();
        assert!(!want.is_empty(), "{band:?}");
        assert_eq!(out.tx, want, "band {band:?}");
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_job_that_is_stopped_early_still_finishes() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-stop-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut job = IqJob::new(reader, stats, model, JobOptions::default()).unwrap();
    // two steps of a scan: no tracks yet, nothing to give
    assert!(matches!(job.step(1).unwrap(), JobStep::More(_)));
    assert!(job.tracks().is_none());
    assert!(job.decoding_tracks().is_empty());
    let out = job.finish();
    assert!(out.tx.is_empty());
    assert_eq!(out.decoded, 0);
    std::fs::remove_dir_all(&d).ok();
}

fn context(memory: bool) -> Arc<TrackContext> {
    Arc::new(TrackContext::load(context_config(memory)).unwrap())
}

fn context_config(memory: bool) -> ContextConfig {
    ContextConfig {
        lm_path: root().join("models/lm-v1.json"),
        scp_path: Some(root().join("databases/MASTER.SCP")),
        active_path: None,
        cty_path: None,
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::General,
        length_bonus: 0.0,
        beam: cw_engine::DEFAULT_BEAM,
        n_best: cw_engine::DEFAULT_N_BEST,
        lm_mode: false,
        memory,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: None,
    }
}

#[test]
fn the_job_with_the_context_and_with_the_memory_gives_what_decode_gives() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-ctx-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    for memory in [false, true] {
        let ctx = context(memory);
        let (_, ref_tx) = reference(&p, 1, Some(ctx.clone()));
        let opts = JobOptions {
            jobs: 2,
            context: Some(ctx),
            keep_events: true,

            ..JobOptions::default()
        };
        let (mut job, _) = run_job(&p, opts, 1 << 18);
        let events = job.take_events();
        assert!(!events.is_empty(), "memory {memory}");
        let out = job.finish();
        assert_eq!(out, ref_tx, "memory {memory}");
    }
    std::fs::remove_dir_all(&d).ok();
}

/// The tracks of a file know what the others have heard, and still the number of threads does not matter.
#[test]
fn the_second_opinion_about_the_tracks_of_a_file_does_not_depend_on_the_threads() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-second-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut stations = vec![station(-20_000.0, "TEST SP5XYZ SP5XYZ", 1.0)];
    for (i, text) in ["SP5XYZ 5NN 15", "DL1ABC 5NN 14", "OK1ABC 5NN 15"]
        .into_iter()
        .enumerate()
    {
        stations.push(IqStation {
            snr_db: -10.5,
            ..station(5_000.0 + 9_000.0 * i as f64, text, 4.0 + i as f64)
        });
    }
    let p = write(&d, stations);
    let second = Some(SecondOpinion {
        lm_path: root().join("models").join(SECOND_LM_FILE),
        at_once: 0,
        talk: false,
        in_parts: false,
        later_sound: false,
        one_station: false,
        foreign: None,
    });
    let ctx = ContextConfig {
        second,
        ..context_config(false)
    };
    let ctx = Arc::new(TrackContext::load(ctx).unwrap());
    let [one, four] = [1, 4].map(|jobs| {
        let opts = JobOptions {
            jobs,
            context: Some(ctx.clone()),
            keep_events: true,

            ..JobOptions::default()
        };
        let (mut job, _) = run_job(&p, opts, 1 << 18);
        let of = |e: &EngineEvent| matches!(e, EngineEvent::Revision { second: true, .. });
        let again = job.take_events().iter().filter(|e| of(&e.event)).count();
        (again, job.finish())
    });
    assert!(one.0 >= 3, "{} transmissions read a second time", one.0);
    assert_eq!(one, four);
    std::fs::remove_dir_all(&d).ok();
}

/// What a stopped run says it decoded: the tracks that end at or before the time the events were final.
#[test]
fn the_tracks_a_stopped_run_has_been_through_are_those_that_end_before_the_frontier() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-job-done-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let (tracks, _) = reference(&p, 1, None);
    assert_eq!(tracks.len(), 3);
    assert_eq!(cw_iq::job::tracks_done(&tracks, 0.0), 0);
    assert_eq!(cw_iq::job::tracks_done(&tracks, 1e9), 3);
    let mid = tracks
        .iter()
        .map(|t| t.t_last)
        .fold(f64::INFINITY, f64::min);
    assert!(cw_iq::job::tracks_done(&tracks, mid) >= 1);
    std::fs::remove_dir_all(&d).ok();
}
