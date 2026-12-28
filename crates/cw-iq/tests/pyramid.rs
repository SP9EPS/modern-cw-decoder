#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The waterfall pyramid end to end (T43.3b): synthetic scenes written as IQ files, built, stored and drawn.

use cw_core::rng::Rng;
use cw_iq::error::IqError;
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::progress::{Flow, Phase};
use cw_iq::pyramid::{
    build, choose_level, code_to_db, plan_levels, prune_cache, render, CacheKey, Choice, DirStore,
    Family, Grid, LevelId, LevelInfo, LiveDetail, MemStore, Opened, Plane, PyramidBuild,
    PyramidMeta, Step, TileStore, View, FORMAT_VERSION,
};
use cw_iq::spectrum::WideSpectrum;
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-pyramid-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Scene {
    fs: u32,
    seconds: f64,
    tones: Vec<(f64, f64)>,
    sigma: f64,
    hole: Option<(f64, f64)>,
    lead_pad_s: f64,
}

impl Scene {
    fn new(fs: u32, seconds: f64) -> Self {
        Scene {
            fs,
            seconds,
            tones: vec![(12_345.0, 0.1)],
            sigma: 5e-4,
            hole: None,
            lead_pad_s: 0.0,
        }
    }

    fn frames(&self) -> Vec<(f32, f32)> {
        let fs = f64::from(self.fs);
        let n = (self.seconds * fs) as usize;
        let mut rng = Rng::from_seed(9);
        let pad = (self.lead_pad_s * fs) as usize;
        let mut v: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                let (mut re, mut im) = (self.sigma * rng.normal(), self.sigma * rng.normal());
                for &(f, a) in &self.tones {
                    re += a * (2.0 * PI * f * t).cos();
                    im += a * (2.0 * PI * f * t).sin();
                }
                (re as f32, im as f32)
            })
            .collect();
        v[..pad.min(n)].iter_mut().for_each(|f| *f = (0.0, 0.0));
        if let Some((at, len)) = self.hole {
            let (a, b) = ((at * fs) as usize, ((at + len) * fs) as usize);
            v[a..b.min(n)].iter_mut().for_each(|f| *f = (0.0, 0.0));
        }
        v
    }

    fn write(&self, dir: &Path, name: &str, format: SampleFormat) -> PathBuf {
        let p = dir.join(name);
        let spec = IqHeader {
            sample_rate: self.fs,
            format,
            center_hz: Some(14_050_000.0),
            start_unix: Some(1_795_824_000.0),
        };
        let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
        w.write(&self.frames()).unwrap();
        w.finish().unwrap();
        p
    }
}

fn cursor(p: &Path) -> IqReader<Cursor<Vec<u8>>> {
    let b = std::fs::read(p).unwrap();
    let len = b.len() as u64;
    IqReader::from_reader(Cursor::new(b), len, "scene.wav", None).unwrap()
}

fn build_mem(p: &Path, threads: usize) -> (PyramidMeta, MemStore) {
    let mut store = MemStore::new();
    let (meta, _) = build(IqReader::open(p).unwrap(), threads, &mut store, &mut |_| {
        Flow::Continue
    })
    .unwrap();
    (meta, store)
}

fn level(m: &PyramidMeta, family: Family, a: u32) -> &LevelInfo {
    m.level(LevelId {
        family,
        time_exp: a,
    })
    .unwrap()
}

fn cell(s: &mut MemStore, l: &LevelInfo, plane: Plane, row: u64, col: usize) -> u8 {
    let t = s.get(l.id, row / 64, (col / 1024) as u32).unwrap().unwrap();
    t.code(plane, (row % 64) as usize, col % 1024)
}

fn to_db(m: &PyramidMeta, c: u8) -> f64 {
    f64::from(code_to_db(m.offset_db, c))
}

#[test]
fn a_tone_is_in_its_column_at_its_level_and_the_noise_is_where_the_theory_puts_it() {
    let d = tmpdir("tone");
    let p = Scene::new(96_000, 40.0).write(&d, "a.wav", SampleFormat::S24);
    let (m, mut st) = build_mem(&p, 1);
    assert!(m.complete);
    assert_eq!(m.version, FORMAT_VERSION);
    assert_eq!(m.geometry.n, 16384);
    for (family, a) in [
        (Family::Band, 3),
        (Family::Band, 6),
        (Family::Detail, 6),
        (Family::Detail, 8),
    ] {
        let l = level(&m, family, a).clone();
        let want = ((12_345.0 - m.geometry.grid_origin_hz()) / l.col_hz) as usize;
        let row = l.rows / 2;
        let best = (0..l.cols)
            .max_by_key(|&c| cell(&mut st, &l, Plane::Peak, row, c))
            .unwrap();
        assert_eq!(best, want, "{:?}", l.id);
        // A = 0.1 -> -20 dB at a bin centre, less up to 1.42 dB (Hann) between bins, +-0.25 dB (quantization)
        let db = to_db(&m, cell(&mut st, &l, Plane::Peak, row, want));
        assert!((-21.8..=-19.7).contains(&db), "{:?} {db}", l.id);
        // the mean plane of a steady tone is the same
        let dm = to_db(&m, cell(&mut st, &l, Plane::Mean, row, want));
        assert!((db - dm).abs() <= 0.6, "{db} {dm}");
    }
    // noise: complex 2 sigma^2 = 5e-7 per frame, N = 16384, Hann: x 1.5/N -> -100.4 dB per bin, in the mean plane
    let want = 10.0 * (2.0 * 5e-4f64 * 5e-4 * 1.5 / 16384.0).log10();
    let t = st
        .get(
            LevelId {
                family: Family::Detail,
                time_exp: 6,
            },
            0,
            0,
        )
        .unwrap()
        .unwrap();
    let floor = f64::from(t.levels[3].floor_db[0]);
    assert!((floor - want).abs() < 1.0, "floor {floor}, theory {want}");
    // offset: the median level of the first rows less 40 dB
    let med = want + 10.0 * 2f64.ln().log10();
    assert!(
        (f64::from(m.offset_db) - (med - 40.0)).abs() < 0.6,
        "{} vs {}",
        m.offset_db,
        med - 40.0
    );
}

