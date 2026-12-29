#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The public layer of `cw-iq` end to end (T43.1a): a synthetic scene is written as an IQ file, scanned and decoded.

use cw_engine::{ContextConfig, ContextProfile};
use cw_iq::decode::{decode_tracks, DecodeOptions};
use cw_iq::error::IqError;
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::progress::{no_progress, Flow, Phase, Progress};
use cw_iq::scan::{scan_reader, usable_from_filter, TrackLine};
use cw_iq::trackdec::{load_model, model_from_bytes, TrackContext, DEFAULT_MODEL_DIR};
use cw_lang::{CallBook, NgramModel};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn station(offset: f64, text: &str) -> IqStation {
    IqStation {
        text: text.into(),
        wpm: 22.0,
        offset_hz: offset,
        snr_db: 25.0,
        start_s: 1.0,
        repeat_gap_s: Some(1.5),
        carrier: false,
    }
}

fn write_scene(dir: &Path) -> PathBuf {
    write_scene_as(dir, SampleFormat::F32, 100_000)
}

fn write_scene_as(dir: &Path, format: SampleFormat, rate: u32) -> PathBuf {
    let sc = IqScene {
        seed: 5,
        sample_rate: rate,
        duration_s: 30.0,
        noise_dbfs: -50.0,
        stations: vec![
            station(-20_000.0, "CQ CQ CQ DE DL1ABC DL1ABC K"),
            station(5_000.0, "CQ CQ CQ DE SP5XYZ SP5XYZ K"),
        ],
    };
    let p = dir.join(format!("a-{}-{rate}.wav", format.name()));
    let spec = IqHeader {
        sample_rate: sc.sample_rate,
        format,
        center_hz: Some(7_048_000.0),
        start_unix: Some(1_795_824_000.0),
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&render_iq(&sc)).unwrap();
    w.finish().unwrap();
    p
}

fn opts(jobs: usize) -> DecodeOptions {
    DecodeOptions {
        from_s: None,
        to_s: None,
        min_snr_db: None,
        jobs,
        context: None,
        nbest: false,
        keep_events: false,
        afc: Default::default(),
    }
}

#[test]
fn scan_then_decode_gives_the_calls_and_does_not_depend_on_jobs() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-layer-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let scan = scan_reader(&mut reader, &mut no_progress).unwrap();
    assert_eq!(scan.tracks.len(), 2, "{:?}", scan.tracks);
    assert!(scan.rows_used > 0);
    let tracks: Vec<TrackLine> = scan
        .tracks
        .iter()
        .map(|t| TrackLine {
            ev: "track".into(),
            id: t.id,
            t_first: t.t_first,
            t_last: t.t_last,
            bb_hz: t.bb_hz,
            bb_min_hz: t.bb_min_hz,
            bb_max_hz: t.bb_max_hz,
            rf_hz: reader.meta().center_hz.map(|c| c + t.bb_hz),
            snr_db_max: t.snr_db_max,
            snr_db_mean: t.snr_db_mean,
            hits: t.hits,
            gaps: vec![],
            moves: Vec::new(),
        })
        .collect();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let one = decode_tracks(&mut reader, &tracks, &model, &opts(1), &mut no_progress).unwrap();
    let two = decode_tracks(&mut reader, &tracks, &model, &opts(2), &mut no_progress).unwrap();
    assert_eq!(one, two);
    assert_eq!(one.decoded, 2);
    let all: String = one
        .tx
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(all.contains("DL1ABC"), "{all}");
    assert!(all.contains("SP5XYZ"), "{all}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn usable_band_follows_the_filter_attribute() {
    let mut meta = IqReader::open(&write_scene_for_meta())
        .unwrap()
        .meta()
        .clone();
    assert_eq!(usable_from_filter(&meta), None);
    meta.xattr.insert("filter".into(), "-49000,+48000".into());
    assert_eq!(usable_from_filter(&meta), Some(47_500.0));
    meta.xattr.insert("filter".into(), "-300,+300".into());
    assert_eq!(usable_from_filter(&meta), None);
    meta.xattr.insert("filter".into(), "junk".into());
    assert_eq!(usable_from_filter(&meta), None);
}

fn write_scene_for_meta() -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-meta-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("m.wav");
    let spec = IqHeader {
        sample_rate: 48_000,
        format: SampleFormat::S16,
        center_hz: None,
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&[(0.0, 0.0); 10]).unwrap();
    w.finish().unwrap();
    p
}

