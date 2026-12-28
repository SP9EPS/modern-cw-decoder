#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Hostile input of the pyramid index (T43.3b, `docs/security.md` S2): the index lives in a cache directory that is
//! read as a file from outside, so it is refused when it is damaged, foreign, absurd or too long, and never makes the
//! reader panic or allocate by what the file claims.

use cw_core::rng::Rng;
use cw_iq::error::IqError;
use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::progress::Flow;
use cw_iq::pyramid::{
    build, fnv64, plan_levels, prune_cache, CacheKey, DirStore, Geometry, Opened, PyramidMeta,
    TileStore, META_MAX_BYTES,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn tmpdir(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-pyrhost-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A small valid index (12 s of noise at 32 kHz) and the way to its directory.
fn index(d: &Path) -> (CacheKey, PathBuf, PathBuf, PyramidMeta) {
    let p = d.join("a.wav");
    let spec = IqHeader {
        sample_rate: 32_000,
        format: SampleFormat::S16,
        center_hz: None,
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    let mut rng = Rng::from_seed(3);
    let x: Vec<(f32, f32)> = (0..32_000 * 12)
        .map(|_| ((rng.normal() * 0.01) as f32, (rng.normal() * 0.01) as f32))
        .collect();
    w.write(&x).unwrap();
    w.finish().unwrap();
    let root = d.join("cache");
    let key = CacheKey::of_file(&p).unwrap();
    let mut ds = DirStore::create(&root, &key).unwrap();
    let (meta, _) = build(IqReader::open(&p).unwrap(), 1, &mut ds, &mut |_| {
        Flow::Continue
    })
    .unwrap();
    (key, root, ds.dir().to_path_buf(), meta)
}

fn rebuilt(root: &Path, key: &CacheKey) -> bool {
    match DirStore::open_or_create(root, key).unwrap() {
        Opened::Fresh(_) => true,
        Opened::Ready(..) => false,
    }
}

fn write_meta(dir: &Path, key: &CacheKey, meta: &PyramidMeta) {
    let json =
        serde_json::to_string(&serde_json::json!({"key": key.text(), "meta": meta})).unwrap();
    std::fs::write(
        dir.join("meta.json"),
        format!("fnv64 {:016x}\n{json}", fnv64(json.as_bytes())),
    )
    .unwrap();
}

#[test]
fn garbage_in_the_metadata_is_a_rebuild() {
    let d = tmpdir("garbage");
    let (key, root, dir, _) = index(&d);
    let meta = dir.join("meta.json");
    let good = std::fs::read(&meta).unwrap();
    let cases: Vec<Vec<u8>> = vec![
        vec![],
        b"\n".to_vec(),
        b"fnv64 zz\n{}".to_vec(),
        b"fnv64 0000000000000000\n{}".to_vec(),
        vec![0xff; 100],
        vec![b'{'; 100_000],
        vec![b'x'; META_MAX_BYTES as usize + 1],
        good[..good.len() / 2].to_vec(),
    ];
    for c in cases {
        std::fs::write(&meta, &c).unwrap();
        assert!(
            matches!(DirStore::open(&root, &key), Err(IqError::Format(_))),
            "{} bytes",
            c.len()
        );
    }
    // a valid checksum around JSON that is not a metadata
    for j in [
        "{}",
        "null",
        "[1,2]",
        "{\"key\":1}",
        "{\"key\":\"x\",\"meta\":5}",
    ] {
        std::fs::write(&meta, format!("fnv64 {:016x}\n{j}", fnv64(j.as_bytes()))).unwrap();
        assert!(
            matches!(DirStore::open(&root, &key), Err(IqError::Format(_))),
            "{j}"
        );
    }
    assert!(rebuilt(&root, &key));
}

#[test]
fn flipping_bytes_of_the_files_never_panics() {
    let d = tmpdir("flip");
    let (key, root, dir, _) = index(&d);
    let mut rng = Rng::from_seed(11);
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "bin" || e == "json"))
        .collect();
    assert!(names.len() > 4);
    let meta_orig = std::fs::read(dir.join("meta.json")).unwrap();
    for round in 0..120 {
        let path = &names[rng.int_range(0, names.len() as i64 - 1) as usize];
        let orig = std::fs::read(path).unwrap();
        let mut b = orig.clone();
        for _ in 0..rng.int_range(1, 4) {
            let i = rng.int_range(0, b.len() as i64 - 1) as usize;
            b[i] ^= 1 << rng.int_range(0, 7);
        }
        if round % 5 == 0 {
            b.truncate(rng.int_range(0, b.len() as i64 - 1) as usize);
        }
        std::fs::write(path, &b).unwrap();
        if let Ok((mut ds, meta)) = DirStore::open(&root, &key) {
            // the bytes that were hit are in a tile: every tile is read or refused, none panics
            for l in &meta.levels {
                for tr in 0..l.tile_rows() {
                    for tc in 0..l.tile_cols() {
                        let _ = ds.get(l.id, tr, tc);
                    }
                }
            }
        }
        std::fs::write(path, &orig).unwrap();
        // a damaged tile found on reading invalidates the index (the metadata goes, a marker stays): put both back
        std::fs::write(dir.join("meta.json"), &meta_orig).unwrap();
        std::fs::remove_file(dir.join("invalid")).ok();
    }
    DirStore::open(&root, &key).unwrap();
}

#[test]
fn a_metadata_that_claims_a_huge_file_is_refused_without_walking_its_tiles() {
    let d = tmpdir("huge");
    let (key, root, dir, meta) = index(&d);
    for frames in [1u64 << 40, 1 << 55, u64::MAX / 4096] {
        let mut m = meta.clone();
        m.geometry.frames = frames;
        m.geometry.base_rows = (frames - m.geometry.n as u64) / m.geometry.hop as u64 + 1;
        m.levels = plan_levels(&m.geometry);
        write_meta(&dir, &key, &m);
        let t = std::time::Instant::now();
        assert!(
            matches!(DirStore::open(&root, &key), Err(IqError::Format(_))),
            "{frames}"
        );
        assert!(t.elapsed().as_secs() < 2);
    }
    // the plan itself is bounded for any geometry
    let mut g: Geometry = meta.geometry.clone();
    g.sample_rate = 2_000_000;
    g.n = 262_144;
    g.hop = 65_536;
    g.frames = u64::MAX / 2;
    g.base_rows = (g.frames - g.n as u64) / g.hop as u64 + 1;
    let l = plan_levels(&g);
    assert!(l.len() < 130);
    // other absurd numbers in an otherwise valid metadata
    let mut cases = Vec::new();
    for edit in 0..6 {
        let mut m = meta.clone();
        match edit {
            0 => m.geometry.sample_rate = 3,
            1 => m.geometry.hop = 7,
            2 => m.geometry.usable_hz = f64::INFINITY,
            3 => m.levels[0].cols = usize::MAX,
            4 => m.levels[1].rows = u64::MAX,
            _ => m.offset_db = 1e30,
        }
        cases.push(m);
    }
    for m in cases {
        write_meta(&dir, &key, &m);
        assert!(matches!(
            DirStore::open(&root, &key),
            Err(IqError::Format(_))
        ));
    }
    write_meta(&dir, &key, &meta);
    DirStore::open(&root, &key).unwrap();
}

#[test]
fn a_level_file_of_another_level_or_with_a_wrong_header_is_refused() {
    let d = tmpdir("level");
    let (key, root, dir, _) = index(&d);
    let a = dir.join("P3.bin");
    let b = dir.join("S6.bin");
    let (ba, bb) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    // the files swapped: the headers say which level a file is
    std::fs::write(&a, &bb).unwrap();
    std::fs::write(&b, &ba).unwrap();
    assert!(matches!(
        DirStore::open(&root, &key),
        Err(IqError::Format(_))
    ));
    std::fs::write(&a, &ba).unwrap();
    std::fs::write(&b, &bb).unwrap();
    // a missing level file
    std::fs::remove_file(&a).unwrap();
    assert!(matches!(
        DirStore::open(&root, &key),
        Err(IqError::Format(_))
    ));
    assert!(rebuilt(&root, &key));
    // a header cut off
    let (key, root, dir, _) = {
        let d = tmpdir("level2");
        index(&d)
    };
    std::fs::write(dir.join("S6.bin"), b"CWPY").unwrap();
    assert!(matches!(
        DirStore::open(&root, &key),
        Err(IqError::Format(_))
    ));
}

#[test]
fn a_tile_found_damaged_after_opening_invalidates_the_index() {
    let d = tmpdir("invalidate");
    let (key, root, dir, _) = index(&d);
    let (mut ds, meta) = DirStore::open(&root, &key).unwrap();
    // flip a byte in the first tile of the first level (the file is open for reading only after the first `get`)
    let path = dir.join(format!("{}.bin", meta.levels[0].id.name()));
    let mut b = std::fs::read(&path).unwrap();
    b[100] ^= 0x40;
    std::fs::write(&path, &b).unwrap();
    assert!(matches!(
        ds.get(meta.levels[0].id, 0, 0),
        Err(IqError::Format(_))
    ));
    // the next opening refuses the index and the cache rebuilds it
    assert!(DirStore::open(&root, &key).is_err());
    drop(ds);
    assert!(rebuilt(&root, &key));
}

#[test]
fn an_index_of_another_geometry_than_the_file_is_refused_when_asked() {
    let d = tmpdir("geometry");
    let (key, root, _, meta) = index(&d);
    let g = meta.geometry.clone();
    DirStore::open_expecting(&root, &key, Some(&g)).unwrap();
    let mut other = g.clone();
    other.frames += 32_000;
    other.base_rows = (other.frames - other.n as u64) / other.hop as u64 + 1;
    assert!(matches!(
        DirStore::open_expecting(&root, &key, Some(&other)),
        Err(IqError::Format(_))
    ));
    let mut other = g;
    other.start_unix = Some(1.0);
    assert!(matches!(
        DirStore::open_expecting(&root, &key, Some(&other)),
        Err(IqError::Format(_))
    ));
    assert!(matches!(
        DirStore::open_or_create_expecting(&root, &key, Some(&other)).unwrap(),
        Opened::Fresh(_)
    ));
}

#[test]
fn two_builds_of_one_key_do_not_remove_each_others_directory_and_pruning_skips_what_is_built() {
    let d = tmpdir("busy");
    let (key, root, dir, _) = index(&d);
    let first = DirStore::create(&root, &key).unwrap();
    std::fs::write(dir.join("probe"), b"x").unwrap();
    assert!(matches!(
        DirStore::create(&root, &key),
        Err(IqError::Busy(_))
    ));
    assert!(matches!(
        DirStore::open_or_create(&root, &key),
        Err(IqError::Busy(_))
    ));
    assert!(
        dir.join("probe").exists(),
        "the directory of the first build stays"
    );
    // pruning to nothing leaves the directory that is being built and does not fail
    assert_eq!(prune_cache(&root, 0, None).unwrap(), 0);
    assert!(dir.exists());
    drop(first);
    assert!(prune_cache(&root, 0, None).unwrap() > 0);
    assert!(!dir.exists());
    // a build of another key goes on at the same time
    let other = CacheKey::of_parts("/other.wav", 1, None, b"", b"");
    let _a = DirStore::create(&root, &key).unwrap();
    let _b = DirStore::create(&root, &other).unwrap();
}

#[test]
fn pruning_goes_on_past_a_directory_it_cannot_remove() {
    let d = tmpdir("prune-fail");
    let root = d.join("cache");
    let (k1, k2) = (
        CacheKey::of_parts("/a.wav", 1, None, b"", b""),
        CacheKey::of_parts("/b.wav", 2, None, b"", b""),
    );
    for k in [&k1, &k2] {
        let dir = root.join(k.dir_name());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("S6.bin"), vec![0u8; 1000]).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // the first (oldest) cannot lose its files: its directory is read-only
        std::fs::write(root.join(k1.dir_name()).join("used"), b"").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(root.join(k2.dir_name()).join("used"), b"").unwrap();
        let p1 = root.join(k1.dir_name());
        std::fs::set_permissions(&p1, std::fs::Permissions::from_mode(0o500)).unwrap();
        let freed = prune_cache(&root, 0, None);
        // restore the mode so that the temporary directory can be cleaned; as root the pruning has removed the
        // directory already (permissions do not stop root), and then there is nothing to restore
        let _ = std::fs::set_permissions(&p1, std::fs::Permissions::from_mode(0o700));
        let freed = freed.unwrap();
        // running as root, nothing is read-only: both go; otherwise the second goes though the first stays
        assert!(freed >= 1000);
        assert!(!root.join(k2.dir_name()).exists());
    }
}