#[test]
fn the_pyramid_is_the_same_for_any_threads_steps_and_source() {
    let d = tmpdir("det");
    let p = Scene::new(32_000, 12.0).write(&d, "a.wav", SampleFormat::S16);
    let (m1, s1) = build_mem(&p, 1);
    // the statistics of the same pass are those of the pass of `file_stats`
    assert_eq!(
        m1.stats,
        cw_iq::stats::file_stats(&mut IqReader::open(&p).unwrap()).unwrap()
    );
    let tiles = |s: &MemStore| s.iter().map(|t| (**t).clone()).collect::<Vec<_>>();
    let base = tiles(&s1);
    assert!(!base.is_empty());
    let (m4, s4) = build_mem(&p, 4);
    assert_eq!(m1, m4);
    assert_eq!(base, tiles(&s4));
    for max_frames in [1u64, 4096, 65_536] {
        let mut st = MemStore::new();
        let mut b = PyramidBuild::new(cursor(&p), if max_frames == 4096 { 4 } else { 1 }).unwrap();
        while let Step::More(pr) = b.step(&mut st, max_frames).unwrap() {
            assert_eq!(pr.phase, Phase::Index);
            assert!(pr.done <= pr.total);
        }
        let (m, _, _) = b.finish(&mut st).unwrap();
        assert_eq!(m, m1, "steps of {max_frames}");
        assert_eq!(tiles(&st), base, "steps of {max_frames}");
    }
}

#[test]
fn a_level_is_the_mean_and_the_maximum_of_the_two_rows_below_it() {
    let d = tmpdir("agg");
    let p = Scene::new(96_000, 30.0).write(&d, "a.wav", SampleFormat::F32);
    let (m, mut st) = build_mem(&p, 2);
    let (lo, hi) = (
        level(&m, Family::Band, 3).clone(),
        level(&m, Family::Band, 4).clone(),
    );
    let p_of = |c: u8| 10f64.powf(to_db(&m, c) / 10.0);
    let mut checked = 0;
    for r in (0..hi.rows - 1).step_by(3) {
        for c in (0..hi.cols).step_by(37) {
            let (a, b) = (
                cell(&mut st, &lo, Plane::Mean, 2 * r, c),
                cell(&mut st, &lo, Plane::Mean, 2 * r + 1, c),
            );
            let mean_db = 10.0 * ((p_of(a) + p_of(b)) / 2.0).log10();
            let up = to_db(&m, cell(&mut st, &hi, Plane::Mean, r, c));
            assert!((up - mean_db).abs() <= 0.5 + 0.26, "{up} {mean_db}");
            let (pa, pb) = (
                cell(&mut st, &lo, Plane::Peak, 2 * r, c),
                cell(&mut st, &lo, Plane::Peak, 2 * r + 1, c),
            );
            let pu = cell(&mut st, &hi, Plane::Peak, r, c);
            assert!(pu.abs_diff(pa.max(pb)) <= 1, "{pu} {pa} {pb}");
            checked += 1;
        }
    }
    assert!(checked > 100);
}