fn tracks_of(reader: &mut IqReader<impl std::io::Read + std::io::Seek>) -> Vec<TrackLine> {
    let scan = scan_reader(reader, &mut no_progress).unwrap();
    scan.tracks
        .iter()
        .map(|t| TrackLine {
            ev: "track".into(),
            id: t.id,
            t_first: t.t_first,
            t_last: t.t_last,
            bb_hz: t.bb_hz,
            bb_min_hz: t.bb_min_hz,
            bb_max_hz: t.bb_max_hz,
            rf_hz: reader.meta().center_hz.map(|c| c + t.bb_hz),
            snr_db_max: t.snr_db_max,
            snr_db_mean: t.snr_db_mean,
            hits: t.hits,
            gaps: vec![],
            moves: Vec::new(),
        })
        .collect()
}

fn memory_context(memory: bool, from_memory: bool) -> Arc<TrackContext> {
    let cfg = ContextConfig {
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
    };
    let c = if from_memory {
        let lm = NgramModel::load(&cfg.lm_path).unwrap();
        let book = CallBook::load(cfg.scp_path.as_ref().unwrap()).unwrap();
        TrackContext::from_memory(cfg, lm, Some(book), None).unwrap()
    } else {
        TrackContext::load(cfg).unwrap()
    };
    Arc::new(c)
}

#[test]
fn a_reader_over_memory_gives_the_same_scan_and_decoding_as_the_file() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-mem-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let bytes = std::fs::read(&p).unwrap();
    let mut from_file = IqReader::open(&p).unwrap();
    let mut from_mem = IqReader::from_reader(
        Cursor::new(bytes.clone()),
        bytes.len() as u64,
        "a.wav",
        None,
    )
    .unwrap();
    assert_eq!(from_file.meta().frames, from_mem.meta().frames);
    assert_eq!(from_file.meta().center_hz, from_mem.meta().center_hz);
    let scan_a = scan_reader(&mut from_file, &mut no_progress).unwrap();
    let scan_b = scan_reader(&mut from_mem, &mut no_progress).unwrap();
    assert_eq!(scan_a, scan_b);
    let tracks = tracks_of(&mut from_mem);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    // the model from its two files' bytes decodes the same
    let dir = root().join(DEFAULT_MODEL_DIR);
    let model2 = model_from_bytes(
        &std::fs::read_to_string(dir.join("model.json")).unwrap(),
        &std::fs::read(dir.join("model.onnx")).unwrap(),
    )
    .unwrap();
    let a = decode_tracks(&mut from_file, &tracks, &model, &opts(1), &mut no_progress).unwrap();
    let b = decode_tracks(&mut from_mem, &tracks, &model2, &opts(2), &mut no_progress).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.decoded, 2);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn progress_is_reported_in_order_and_cancel_stops_every_pass() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-prog-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let frames = reader.meta().frames;
    let mut seen: Vec<Progress> = Vec::new();
    let scan = scan_reader(&mut reader, &mut |p| {
        seen.push(p);
        Flow::Continue
    })
    .unwrap();
    assert_eq!(scan, scan_reader(&mut reader, &mut no_progress).unwrap());
    let stats: Vec<_> = seen.iter().filter(|p| p.phase == Phase::Stats).collect();
    let spec: Vec<_> = seen.iter().filter(|p| p.phase == Phase::Spectrum).collect();
    assert!(!stats.is_empty() && !spec.is_empty());
    assert!(
        seen.iter()
            .take(stats.len())
            .all(|p| p.phase == Phase::Stats),
        "stats pass first"
    );
    for list in [&stats, &spec] {
        assert!(list.windows(2).all(|w| w[0].done < w[1].done));
        assert_eq!(
            list.last().map(|p| (p.done, p.total)),
            Some((frames, frames))
        );
    }
    // cancel in each pass
    for stop_at in [Phase::Stats, Phase::Spectrum] {
        let r = scan_reader(&mut reader, &mut |p| {
            if p.phase == stop_at {
                Flow::Cancel
            } else {
                Flow::Continue
            }
        });
        assert!(matches!(r, Err(IqError::Cancelled)), "{r:?}");
    }
    // decoding: the blocks, then a cancel
    let tracks = tracks_of(&mut reader);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    for jobs in [1, 2] {
        let mut seen = Vec::new();
        decode_tracks(&mut reader, &tracks, &model, &opts(jobs), &mut |p| {
            seen.push(p);
            Flow::Continue
        })
        .unwrap();
        assert!(seen.len() > 1 && seen.iter().all(|p| p.phase == Phase::Decode));
        assert!(seen.windows(2).all(|w| w[0].done < w[1].done));
        assert!(seen.iter().all(|p| p.done <= p.total));
        let r = decode_tracks(&mut reader, &tracks, &model, &opts(jobs), &mut |_| {
            Flow::Cancel
        });
        assert!(matches!(r, Err(IqError::Cancelled)), "{r:?}");
    }
    std::fs::remove_dir_all(&d).ok();
}