#[test]
fn random_cells_agree_with_the_fft_computed_directly() {
    let d = tmpdir("direct");
    let sc = Scene::new(96_000, 24.0);
    let p = sc.write(&d, "a.wav", SampleFormat::S24);
    let (m, mut st) = build_mem(&p, 1);
    // the rows of the file computed here, by the analyser the pyramid is defined by
    let mut r = IqReader::open(&p).unwrap();
    let mut frames = Vec::new();
    r.read(&mut frames, usize::MAX).unwrap();
    let mut spec = WideSpectrum::new(96_000).unwrap();
    let mut rows: Vec<Vec<f32>> = Vec::new();
    spec.process(&frames, &mut |_, row| rows.push(row.to_vec()));
    assert_eq!(rows.len() as u64, m.geometry.base_rows);
    let db = |p: f64| 10.0 * p.log10();
    let off = f64::from(m.offset_db);
    let code = |x: f64| (((x - off) / 0.5).round()).clamp(1.0, 255.0) as i32;
    let mut rng = Rng::from_seed(77);
    let s6 = level(&m, Family::Detail, 6).clone();
    let p3 = level(&m, Family::Band, 3).clone();
    for _ in 0..300 {
        // Detail 6, mean plane: 64 base rows, one bin
        let (cr, cc) = (
            rng.int_range(0, s6.rows as i64 - 2) as u64,
            rng.int_range(0, 16383) as usize,
        );
        let mean: f64 = (0..64)
            .map(|k| f64::from(rows[(cr * 64 + k) as usize][cc]))
            .sum::<f64>()
            / 64.0;
        let got = i32::from(cell(&mut st, &s6, Plane::Mean, cr, cc));
        assert!(
            (got - code(db(mean))).abs() <= 1,
            "S6 {cr},{cc}: {got} vs {}",
            code(db(mean))
        );
        // Band 3, peak plane: 8 base rows, the maximum of 8 bins
        let (cr, cc) = (
            rng.int_range(0, p3.rows as i64 - 2) as u64,
            rng.int_range(0, 2047) as usize,
        );
        let peak = (0..8)
            .flat_map(|k| (0..8).map(move |j| (k, j)))
            .map(|(k, j)| f64::from(rows[(cr * 8 + k) as usize][cc * 8 + j]))
            .fold(0.0, f64::max);
        let got = i32::from(cell(&mut st, &p3, Plane::Peak, cr, cc));
        assert!(
            (got - code(db(peak))).abs() <= 1,
            "P3 {cr},{cc}: {got} vs {}",
            code(db(peak))
        );
    }
}

#[test]
fn gaps_are_code_zero_and_the_leading_padding_does_not_set_the_offset() {
    let d = tmpdir("gap");
    let mut sc = Scene::new(96_000, 30.0);
    sc.hole = Some((10.0, 3.0));
    sc.lead_pad_s = 2.0;
    let p = sc.write(&d, "a.wav", SampleFormat::S16);
    let (m, mut st) = build_mem(&p, 1);
    assert_eq!(m.stats.gap_count, 1);
    assert_eq!(m.stats.gaps[0].frames, 3 * 96_000);
    assert_eq!(m.stats.lead_pad_frames, 2 * 96_000);
    let l = level(&m, Family::Band, 3).clone();
    let zero_rows = (0..l.rows)
        .filter(|&r| {
            (0..l.cols)
                .step_by(50)
                .all(|c| cell(&mut st, &l, Plane::Mean, r, c) == 0)
        })
        .count();
    // 3 s of zeros hold 66 whole base rows: at least 7 whole cells of 8 (a few more with the padding at the start)
    assert!((7..=60).contains(&zero_rows), "{zero_rows}");
    // the median of an exponential distribution is its mean less 1.6 dB
    let want = 10.0 * (2.0 * 5e-4f64 * 5e-4 * 1.5 / 16384.0 * 2f64.ln()).log10() - 40.0;
    assert!(
        (f64::from(m.offset_db) - want).abs() < 0.6,
        "{} vs {want}",
        m.offset_db
    );
    // a file of silence has the empty offset and an empty picture
    let sil = Scene {
        sigma: 0.0,
        tones: vec![],
        ..Scene::new(48_000, 10.0)
    }
    .write(&d, "s.wav", SampleFormat::S16);
    let (ms, mut ss) = build_mem(&sil, 1);
    assert_eq!(ms.offset_db, -200.0);
    let l = level(&ms, Family::Band, 3).clone();
    assert_eq!(cell(&mut ss, &l, Plane::Peak, 0, 5), 0);
}

#[test]
fn the_three_sample_formats_give_the_same_picture() {
    let d = tmpdir("fmt");
    let mut found = Vec::new();
    for (fs, fmt) in [
        (48_000, SampleFormat::S16),
        (96_000, SampleFormat::S24),
        (100_000, SampleFormat::F32),
    ] {
        let p = Scene::new(fs, 12.0).write(&d, &format!("{fs}.wav"), fmt);
        let (m, mut st) = build_mem(&p, 1);
        let l = level(&m, Family::Detail, 6).clone();
        let c = ((12_345.0 - m.geometry.grid_origin_hz()) / l.col_hz) as usize;
        let db = to_db(&m, cell(&mut st, &l, Plane::Peak, 0, c));
        found.push(db);
        assert!((-21.8..=-19.7).contains(&db), "{fs} {db}");
    }
    assert!(found.iter().all(|d| (d - found[0]).abs() < 1.6));
}

#[test]
fn a_cancelled_build_is_not_complete_and_an_unfinished_one_cannot_finish() {
    let d = tmpdir("cancel");
    let p = Scene::new(96_000, 40.0).write(&d, "a.wav", SampleFormat::S24);
    let mut st = MemStore::new();
    let mut calls = 0;
    let r = build(IqReader::open(&p).unwrap(), 1, &mut st, &mut |pr| {
        assert_eq!(pr.phase, Phase::Index);
        calls += 1;
        Flow::Cancel
    });
    assert!(matches!(r, Err(IqError::Cancelled)));
    assert_eq!(calls, 1);
    assert!(st.meta().is_none());
    let mut b = PyramidBuild::new(IqReader::open(&p).unwrap(), 1).unwrap();
    let mut st = MemStore::new();
    assert!(matches!(b.step(&mut st, 2_400_000).unwrap(), Step::More(_)));
    assert_eq!(b.frames_read(), 2_400_000);
    let snap = b.snapshot();
    assert!(!snap.complete);
    snap.check().unwrap();
    assert!(
        b.rows_ready_s() > 5.0 && b.rows_ready_s() < 40.0,
        "{}",
        b.rows_ready_s()
    );
    assert!(b.offset_db() < -100.0);
    assert_eq!(b.geometry().n, 16384);
    assert!(b.finish(&mut st).is_err());
    // the part that is in is drawn
    let v = View {
        t0_s: 0.0,
        t1_s: 40.0,
        f0_hz: -48_000.0,
        f1_hz: 48_000.0,
        px_time: 40,
        px_freq: 100,
        plane: Plane::Peak,
    };
    let g = render(&snap, &mut st, &v).unwrap();
    assert!(g.codes.iter().any(|&c| c > 0));
}

#[test]
fn a_file_shorter_than_one_fft_is_refused() {
    let d = tmpdir("short");
    let p = Scene::new(96_000, 0.1).write(&d, "a.wav", SampleFormat::S16);
    assert!(PyramidBuild::new(IqReader::open(&p).unwrap(), 1).is_err());
}

fn full_view(m: &PyramidMeta, plane: Plane) -> View {
    let fs = f64::from(m.geometry.sample_rate);
    View {
        t0_s: 0.0,
        t1_s: m.geometry.frames as f64 / fs,
        f0_hz: -fs / 2.0,
        f1_hz: fs / 2.0,
        px_time: 30,
        px_freq: 400,
        plane,
    }
}

fn peak_column(g: &Grid, y: usize) -> usize {
    (0..g.w).max_by_key(|&x| g.codes[y * g.w + x]).unwrap()
}

#[test]
fn a_view_draws_the_tone_where_it_is_and_the_level_follows_the_view() {
    let d = tmpdir("render");
    let p = Scene::new(96_000, 60.0).write(&d, "a.wav", SampleFormat::S24);
    let (m, mut st) = build_mem(&p, 1);
    for plane in [Plane::Mean, Plane::Peak] {
        let v = full_view(&m, plane);
        let g = render(&m, &mut st, &v).unwrap();
        assert!(g.exact);
        assert!(matches!(g.level, Choice::Stored { .. }));
        assert_eq!(g.codes.len(), 400 * 30);
        // pixel of 12 345 Hz: (12345 + 48000) / 96000 * 400
        let want = (((12_345.0 + 48_000.0) / 96_000.0) * 400.0) as usize;
        for y in [0, 15, 29] {
            assert!(
                peak_column(&g, y).abs_diff(want) <= 1,
                "{plane:?} row {y}: {}",
                peak_column(&g, y)
            );
        }
        // the levels of the rows are the noise (about -100 dB per bin, the Detail/Band columns hold the max of bins) and the tone
        assert!(
            g.floor_db.iter().all(|&f| (-110.0..-85.0).contains(&f)),
            "{:?}",
            &g.floor_db[..3]
        );
        assert!(
            g.peak_db.iter().all(|&f| f < -60.0),
            "{:?}",
            &g.peak_db[..3]
        );
    }
    // outside the file in time and in frequency the picture is empty
    let mut v = full_view(&m, Plane::Peak);
    v.t0_s = 100.0;
    v.t1_s = 160.0;
    let g = render(&m, &mut st, &v).unwrap();
    assert!(g.codes.iter().all(|&c| c == 0));
    let mut v = full_view(&m, Plane::Peak);
    v.f0_hz = 60_000.0;
    v.f1_hz = 90_000.0;
    assert!(render(&m, &mut st, &v)
        .unwrap()
        .codes
        .iter()
        .all(|&c| c == 0));
    // a narrow view in frequency draws from the Detail ladder
    let v = View {
        t0_s: 0.0,
        t1_s: 60.0,
        f0_hz: 11_345.0,
        f1_hz: 13_345.0,
        px_time: 20,
        px_freq: 500,
        plane: Plane::Peak,
    };
    let c = choose_level(&m, &v);
    assert!(
        matches!(c, Choice::Stored { level, .. } if level.family == Family::Detail),
        "{c:?}"
    );
    let g = render(&m, &mut st, &v).unwrap();
    assert!((peak_column(&g, 5) as i64 - 250).abs() <= 2);
    // refuses an invalid view
    let mut bad = v.clone();
    bad.px_time = 0;
    assert!(render(&m, &mut st, &bad).is_err());
}