/// T43.1f: with no thread the decoding reports after every track of a block, not only after the block, so the gap
/// between two reports is one track of one block (about 0.1 s in a browser) and not all the tracks of a block.
#[test]
fn decoding_without_threads_reports_after_every_track_of_a_block() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-fine-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let tracks = tracks_of(&mut reader);
    assert_eq!(tracks.len(), 2, "{tracks:?}");
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let rate = f64::from(reader.meta().sample_rate);
    let mut seen: Vec<(Progress, ())> = Vec::new();
    let out = decode_tracks(&mut reader, &tracks, &model, &opts(1), &mut |p| {
        seen.push((p, ()));
        Flow::Continue
    })
    .unwrap();
    let again = decode_tracks(&mut reader, &tracks, &model, &opts(1), &mut no_progress).unwrap();
    assert_eq!(out.tx, again.tx, "the reports do not change the result");
    // the reports are increasing and end at the total
    assert!(seen.windows(2).all(|w| w[0].0.done < w[1].0.done));
    assert!(seen.last().is_some_and(|(p, _)| p.done == p.total));
    // blocks of 2 s with both tracks active: two reports inside one block
    let block = (2.0 * rate) as u64;
    let mut per_block: BTreeMap<u64, usize> = BTreeMap::new();
    for (p, _) in &seen {
        *per_block.entry((p.done - 1) / block).or_default() += 1;
    }
    assert!(
        per_block.values().any(|&n| n >= 2),
        "no block has two reports: {per_block:?}"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn the_channel_memory_decoding_shares_one_reader_and_can_be_cancelled() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-chain-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let tracks = tracks_of(&mut reader);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let ctx = memory_context(true, false);
    let with = |jobs: usize, context: &Arc<TrackContext>| DecodeOptions {
        jobs,
        context: Some(context.clone()),
        ..opts(jobs)
    };
    let one = decode_tracks(
        &mut reader,
        &tracks,
        &model,
        &with(1, &ctx),
        &mut no_progress,
    )
    .unwrap();
    let mut seen = Vec::new();
    let two = decode_tracks(&mut reader, &tracks, &model, &with(2, &ctx), &mut |p| {
        seen.push(p);
        Flow::Continue
    })
    .unwrap();
    assert_eq!(one, two, "the memory decoding does not depend on the jobs");
    assert_eq!(one.memory.chains, 2);
    assert!(seen
        .iter()
        .all(|p| p.phase == Phase::Chains && p.total == 2));
    assert_eq!(seen.last().map(|p| p.done), Some(2));
    // a context built in memory is the context loaded from the files
    let mem_ctx = memory_context(true, true);
    let three = decode_tracks(
        &mut reader,
        &tracks,
        &model,
        &with(1, &mem_ctx),
        &mut no_progress,
    )
    .unwrap();
    assert_eq!(one, three);
    for jobs in [1, 2] {
        let r = decode_tracks(&mut reader, &tracks, &model, &with(jobs, &ctx), &mut |_| {
            Flow::Cancel
        });
        assert!(matches!(r, Err(IqError::Cancelled)), "{r:?}");
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn cancel_inside_one_long_chain_with_one_job_stops_between_blocks() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-midchain-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let tracks = tracks_of(&mut reader);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let ctx = memory_context(true, false);
    let with = |jobs: usize| DecodeOptions {
        jobs,
        context: Some(ctx.clone()),
        ..opts(jobs)
    };
    let mut all = Vec::new();
    decode_tracks(&mut reader, &tracks, &model, &with(1), &mut |p| {
        all.push(p);
        Flow::Continue
    })
    .unwrap();
    let chains = all.last().map_or(0, |p| p.total);
    assert!(
        all.len() as u64 > chains + 1,
        "the callback is called after blocks, not only after chains: {} calls, {chains} chains",
        all.len()
    );
    // cancel on the second call: that is inside the first chain, before any chain is finished
    let mut seen = Vec::new();
    let r = decode_tracks(&mut reader, &tracks, &model, &with(1), &mut |p| {
        seen.push(p);
        if seen.len() == 2 {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    });
    assert!(matches!(r, Err(IqError::Cancelled)), "{r:?}");
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|p| p.done == 0), "{seen:?}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn cancel_with_two_jobs_is_seen_while_no_chain_has_finished() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-midchain2-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let mut reader = IqReader::open(&p).unwrap();
    let tracks = tracks_of(&mut reader);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let ctx = memory_context(true, false);
    let o = DecodeOptions {
        jobs: 2,
        context: Some(ctx),
        ..opts(2)
    };
    // the caller's thread reports every ~20 ms, so the third call comes before the first chain is finished
    let mut seen = Vec::new();
    let r = decode_tracks(&mut reader, &tracks, &model, &o, &mut |p| {
        seen.push(p);
        if seen.len() == 3 {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    });
    assert!(matches!(r, Err(IqError::Cancelled)), "{r:?}");
    assert!(seen.len() >= 3, "{seen:?}");
    assert!(seen.iter().all(|p| p.done == 0), "{seen:?}");
    std::fs::remove_dir_all(&d).ok();
}

/// A reader over memory that counts its `read` calls and fails once, at call number `fail_at`.
struct Flaky {
    inner: Cursor<Vec<u8>>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    fail_at: usize,
}

impl std::io::Read for Flaky {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if n == self.fail_at {
            return Err(std::io::Error::other("injected failure"));
        }
        self.inner.read(buf)
    }
}

impl std::io::Seek for Flaky {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

#[test]
fn an_error_of_one_decoding_thread_stops_the_others() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let d = cw_testkit::temp_dir().join(format!("cw-iq-fail-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene(&d);
    let bytes = std::fs::read(&p).unwrap();
    let len = bytes.len() as u64;
    let tracks = tracks_of(&mut IqReader::open(&p).unwrap());
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let ctx = memory_context(true, false);
    let with = |jobs: usize| DecodeOptions {
        jobs,
        context: Some(ctx.clone()),
        ..opts(jobs)
    };
    let open = |fail_at: usize| {
        let calls = Arc::new(AtomicUsize::new(0));
        let flaky = Flaky {
            inner: Cursor::new(bytes.clone()),
            calls: calls.clone(),
            fail_at,
        };
        (
            IqReader::from_reader(flaky, len, "a.wav", None).unwrap(),
            calls,
        )
    };
    // a calibration run: the reads before the chains start (`pre`) and the reads of all chains
    let (mut reader, calls) = open(usize::MAX);
    let mut pre = None;
    decode_tracks(&mut reader, &tracks, &model, &with(1), &mut |_| {
        pre.get_or_insert(calls.load(Ordering::SeqCst));
        Flow::Continue
    })
    .unwrap();
    let pre = pre.unwrap();
    let chain_reads = calls.load(Ordering::SeqCst) - pre;
    assert!(chain_reads >= 20, "{chain_reads}");
    // one read fails early in the chains; with two threads the other one must not go on to the end
    let (mut reader, calls) = open(pre + chain_reads / 10);
    let r = decode_tracks(&mut reader, &tracks, &model, &with(2), &mut no_progress);
    let e = r.unwrap_err().to_string();
    assert!(e.contains("injected failure"), "{e}");
    let after = calls.load(Ordering::SeqCst) - pre;
    assert!(
        after < chain_reads * 4 / 10,
        "the other thread went on: {after} of {chain_reads} reads"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_24_bit_file_is_scanned_and_decoded_through_a_file_and_through_memory() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-s24-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene_as(&d, SampleFormat::S24, 100_000);
    let bytes = std::fs::read(&p).unwrap();
    let mut from_file = IqReader::open(&p).unwrap();
    assert_eq!(from_file.meta().format, SampleFormat::S24);
    let mut from_mem = IqReader::from_reader(
        Cursor::new(bytes.clone()),
        bytes.len() as u64,
        "a.wav",
        None,
    )
    .unwrap();
    let scan_a = scan_reader(&mut from_file, &mut no_progress).unwrap();
    let scan_b = scan_reader(&mut from_mem, &mut no_progress).unwrap();
    assert_eq!(scan_a, scan_b);
    assert_eq!(scan_a.tracks.len(), 2);
    let tracks = tracks_of(&mut from_file);
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let a = decode_tracks(&mut from_file, &tracks, &model, &opts(1), &mut no_progress).unwrap();
    let b = decode_tracks(&mut from_mem, &tracks, &model, &opts(2), &mut no_progress).unwrap();
    assert_eq!(a, b);
    let all: String =
        a.tx.iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
    assert!(all.contains("DL1ABC") && all.contains("SP5XYZ"), "{all}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_rate_the_decoder_cannot_take_is_refused_before_any_track_is_read() {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-rate-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = write_scene_as(&d, SampleFormat::S16, 44_100);
    let mut reader = IqReader::open(&p).unwrap();
    assert_eq!(reader.meta().sample_rate, 44_100);
    assert!(cw_iq::ddc::check_decoding_rate(reader.meta().sample_rate).is_err());
    // the scan takes the rate (1000 .. 2 000 000 Hz); decoding says why it cannot
    let tracks = tracks_of(&mut reader);
    assert!(!tracks.is_empty());
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut calls = 0;
    let r = decode_tracks(&mut reader, &tracks, &model, &opts(1), &mut |_| {
        calls += 1;
        Flow::Continue
    });
    let e = r.unwrap_err().to_string();
    assert!(
        e.contains("44100 Hz") && e.contains("multiple of 4000"),
        "{e}"
    );
    assert_eq!(calls, 0, "refused before the first block");
    std::fs::remove_dir_all(&d).ok();
}