#[test]
fn the_detail_from_the_file_draws_the_same_tone() {
    let d = tmpdir("live");
    let p = Scene::new(96_000, 30.0).write(&d, "a.wav", SampleFormat::S24);
    let (m, mut st) = build_mem(&p, 1);
    let v = View {
        t0_s: 5.0,
        t1_s: 15.0,
        f0_hz: 10_345.0,
        f1_hz: 14_345.0,
        px_time: 20,
        px_freq: 400,
        plane: Plane::Peak,
    };
    assert_eq!(choose_level(&m, &v), Choice::Live);
    let g0 = render(&m, &mut st, &v).unwrap();
    assert!(
        !g0.exact,
        "a stored level shows while the detail is not there"
    );
    let mut r = IqReader::open(&p).unwrap();
    let mut live = LiveDetail::new(&m, &v).unwrap();
    let mut steps = 0;
    let g = loop {
        steps += 1;
        if let Some(g) = live.step(&mut r, &m, &mut st, 16).unwrap() {
            break g;
        }
        let (done, total) = live.progress();
        assert!(done < total);
    };
    assert!(steps > 2);
    assert_eq!(live.progress().0, live.progress().1);
    assert!(g.exact);
    assert_eq!(g.level, Choice::Live);
    let want = 200; // 12 345 Hz of 10 345..14 345
    for y in [0, 10, 19] {
        assert!(
            peak_column(&g, y).abs_diff(want) <= 1,
            "{}",
            peak_column(&g, y)
        );
    }
    // level of the tone: -20 dB (Hann loss up to 1.42 dB, quantization 0.25 dB)
    let c = g.codes[10 * 400 + peak_column(&g, 10)];
    let db = to_db(&m, c);
    assert!((-21.8..=-19.7).contains(&db), "{db}");
    // the stored picture of the same rectangle puts the tone in the same column
    assert!(peak_column(&g0, 10).abs_diff(want) <= 2);
    // a view outside the file is an empty grid at once
    let mut out = v.clone();
    out.t0_s = 100.0;
    out.t1_s = 110.0;
    let mut live = LiveDetail::new(&m, &out).unwrap();
    let g = live.step(&mut r, &m, &mut st, 16).unwrap().unwrap();
    assert!(g.codes.iter().all(|&c| c == 0));
}

#[test]
fn the_index_on_disk_is_read_back_and_a_damaged_one_is_refused() {
    let d = tmpdir("dir");
    let p = Scene::new(96_000, 30.0).write(&d, "a.wav", SampleFormat::S24);
    let root = d.join("cache");
    let key = CacheKey::of_file(&p).unwrap();
    let Opened::Fresh(mut ds) = DirStore::open_or_create(&root, &key).unwrap() else {
        panic!("nothing was there");
    };
    let (meta, _) = build(IqReader::open(&p).unwrap(), 2, &mut ds, &mut |_| {
        Flow::Continue
    })
    .unwrap();
    assert!(ds.disk_bytes() > 0);
    assert!(ds.dir().starts_with(&root));
    let (m0, mut mem) = build_mem(&p, 1);
    assert_eq!(meta, m0);
    // opened again: the same metadata and the same tiles
    let Opened::Ready(mut ds2, meta2) = DirStore::open_or_create(&root, &key).unwrap() else {
        panic!("not found");
    };
    assert_eq!(*meta2, meta);
    for l in &meta.levels {
        for tr in 0..l.tile_rows() {
            for tc in 0..l.tile_cols() {
                let a = ds2.get(l.id, tr, tc).unwrap().unwrap();
                let b = mem.get(l.id, tr, tc).unwrap().unwrap();
                assert_eq!(a, b, "{:?} {tr} {tc}", l.id);
            }
        }
    }
    assert!(ds2.get(meta.levels[0].id, 999_999, 0).unwrap().is_none());
    // a picture from the disk is the picture from memory
    let v = full_view(&meta, Plane::Mean);
    assert_eq!(
        render(&meta, &mut ds2, &v).unwrap(),
        render(&meta, &mut mem, &v).unwrap()
    );
    // the index is as small as the plan says: well under 10 % of the file
    let file = std::fs::metadata(&p).unwrap().len();
    assert!(
        ds2.disk_bytes() * 10 < file,
        "{} of {file}",
        ds2.disk_bytes()
    );
    let dir = ds2.dir().to_path_buf();
    drop(ds2);

    // a flipped byte in a tile: the tile is refused, the others are read
    let s6 = dir.join("S6.bin");
    let orig = std::fs::read(&s6).unwrap();
    let mut bytes = orig.clone();
    bytes[100] ^= 0x55;
    std::fs::write(&s6, &bytes).unwrap();
    let Opened::Ready(mut ds3, _) = DirStore::open_or_create(&root, &key).unwrap() else {
        panic!("same length: still opens");
    };
    let id6 = LevelId {
        family: Family::Detail,
        time_exp: 6,
    };
    assert!(matches!(ds3.get(id6, 0, 0), Err(IqError::Format(_))));
    drop(ds3);
    // a shorter level file: rebuilt (Fresh), the old directory is gone
    std::fs::write(&s6, &orig[..orig.len() - 10]).unwrap();
    assert!(matches!(
        DirStore::open_or_create(&root, &key).unwrap(),
        Opened::Fresh(_)
    ));
    assert!(!dir.join("S6.bin").exists());
}

#[test]
fn an_interrupted_or_foreign_or_old_index_is_rebuilt() {
    let d = tmpdir("dir2");
    let p = Scene::new(96_000, 12.0).write(&d, "a.wav", SampleFormat::S16);
    let root = d.join("cache");
    let key = CacheKey::of_file(&p).unwrap();
    // interrupted: the build was cancelled, there is no metadata
    let mut ds = DirStore::create(&root, &key).unwrap();
    let r = build(IqReader::open(&p).unwrap(), 1, &mut ds, &mut |_| {
        Flow::Cancel
    });
    assert!(matches!(r, Err(IqError::Cancelled)));
    // the cancelled build still holds its directory: a second one of the key is refused, the first one is not touched
    assert!(matches!(
        DirStore::create(&root, &key),
        Err(IqError::Busy(_))
    ));
    assert!(matches!(
        DirStore::open_or_create(&root, &key),
        Err(IqError::Busy(_))
    ));
    assert!(ds.dir().exists());
    drop(ds);
    assert!(DirStore::open(&root, &key).is_err());
    assert!(matches!(
        DirStore::open_or_create(&root, &key).unwrap(),
        Opened::Fresh(_)
    ));
    // a complete one
    let mut ds = DirStore::create(&root, &key).unwrap();
    build(IqReader::open(&p).unwrap(), 1, &mut ds, &mut |_| {
        Flow::Continue
    })
    .unwrap();
    let meta_path = ds.dir().join("meta.json");
    let text = std::fs::read_to_string(&meta_path).unwrap();
    drop(ds);
    DirStore::open(&root, &key).unwrap();
    // another key (another file): the same directory under another name is refused
    let other = CacheKey::of_parts("/other.wav", 1, None, b"", b"");
    std::fs::rename(root.join(key.dir_name()), root.join(other.dir_name())).unwrap();
    assert!(matches!(
        DirStore::open(&root, &other),
        Err(IqError::Format(_))
    ));
    std::fs::rename(root.join(other.dir_name()), root.join(key.dir_name())).unwrap();
    // the metadata edited: the checksum no longer fits
    std::fs::write(
        &meta_path,
        text.replace("\"complete\":true", "\"complete\":false"),
    )
    .unwrap();
    assert!(matches!(
        DirStore::open(&root, &key),
        Err(IqError::Format(_))
    ));
    // the metadata edited and the checksum made to fit: still refused (not complete, or another version)
    let (_, json) = text.split_once('\n').unwrap();
    let edit = |from: &str, to: &str| {
        let j = json.replace(from, to);
        std::fs::write(
            &meta_path,
            format!("fnv64 {:016x}\n{j}", cw_iq::pyramid::fnv64(j.as_bytes())),
        )
        .unwrap();
    };
    edit("\"complete\":true", "\"complete\":false");
    assert!(matches!(
        DirStore::open(&root, &key),
        Err(IqError::Format(_))
    ));
    edit(&format!("\"version\":{FORMAT_VERSION}"), "\"version\":99");
    assert!(matches!(
        DirStore::open(&root, &key),
        Err(IqError::Format(_))
    ));
    assert!(matches!(
        DirStore::open_or_create(&root, &key).unwrap(),
        Opened::Fresh(_)
    ));
    // the cache keeps what is used: pruning to nothing removes it
    let mut ds = DirStore::create(&root, &key).unwrap();
    build(IqReader::open(&p).unwrap(), 1, &mut ds, &mut |_| {
        Flow::Continue
    })
    .unwrap();
    let freed = prune_cache(&root, 0, None).unwrap();
    assert!(freed > 0);
    assert!(DirStore::open(&root, &key).is_err());
}

#[test]
fn tiles_are_refused_out_of_order_or_of_the_wrong_size() {
    let d = tmpdir("order");
    let root = d.join("cache");
    let key = CacheKey::of_parts("/x.wav", 1, None, b"", b"");
    let mut ds = DirStore::create(&root, &key).unwrap();
    let id = LevelId {
        family: Family::Band,
        time_exp: 3,
    };
    let tile = |tr: u64, tc: u32| cw_iq::pyramid::Tile {
        level: id,
        tile_row: tr,
        tile_col: tc,
        rows: 1,
        cols: 2,
        mean: vec![1, 2],
        peak: vec![3, 4],
        levels: if tc == 0 {
            vec![cw_iq::pyramid::RowLevels {
                floor_db: [0.0; 2],
                peak_db: [0.0; 2],
            }]
        } else {
            vec![]
        },
    };
    assert!(ds.put(tile(1, 0)).is_err(), "must start at 0:0");
    ds.put(tile(0, 0)).unwrap();
    assert!(ds.put(tile(0, 0)).is_err());
    assert!(ds.put(tile(2, 0)).is_err());
    ds.put(tile(0, 1)).unwrap();
    ds.put(tile(1, 0)).unwrap();
    let mut wrong = tile(1, 1);
    wrong.mean.pop();
    assert!(ds.put(wrong).is_err());
    // a tile just written can be read before the build ends
    assert_eq!(ds.get(id, 0, 1).unwrap().unwrap().peak, vec![3, 4]);
    assert_eq!(ds.get(id, 1, 0).unwrap().unwrap().levels.len(), 1);
}

#[test]
fn the_plan_of_the_levels_is_the_one_the_build_makes() {
    let d = tmpdir("plan");
    let p = Scene::new(96_000, 20.0).write(&d, "a.wav", SampleFormat::S24);
    let (m, st) = build_mem(&p, 1);
    assert_eq!(m.levels, plan_levels(&m.geometry));
    assert!(st.tile_count() > 0);
    assert!(st.bytes() > 0);
    let tops: Vec<_> = m.levels.iter().filter(|l| l.rows == 1).collect();
    assert_eq!(tops.len(), 2, "one level of one row in each family");
}

/// Runs a live detail to its end with steps of `rows` rows.
fn run_live(
    p: &Path,
    m: &PyramidMeta,
    st: &mut dyn TileStore,
    v: &View,
    rows: usize,
) -> (Grid, usize) {
    let mut r = IqReader::open(p).unwrap();
    let mut live = LiveDetail::new(m, v).unwrap();
    let mut steps = 0;
    loop {
        steps += 1;
        if let Some(g) = live.step(&mut r, m, st, rows).unwrap() {
            return (g, steps);
        }
    }
}

fn zero_rows(g: &Grid) -> Vec<bool> {
    (0..g.h)
        .map(|y| g.codes[y * g.w..(y + 1) * g.w].iter().all(|&c| c == 0))
        .collect()
}

#[test]
fn a_short_view_has_no_empty_rows_when_many_pixels_share_a_base_row() {
    // 10 s on 600 pixel rows: a base row (43 ms at 96 kHz) is 2.6 pixel rows
    let d = tmpdir("live-fill");
    let p = Scene::new(96_000, 30.0).write(&d, "a.wav", SampleFormat::S24);
    let (m, mut st) = build_mem(&p, 1);
    for plane in [Plane::Mean, Plane::Peak] {
        let v = View {
            t0_s: 5.0,
            t1_s: 15.0,
            f0_hz: 10_345.0,
            f1_hz: 14_345.0,
            px_time: 600,
            px_freq: 400,
            plane,
        };
        assert_eq!(choose_level(&m, &v), Choice::Live);
        let (g, _) = run_live(&p, &m, &mut st, &v, 64);
        assert!(zero_rows(&g).iter().all(|&z| !z), "{plane:?}: an empty row");
        // the same picture as the stored level draws, where a stored cell is a whole number of base rows long (a
        // stationary tone: the level of its column agrees, the stored level is coarser in time only)
        let r = render(&m, &mut st, &v).unwrap();
        assert!(zero_rows(&r).iter().all(|&z| !z));
        for y in (0..600).step_by(37) {
            let (cl, cr) = (peak_column(&g, y), peak_column(&r, y));
            assert!(cl.abs_diff(cr) <= 8, "{plane:?} row {y}: {cl} vs {cr}");
            let (a, b) = (g.codes[y * 400 + cl], r.codes[y * 400 + cr]);
            assert!(a.abs_diff(b) <= 2, "{plane:?} row {y}: {a} vs {b}");
        }
        // the result does not depend on the size of the steps
        let (g2, steps) = run_live(&p, &m, &mut st, &v, 1_000_000);
        assert_eq!(g2, g);
        assert!(steps >= 1);
    }
}

#[test]
fn rows_stand_at_the_time_of_the_centre_of_their_window() {
    // zeros from 10.0 s to 12.0 s: a row is silent when its whole window (170 ms at 96 kHz) is inside the hole, so the
    // silence of the picture starts 85 ms after the hole (the centre of the first silent window) less half a hop
    let d = tmpdir("live-time");
    let mut sc = Scene::new(96_000, 20.0);
    sc.hole = Some((10.0, 2.0));
    let p = sc.write(&d, "a.wav", SampleFormat::S24);
    let (m, mut st) = build_mem(&p, 1);
    let g = &m.geometry;
    assert!(
        (g.row_origin_s() - 0.064).abs() < 1e-9,
        "{}",
        g.row_origin_s()
    );
    let v = View {
        t0_s: 8.0,
        t1_s: 14.0,
        f0_hz: 10_345.0,
        f1_hz: 14_345.0,
        px_time: 600,
        px_freq: 40,
        plane: Plane::Mean,
    };
    let (live, _) = run_live(&p, &m, &mut st, &v, 64);
    let z = zero_rows(&live);
    let dt = 6.0 / 600.0;
    let first = z.iter().position(|&x| x).unwrap();
    let last = z.iter().rposition(|&x| x).unwrap();
    let (ta, tb) = (8.0 + first as f64 * dt, 8.0 + (last + 1) as f64 * dt);
    assert!((10.06..=10.16).contains(&ta), "silence starts at {ta}");
    assert!((11.88..=11.94).contains(&tb), "silence ends at {tb}");
    assert!(z[first..=last].iter().all(|&x| x), "one silence");
    // the stored picture agrees to within its cell (8 base rows, 0.34 s)
    let r = render(&m, &mut st, &v).unwrap();
    let zr = zero_rows(&r);
    if let Some(fr) = zr.iter().position(|&x| x) {
        assert!((8.0 + fr as f64 * dt - ta).abs() < 0.5);
    }
}

#[test]
fn samples_that_are_not_finite_are_gaps_and_the_index_is_still_read_back() {
    let d = tmpdir("nan");
    let mut frames = Scene::new(96_000, 12.0).frames();
    for (k, f) in frames.iter_mut().enumerate() {
        match k % 50_021 {
            0 => *f = (f32::NAN, 0.1),
            1 => *f = (f32::INFINITY, f32::NEG_INFINITY),
            _ => {}
        }
    }
    // the first frames too, so that the offset sees them; and one huge finite frame whose square is not a float
    frames[3] = (f32::NAN, f32::NAN);
    frames[9 * 96_000 + 2] = (1.0e30, -1.0e30);
    let p = d.join("n.wav");
    let spec = IqHeader {
        sample_rate: 96_000,
        format: SampleFormat::F32,
        center_hz: Some(14_050_000.0),
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&frames).unwrap();
    w.finish().unwrap();
    let root = d.join("cache");
    let key = CacheKey::of_file(&p).unwrap();
    let Opened::Fresh(mut ds) = DirStore::open_or_create(&root, &key).unwrap() else {
        panic!()
    };
    let (meta, _) = build(IqReader::open(&p).unwrap(), 1, &mut ds, &mut |_| {
        Flow::Continue
    })
    .unwrap();
    assert!(meta.offset_db.is_finite() && meta.offset_db.abs() <= 400.0);
    meta.check().unwrap();
    drop(ds);
    // the index is not refused when it is opened again
    let Opened::Ready(mut ds, meta2) = DirStore::open_or_create(&root, &key).unwrap() else {
        panic!("the index was refused");
    };
    assert_eq!(*meta2, meta);
    // the tone is where it is, the picture has no non-finite bits (codes are bytes: it is the levels that could be)
    let v = full_view(&meta, Plane::Peak);
    let g = render(&meta, &mut ds, &v).unwrap();
    assert!(g.floor_db.iter().chain(&g.peak_db).all(|x| x.is_finite()));
    let want = (((12_345.0 + 48_000.0) / 96_000.0) * 400.0) as usize;
    assert!(peak_column(&g, 5).abs_diff(want) <= 1);
    // the detail from the file as well
    let v = View {
        t0_s: 1.0,
        t1_s: 5.0,
        f0_hz: 10_345.0,
        f1_hz: 14_345.0,
        px_time: 40,
        px_freq: 400,
        plane: Plane::Mean,
    };
    let (g, _) = run_live(&p, &meta, &mut ds, &v, 64);
    assert!(
        peak_column(&g, 10).abs_diff(200) <= 1,
        "{}",
        peak_column(&g, 10)
    );
}

/// A reader that counts the bytes it hands out.
struct Counting {
    inner: Cursor<Vec<u8>>,
    read: std::rc::Rc<std::cell::Cell<u64>>,
}

impl Read for Counting {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(b)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

impl Seek for Counting {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(p)
    }
}

#[test]
fn a_file_of_zeros_is_not_read_to_the_end_to_set_the_offset() {
    let d = tmpdir("zeros");
    let mut sc = Scene::new(32_000, 400.0);
    sc.tones.clear();
    sc.sigma = 0.0;
    let p = sc.write(&d, "z.wav", SampleFormat::S16);
    let b = std::fs::read(&p).unwrap();
    let len = b.len() as u64;
    let read = std::rc::Rc::new(std::cell::Cell::new(0));
    let r = IqReader::from_reader(
        Counting {
            inner: Cursor::new(b),
            read: read.clone(),
        },
        len,
        "z.wav",
        None,
    )
    .unwrap();
    let pb = PyramidBuild::new(r, 1).unwrap();
    assert!((pb.offset_db() - cw_iq::pyramid::EMPTY_OFFSET_DB).abs() < 1e-3);
    // at most the padding scan (300 s) and a block: 300 s of 4-byte frames is 38.4 MB; the file is 51.2 MB
    let cap = (cw_iq::pyramid::OFFSET_PAD_SCAN_S * 32_000.0 * 4.0) as u64 + (1 << 20);
    assert!(read.get() <= cap, "{} bytes of {len}", read.get());
    assert!(read.get() < len);
}

/// T43.3 review (K2): the rows of a gap have no level; they do not pull the smoothed level of the rows around the gap down.
#[test]
fn a_gap_does_not_change_the_levels_of_the_rows_around_it() {
    let d = tmpdir("gaplevels");
    let mut sc = Scene::new(96_000, 60.0);
    sc.hole = Some((30.0, 15.0));
    let p = sc.write(&d, "a.wav", SampleFormat::S16);
    let (m, mut st) = build_mem(&p, 1);
    let mut v = full_view(&m, Plane::Mean);
    v.px_time = 120; // 0.5 s per pixel row
    let g = cw_iq::pyramid::render(&m, &mut st, &v).unwrap();
    let (before, near) = (g.floor_db[40], g.floor_db[58]); // 20 s and 29 s: no gap within the 15 s of smoothing of the first
    assert!(before > -150.0 && near > -150.0, "{before} {near}");
    for y in [56usize, 58, 59, 91, 92, 94, 110] {
        assert!(
            (g.floor_db[y] - before).abs() < 1.5,
            "row {y}: {} vs {before}",
            g.floor_db[y]
        );
        assert!(g.peak_db[y] > -150.0, "row {y} peak {}", g.peak_db[y]);
    }
}
