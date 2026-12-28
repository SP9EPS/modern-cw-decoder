//! Where the tiles of a pyramid live: [`MemStore`] (memory; the page, small files, tests) and [`DirStore`] (a directory
//! of the cache of the program).
//!
//! **Layout of an index on disk** (`<cache root>/<dir name of the CacheKey>/`):
//! * `<level>.bin` (`P3.bin`, `S6.bin`, ...): a header of 24 bytes (`CWPYTILE`, version `u32`, family `u8`, exponent `u8`,
//!   2 zero bytes, FNV-1a 64 of the 16 bytes before it), then the tiles in the order (tile row, tile column); a record is
//!   the tile body ([`Tile::body`]) and the FNV-1a 64 of (tile row `u64`, tile column `u32`, rows `u32`, columns `u32`, body),
//!   so a tile in the wrong place or with a flipped byte is refused;
//! * `meta.json`: the first line `fnv64 <16 hex digits>` of the rest, then a JSON with the text of the [`CacheKey`] and the
//!   [`PyramidMeta`]; written last, through `meta.json.tmp` and a rename, so a directory without it is a build that was
//!   interrupted. At most [`META_MAX_BYTES`] are read;
//! * `used`: an empty file whose time is the time of the last use ([`prune_cache`] removes the least recently used);
//! * `<dir name>.lock` next to the directory (in the cache root): an empty file that the build of the index holds locked
//!   (an advisory lock of the system, released when the build ends ([`TileStore::finish`]), the store is dropped or the program ends). One build per key: a second
//!   [`DirStore::create`] of the same key, while the first store lives, is [`IqError::Busy`] instead of removing the
//!   directory the first one writes to, and [`prune_cache`] leaves a directory that is being built. Where the system has
//!   no such lock the build goes on without it.
//!
//! An index is never trusted: the metadata is checked against the rules that build it ([`PyramidMeta::check`]), the sizes
//! of the files against the sizes the levels must have, every tile against its checksum. Anything wrong is an
//! [`IqError::Format`]; [`DirStore::open_or_create`] answers it with a fresh directory (a rebuild), never a panic.

use super::*;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tiles of the memory cache of a [`DirStore`] (about 64 MB).
pub const TILE_CACHE_TILES: usize = 512;
const MAGIC: &[u8; 8] = b"CWPYTILE";
const FILE_HEADER_LEN: u64 = 24;
const META_NAME: &str = "meta.json";
/// A marker file: a tile of the index was found damaged after it was opened, so it is not to be opened again.
const INVALID_NAME: &str = "invalid";

/// Where a build puts its tiles and a view takes them from.
pub trait TileStore {
    /// Stores a tile. Tiles of a level come in the order (tile row, tile column).
    fn put(&mut self, tile: Tile) -> Result<(), IqError>;
    /// The tile, or `None` when it is not (yet) in the store.
    fn get(
        &mut self,
        level: LevelId,
        tile_row: u64,
        tile_col: u32,
    ) -> Result<Option<Arc<Tile>>, IqError>;
    /// Ends the build: the metadata (complete) is stored.
    fn finish(&mut self, meta: &PyramidMeta) -> Result<(), IqError>;
}

/// Tiles in memory (a map in a fixed order).
#[derive(Default)]
pub struct MemStore {
    tiles: BTreeMap<(LevelId, u64, u32), Arc<Tile>>,
    meta: Option<PyramidMeta>,
}

impl MemStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// The metadata given to [`TileStore::finish`], if the build ended.
    pub fn meta(&self) -> Option<&PyramidMeta> {
        self.meta.as_ref()
    }

    /// The tiles in the order (level, tile row, tile column).
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Tile>> {
        self.tiles.values()
    }

    /// Number of tiles.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Bytes of the tile bodies.
    pub fn bytes(&self) -> u64 {
        self.tiles.values().map(|t| t.body().len() as u64).sum()
    }
}

impl TileStore for MemStore {
    fn put(&mut self, tile: Tile) -> Result<(), IqError> {
        self.tiles
            .insert((tile.level, tile.tile_row, tile.tile_col), Arc::new(tile));
        Ok(())
    }

    fn get(
        &mut self,
        level: LevelId,
        tile_row: u64,
        tile_col: u32,
    ) -> Result<Option<Arc<Tile>>, IqError> {
        Ok(self.tiles.get(&(level, tile_row, tile_col)).cloned())
    }

    fn finish(&mut self, meta: &PyramidMeta) -> Result<(), IqError> {
        self.meta = Some(meta.clone());
        Ok(())
    }
}

/// What identifies a file for its index: the length, the time of modification, a hash of the first and of the last
/// 64 KiB and the canonical path. Recognition of the file, not a defence: a change in the middle of a file that keeps its
/// length and its time is not seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheKey {
    text: String,
}

const KEY_SAMPLE: u64 = 64 * 1024;

impl CacheKey {
    /// The key of a file on disk (reads its first and last 64 KiB).
    pub fn of_file(path: &Path) -> Result<Self, IqError> {
        let ctx = |what: &str| format!("{what} {}", path.display());
        let mut f = File::open(path).map_err(|e| IqError::io(ctx("opening"), e))?;
        let md = f
            .metadata()
            .map_err(|e| IqError::io(ctx("reading the size of"), e))?;
        let len = md.len();
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_secs(), d.subsec_nanos()));
        let mut head = Vec::new();
        (&mut f)
            .take(KEY_SAMPLE)
            .read_to_end(&mut head)
            .map_err(|e| IqError::io(ctx("reading"), e))?;
        let mut tail = Vec::new();
        f.seek(SeekFrom::Start(len.saturating_sub(KEY_SAMPLE)))
            .and_then(|_| (&mut f).take(KEY_SAMPLE).read_to_end(&mut tail))
            .map_err(|e| IqError::io(ctx("reading"), e))?;
        let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Ok(Self::of_parts(
            &canon.to_string_lossy(),
            len,
            mtime,
            &head,
            &tail,
        ))
    }

    /// The key from its parts (for a file that is not on disk, and for tests).
    pub fn of_parts(
        path: &str,
        len: u64,
        mtime: Option<(u64, u32)>,
        head: &[u8],
        tail: &[u8],
    ) -> Self {
        let (s, ns) = mtime.unwrap_or((0, 0));
        CacheKey {
            text: format!(
                "v{FORMAT_VERSION}|{len}|{s}.{ns:09}|{:016x}|{:016x}|{path}",
                fnv64(head),
                fnv64(tail)
            ),
        }
    }

    /// The text of the key (stored in the metadata and compared on opening).
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The name of the directory of the index: `v<version>-<16 hex digits>`.
    pub fn dir_name(&self) -> String {
        format!("v{FORMAT_VERSION}-{:016x}", fnv64(self.text.as_bytes()))
    }
}

/// `true` for a name [`CacheKey::dir_name`] can produce (only such directories are ever removed).
fn is_index_dir_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('v') else {
        return false;
    };
    let Some((ver, hex)) = rest.split_once('-') else {
        return false;
    };
    !ver.is_empty()
        && ver.len() <= 6
        && ver.bytes().all(|b| b.is_ascii_digit())
        && hex.len() == 16
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// The lock file of an index directory; `Ok(None)` when the system has no lock for it, [`IqError::Busy`] when another
/// holder has it.
fn lock_index(root: &Path, name: &str) -> Result<Option<File>, IqError> {
    let path = root.join(format!("{name}.lock"));
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| IqError::io(format!("opening {}", path.display()), e))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Err(IqError::Busy(format!(
            "the index {name} is being built by another run"
        ))),
        Err(std::fs::TryLockError::Error(_)) => Ok(None),
    }
}

fn remove_index_dir(root: &Path, name: &str) -> Result<(), IqError> {
    let dir = root.join(name);
    if is_index_dir_name(name) && is_real_dir(&dir) {
        std::fs::remove_dir_all(&dir)
            .map_err(|e| IqError::io(format!("removing {}", dir.display()), e))?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct StoredMeta {
    key: String,
    meta: PyramidMeta,
}

/// Non-finite statistics become finite numbers in the stored copy (JSON has no infinities): −∞ → −1000, +∞ → 1000, NaN → 0.
fn sanitize(stats: &mut crate::stats::FileStats) {
    let f = |v: &mut f64| {
        if v.is_nan() {
            *v = 0.0;
        } else if !v.is_finite() {
            *v = 1000.0f64.copysign(*v);
        }
    };
    for v in [
        &mut stats.clip_fraction,
        &mut stats.rms_dbfs,
        &mut stats.peak_dbfs,
        &mut stats.rms_1s_min_dbfs,
        &mut stats.rms_1s_median_dbfs,
        &mut stats.rms_1s_max_dbfs,
        &mut stats.dc_i,
        &mut stats.dc_q,
        &mut stats.iq_balance_db,
        &mut stats.iq_corr,
    ] {
        f(v);
    }
    for g in &mut stats.gaps {
        f(&mut g.t_s);
    }
}

struct LevelWriter {
    out: BufWriter<File>,
    last: Option<(u64, u32)>,
    pos: u64,
}

struct TileCache {
    tick: u64,
    map: BTreeMap<(LevelId, u64, u32), (u64, Arc<Tile>)>,
}

impl TileCache {
    fn get(&mut self, k: &(LevelId, u64, u32)) -> Option<Arc<Tile>> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|e| {
            e.0 = t;
            e.1.clone()
        })
    }

    fn put(&mut self, k: (LevelId, u64, u32), v: Arc<Tile>) {
        self.tick += 1;
        self.map.insert(k, (self.tick, v));
        while self.map.len() > TILE_CACHE_TILES {
            let Some(old) = self.map.iter().min_by_key(|(_, e)| e.0).map(|(k, _)| *k) else {
                break;
            };
            self.map.remove(&old);
        }
    }
}

#[derive(Clone, Copy)]
struct Slot {
    offset: u64,
    rows: usize,
    cols: usize,
}

/// The tiles of one file in a directory (see the module documentation for the layout).
pub struct DirStore {
    dir: PathBuf,
    key: String,
    writers: BTreeMap<LevelId, LevelWriter>,
    readers: BTreeMap<LevelId, File>,
    slots: BTreeMap<(LevelId, u64, u32), Slot>,
    cache: TileCache,
    /// The lock of the build (see the module documentation); released with the store.
    _lock: Option<File>,
}

/// The answer of [`DirStore::open_or_create`].
pub enum Opened {
    /// A complete index of the file was there: the store and its metadata.
    Ready(DirStore, Box<PyramidMeta>),
    /// There was none, or it was damaged, foreign, of another version or interrupted (and was removed): an empty store
    /// to build into.
    Fresh(DirStore),
}

fn header_bytes(id: LevelId) -> [u8; FILE_HEADER_LEN as usize] {
    let mut h = [0u8; FILE_HEADER_LEN as usize];
    h[..8].copy_from_slice(MAGIC);
    h[8..12].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    h[12] = u8::from(id.family == Family::Detail);
    h[13] = id.time_exp.min(255) as u8;
    let sum = fnv64(&h[..16]);
    h[16..].copy_from_slice(&sum.to_le_bytes());
    h
}

fn record_sum(tile_row: u64, tile_col: u32, rows: usize, cols: usize, body: &[u8]) -> u64 {
    let mut h = fnv64(&tile_row.to_le_bytes());
    h = fnv64_update(h, &tile_col.to_le_bytes());
    h = fnv64_update(h, &(rows as u32).to_le_bytes());
    h = fnv64_update(h, &(cols as u32).to_le_bytes());
    fnv64_update(h, body)
}

/// Bytes of the file of a level, from its size alone (`None` on overflow).
pub fn level_file_len(l: &LevelInfo) -> Option<u64> {
    let tile_rows = l.tile_rows();
    if tile_rows == 0 {
        return Some(FILE_HEADER_LEN);
    }
    let row_bytes = |rows: usize| -> u64 {
        (0..l.tile_cols())
            .map(|tc| {
                let cols = (l.cols - tc as usize * TILE_COLS).min(TILE_COLS);
                (Tile::body_len(rows, cols, tc == 0) + 8) as u64
            })
            .sum()
    };
    let last_rows = (l.rows - (tile_rows - 1) * TILE_ROWS as u64) as usize;
    (tile_rows - 1)
        .checked_mul(row_bytes(TILE_ROWS))?
        .checked_add(row_bytes(last_rows))?
        .checked_add(FILE_HEADER_LEN)
}

fn bad(m: impl Into<String>) -> IqError {
    IqError::Format(format!("index: {}", m.into()))
}

impl DirStore {
    /// The directory of the index.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Creates an empty index for `key` under `cache_root` (an index of that key that is there is removed). An error
    /// ([`IqError::Busy`]) when a store of the same key under the same root is being built (its directory is not touched).
    pub fn create(cache_root: &Path, key: &CacheKey) -> Result<Self, IqError> {
        let name = key.dir_name();
        std::fs::create_dir_all(cache_root)
            .map_err(|e| IqError::io(format!("creating {}", cache_root.display()), e))?;
        let lock = lock_index(cache_root, &name)?;
        remove_index_dir(cache_root, &name)?;
        let dir = cache_root.join(&name);
        std::fs::create_dir_all(&dir)
            .map_err(|e| IqError::io(format!("creating {}", dir.display()), e))?;
        Ok(DirStore {
            _lock: lock,
            dir,
            key: key.text().to_string(),
            writers: BTreeMap::new(),
            readers: BTreeMap::new(),
            slots: BTreeMap::new(),
            cache: TileCache {
                tick: 0,
                map: BTreeMap::new(),
            },
        })
    }

    /// Opens the complete index of `key`: the store and its metadata. Anything wrong with the index (no metadata or an
    /// interrupted build, a checksum, another version or file, sizes that do not match the levels) is [`IqError::Format`].
    pub fn open(cache_root: &Path, key: &CacheKey) -> Result<(Self, PyramidMeta), IqError> {
        Self::open_expecting(cache_root, key, None)
    }

    /// [`DirStore::open`] that also compares the geometry of the index with `expect`, the geometry of the file as its own
    /// header gives it ([`Geometry::from_meta`]): an index of another sample rate or length is [`IqError::Format`] (a
    /// rebuild), not a picture of another file.
    pub fn open_expecting(
        cache_root: &Path,
        key: &CacheKey,
        expect: Option<&Geometry>,
    ) -> Result<(Self, PyramidMeta), IqError> {
        let dir = cache_root.join(key.dir_name());
        if dir.join(INVALID_NAME).exists() {
            return Err(bad("the index was found damaged"));
        }
        let meta_path = dir.join(META_NAME);
        let text = match cw_core::limits::read_text_capped(&meta_path, META_MAX_BYTES) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(IqError::io(format!("opening {}", meta_path.display()), e))
            }
            Err(e) => return Err(bad(format!("metadata: {e}"))),
        };
        let (first, rest) = text
            .split_once('\n')
            .ok_or_else(|| bad("metadata without a checksum"))?;
        let want = first
            .strip_prefix("fnv64 ")
            .and_then(|h| u64::from_str_radix(h.trim(), 16).ok())
            .ok_or_else(|| bad("metadata checksum line"))?;
        if want != fnv64(rest.as_bytes()) {
            return Err(bad("metadata checksum"));
        }
        let stored: StoredMeta =
            serde_json::from_str(rest).map_err(|e| bad(format!("metadata: {e}")))?;
        if stored.key != key.text() {
            return Err(bad("the index belongs to another file"));
        }
        let meta = stored.meta;
        meta.check()?;
        if let Some(g) = expect {
            let m = &meta.geometry;
            if m.sample_rate != g.sample_rate
                || m.frames != g.frames
                || m.n != g.n
                || m.center_hz != g.center_hz
                || m.start_unix != g.start_unix
            {
                return Err(bad("the index describes another file (geometry)"));
            }
        }
        if !meta.complete {
            return Err(bad("the build was not complete"));
        }
        let mut slots = BTreeMap::new();
        for l in &meta.levels {
            Self::check_level_file(&dir, l, &mut slots)?;
        }
        let s = DirStore {
            _lock: None,
            dir,
            key: stored.key,
            writers: BTreeMap::new(),
            readers: BTreeMap::new(),
            slots,
            cache: TileCache {
                tick: 0,
                map: BTreeMap::new(),
            },
        };
        s.touch();
        Ok((s, meta))
    }

    /// Checks the file of a level (header, length) and records the places of its tiles.
    fn check_level_file(
        dir: &Path,
        l: &LevelInfo,
        slots: &mut BTreeMap<(LevelId, u64, u32), Slot>,
    ) -> Result<(), IqError> {
        let path = dir.join(format!("{}.bin", l.id.name()));
        let mut f = File::open(&path).map_err(|e| bad(format!("{}: {e}", path.display())))?;
        let len = f
            .metadata()
            .map_err(|e| bad(format!("{}: {e}", path.display())))?
            .len();
        let mut head = [0u8; FILE_HEADER_LEN as usize];
        f.read_exact(&mut head)
            .map_err(|_| bad("level file too short"))?;
        if head != header_bytes(l.id) {
            return Err(bad("level file header"));
        }
        // the shape of a level is what the plan says (a metadata that differs was refused by `PyramidMeta::check`), and the
        // header says which level the file is: the checks agree with each other
        // the length first, in O(1): a metadata that lies about the rows must not make us walk billions of tiles
        let want = level_file_len(l).ok_or_else(|| bad("level size"))?;
        if want != len {
            return Err(bad(format!(
                "level file {} is {len} bytes, not {want}",
                l.id.name()
            )));
        }
        let mut off = FILE_HEADER_LEN;
        for tr in 0..l.tile_rows() {
            for tc in 0..l.tile_cols() {
                let Some((rows, cols)) = l.tile_dims(tr, tc) else {
                    return Err(bad("tile outside the level"));
                };
                slots.insert(
                    (l.id, tr, tc),
                    Slot {
                        offset: off,
                        rows,
                        cols,
                    },
                );
                off += (Tile::body_len(rows, cols, tc == 0) + 8) as u64;
            }
        }
        Ok(())
    }

    /// [`DirStore::open`] when there is a complete index of the key; otherwise an empty store ([`Opened::Fresh`]): a
    /// missing, damaged, foreign, old or interrupted index is removed and rebuilt.
    pub fn open_or_create(cache_root: &Path, key: &CacheKey) -> Result<Opened, IqError> {
        Self::open_or_create_expecting(cache_root, key, None)
    }

    /// [`DirStore::open_or_create`] with the geometry check of [`DirStore::open_expecting`]. A build of the same key that
    /// is running makes the answer [`IqError::Busy`] (nothing of it is removed).
    pub fn open_or_create_expecting(
        cache_root: &Path,
        key: &CacheKey,
        expect: Option<&Geometry>,
    ) -> Result<Opened, IqError> {
        match Self::open_expecting(cache_root, key, expect) {
            Ok((s, m)) => Ok(Opened::Ready(s, Box::new(m))),
            Err(IqError::Format(_) | IqError::Invalid(_) | IqError::Unsupported(_)) => {
                Ok(Opened::Fresh(Self::create(cache_root, key)?))
            }
            Err(IqError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                Ok(Opened::Fresh(Self::create(cache_root, key)?))
            }
            Err(e) => Err(e),
        }
    }

    /// Marks the index as damaged (a tile that does not read or does not match its checksum): the next
    /// [`DirStore::open`] refuses it, so [`DirStore::open_or_create`] rebuilds it. Failing to write the marker is not an
    /// error of the caller (the metadata goes as well, which has the same effect).
    fn invalidate(&self) {
        let _ = std::fs::write(self.dir.join(INVALID_NAME), b"");
        let _ = std::fs::remove_file(self.dir.join(META_NAME));
    }

    fn touch(&self) {
        // the time of the last use for `prune_cache`; failing to write it is not an error
        let _ = std::fs::write(self.dir.join("used"), b"");
    }

    /// Bytes of the files of the index.
    pub fn disk_bytes(&self) -> u64 {
        dir_bytes(&self.dir)
    }

    fn flush_writers(&mut self) -> Result<(), IqError> {
        for w in self.writers.values_mut() {
            w.out
                .flush()
                .map_err(|e| IqError::io(format!("writing {}", self.dir.display()), e))?;
        }
        Ok(())
    }
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

impl TileStore for DirStore {
    fn put(&mut self, tile: Tile) -> Result<(), IqError> {
        let id = tile.level;
        let ctx = format!("writing {}", self.dir.display());
        if tile.rows == 0
            || tile.cols == 0
            || tile.rows > TILE_ROWS
            || tile.cols > TILE_COLS
            || tile.mean.len() != tile.rows * tile.cols
            || tile.peak.len() != tile.rows * tile.cols
            || tile.levels.len() != if tile.tile_col == 0 { tile.rows } else { 0 }
        {
            return Err(IqError::Invalid("tile of the wrong size".into()));
        }
        if !self.writers.contains_key(&id) {
            let path = self.dir.join(format!("{}.bin", id.name()));
            let f = File::create(&path)
                .map_err(|e| IqError::io(format!("creating {}", path.display()), e))?;
            let mut out = BufWriter::with_capacity(1 << 20, f);
            out.write_all(&header_bytes(id))
                .map_err(|e| IqError::io(ctx.clone(), e))?;
            self.writers.insert(
                id,
                LevelWriter {
                    out,
                    last: None,
                    pos: FILE_HEADER_LEN,
                },
            );
        }
        let w = self
            .writers
            .get_mut(&id)
            .ok_or_else(|| IqError::Invalid("no writer".into()))?;
        let ok = match w.last {
            None => (tile.tile_row, tile.tile_col) == (0, 0),
            Some((r, c)) => {
                (tile.tile_row == r && tile.tile_col == c + 1)
                    || (tile.tile_row == r + 1 && tile.tile_col == 0)
            }
        };
        if !ok {
            return Err(IqError::Invalid(format!(
                "tile {}:{}:{} is out of order",
                id.name(),
                tile.tile_row,
                tile.tile_col
            )));
        }
        let body = tile.body();
        let sum = record_sum(tile.tile_row, tile.tile_col, tile.rows, tile.cols, &body);
        w.out
            .write_all(&body)
            .map_err(|e| IqError::io(ctx.clone(), e))?;
        w.out
            .write_all(&sum.to_le_bytes())
            .map_err(|e| IqError::io(ctx, e))?;
        self.slots.insert(
            (id, tile.tile_row, tile.tile_col),
            Slot {
                offset: w.pos,
                rows: tile.rows,
                cols: tile.cols,
            },
        );
        w.pos += body.len() as u64 + 8;
        w.last = Some((tile.tile_row, tile.tile_col));
        Ok(())
    }

    fn get(
        &mut self,
        level: LevelId,
        tile_row: u64,
        tile_col: u32,
    ) -> Result<Option<Arc<Tile>>, IqError> {
        let r = self.read_tile(level, tile_row, tile_col);
        if matches!(r, Err(IqError::Format(_))) {
            self.invalidate();
        }
        r
    }

    fn finish(&mut self, meta: &PyramidMeta) -> Result<(), IqError> {
        self.finish_meta(meta)
    }
}

impl DirStore {
    fn read_tile(
        &mut self,
        level: LevelId,
        tile_row: u64,
        tile_col: u32,
    ) -> Result<Option<Arc<Tile>>, IqError> {
        let key = (level, tile_row, tile_col);
        if let Some(t) = self.cache.get(&key) {
            return Ok(Some(t));
        }
        let Some(slot) = self.slots.get(&key).copied() else {
            return Ok(None);
        };
        if let Some(w) = self.writers.get_mut(&level) {
            w.out
                .flush()
                .map_err(|e| IqError::io(format!("writing {}", self.dir.display()), e))?;
        }
        if !self.readers.contains_key(&level) {
            let path = self.dir.join(format!("{}.bin", level.name()));
            let f = File::open(&path)
                .map_err(|e| IqError::io(format!("opening {}", path.display()), e))?;
            self.readers.insert(level, f);
        }
        let f = self
            .readers
            .get_mut(&level)
            .ok_or_else(|| IqError::Invalid("no reader".into()))?;
        let body_len = Tile::body_len(slot.rows, slot.cols, tile_col == 0);
        let mut buf = vec![0u8; body_len + 8];
        f.seek(SeekFrom::Start(slot.offset))
            .and_then(|_| f.read_exact(&mut buf))
            .map_err(|e| bad(format!("reading a tile: {e}")))?;
        let (body, sum) = buf.split_at(body_len);
        let mut s = [0u8; 8];
        s.copy_from_slice(sum);
        if u64::from_le_bytes(s) != record_sum(tile_row, tile_col, slot.rows, slot.cols, body) {
            return Err(bad(format!(
                "tile {}:{tile_row}:{tile_col} checksum",
                level.name()
            )));
        }
        let t = Arc::new(Tile::from_body(
            level, tile_row, tile_col, slot.rows, slot.cols, body,
        )?);
        self.cache.put(key, t.clone());
        Ok(Some(t))
    }

    fn finish_meta(&mut self, meta: &PyramidMeta) -> Result<(), IqError> {
        self.flush_writers()?;
        let mut m = meta.clone();
        sanitize(&mut m.stats);
        let json = serde_json::to_string(&StoredMeta {
            key: self.key.clone(),
            meta: m,
        })
        .map_err(|e| IqError::Invalid(format!("metadata: {e}")))?;
        let text = format!("fnv64 {:016x}\n{json}", fnv64(json.as_bytes()));
        let tmp = self.dir.join("meta.json.tmp");
        let ctx = format!("writing {}", tmp.display());
        let mut f = File::create(&tmp).map_err(|e| IqError::io(ctx.clone(), e))?;
        f.write_all(text.as_bytes())
            .and_then(|()| f.sync_all())
            .map_err(|e| IqError::io(ctx, e))?;
        drop(f);
        let to = self.dir.join(META_NAME);
        std::fs::rename(&tmp, &to)
            .map_err(|e| IqError::io(format!("writing {}", to.display()), e))?;
        self.touch();
        // the index is complete and no longer written: another run may open (and, if it finds it damaged, rebuild) it
        self._lock = None;
        Ok(())
    }
}

/// Removes the least recently used indexes from `cache_root` until what is left is at most `max_bytes` (only directories
/// with the name of an index and only their files are looked at; `keep`, a directory name, is never removed, nor is one that
/// another run is building or that cannot be removed: the others are still removed). Returns the bytes removed.
pub fn prune_cache(cache_root: &Path, max_bytes: u64, keep: Option<&str>) -> Result<u64, IqError> {
    let rd = match std::fs::read_dir(cache_root) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(IqError::io(format!("reading {}", cache_root.display()), e)),
    };
    let mut items: Vec<(std::time::SystemTime, String, u64)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        if !is_index_dir_name(&name) || !is_real_dir(&p) {
            continue;
        }
        let used = std::fs::metadata(p.join("used"))
            .or_else(|_| std::fs::metadata(&p))
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        items.push((used, name, dir_bytes(&p)));
    }
    let mut total: u64 = items.iter().map(|i| i.2).sum();
    items.sort();
    let mut freed = 0;
    for (_, name, bytes) in items {
        if total <= max_bytes {
            break;
        }
        if keep == Some(name.as_str()) {
            continue;
        }
        // a directory that is being built, or that cannot be removed, stays; the rest is still looked at
        let Ok(_lock) = lock_index(cache_root, &name) else {
            continue;
        };
        if remove_index_dir(cache_root, &name).is_err() {
            continue;
        }
        total -= bytes;
        freed += bytes;
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn tmpdir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-iq-pyr-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn key(n: u64) -> CacheKey {
        CacheKey::of_parts("/x/y.wav", n, Some((5, 6)), b"head", b"tail")
    }

    #[test]
    fn dir_names_are_safe_and_follow_the_key() {
        let a = key(1);
        assert!(is_index_dir_name(&a.dir_name()));
        assert_ne!(a.dir_name(), key(2).dir_name());
        assert_eq!(a.dir_name(), key(1).dir_name());
        assert_ne!(
            a.dir_name(),
            CacheKey::of_parts("/x/y.wav", 1, Some((5, 7)), b"head", b"tail").dir_name()
        );
        assert_ne!(
            a.dir_name(),
            CacheKey::of_parts("/x/y.wav", 1, Some((5, 6)), b"head", b"tail2").dir_name()
        );
        for bad in [
            "",
            "v",
            "v1-",
            "../v1-0123456789abcdef",
            "v1-0123456789abcdeg",
            "v1-0123456789abcde",
        ] {
            assert!(!is_index_dir_name(bad), "{bad}");
        }
        assert!(a.text().starts_with("v1|1|"));
    }

    #[test]
    fn the_key_of_a_file_changes_with_its_size_and_content() {
        let d = tmpdir("key");
        let p = d.join("a.wav");
        std::fs::write(&p, vec![1u8; 200_000]).unwrap();
        let k1 = CacheKey::of_file(&p).unwrap();
        assert_eq!(k1, CacheKey::of_file(&p).unwrap());
        std::fs::write(&p, vec![1u8; 200_001]).unwrap();
        assert_ne!(k1.dir_name(), CacheKey::of_file(&p).unwrap().dir_name());
        let mut b = vec![1u8; 200_000];
        b[199_999] = 9;
        std::fs::write(&p, b).unwrap();
        assert_ne!(k1.dir_name(), CacheKey::of_file(&p).unwrap().dir_name());
        assert!(CacheKey::of_file(&d.join("missing.wav")).is_err());
    }

    #[test]
    fn the_memory_cache_drops_the_least_recently_used_tile() {
        let id = LevelId {
            family: Family::Band,
            time_exp: 3,
        };
        let t = Arc::new(Tile {
            level: id,
            tile_row: 0,
            tile_col: 1,
            rows: 1,
            cols: 1,
            mean: vec![1],
            peak: vec![1],
            levels: vec![],
        });
        let mut c = TileCache {
            tick: 0,
            map: BTreeMap::new(),
        };
        for i in 0..TILE_CACHE_TILES as u64 {
            c.put((id, i, 1), t.clone());
        }
        assert!(c.get(&(id, 0, 1)).is_some(), "touched: now the newest");
        c.put((id, 9999, 1), t.clone());
        assert_eq!(c.map.len(), TILE_CACHE_TILES);
        assert!(c.get(&(id, 0, 1)).is_some());
        assert!(c.get(&(id, 1, 1)).is_none(), "the oldest was dropped");
    }

    #[test]
    fn sanitize_makes_the_statistics_json_safe() {
        let mut s =
            crate::stats::StatsAccum::new(96_000, crate::iqfile::SampleFormat::S16).finish();
        s.rms_dbfs = f64::NEG_INFINITY;
        s.iq_balance_db = f64::NAN;
        sanitize(&mut s);
        assert_eq!(s.rms_dbfs, -1000.0);
        assert_eq!(s.iq_balance_db, 0.0);
        let j = serde_json::to_string(&s).unwrap();
        let back: crate::stats::FileStats = serde_json::from_str(&j).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn prune_removes_the_oldest_first_and_only_index_directories() {
        let root = tmpdir("prune");
        let mk = |n: u64, bytes: usize, age_s: u64| {
            let k = key(n);
            let d = root.join(k.dir_name());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("S6.bin"), vec![0u8; bytes]).unwrap();
            let f = File::create(d.join("used")).unwrap();
            f.set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 - age_s),
            )
            .unwrap();
            k.dir_name()
        };
        let old = mk(1, 1000, 500);
        let mid = mk(2, 1000, 100);
        let new = mk(3, 1000, 1);
        std::fs::create_dir_all(root.join("not-an-index")).unwrap();
        std::fs::write(root.join("not-an-index/f"), vec![0u8; 5000]).unwrap();
        assert_eq!(prune_cache(&root, 2000, None).unwrap(), 1000);
        assert!(!root.join(&old).exists() && root.join(&mid).exists() && root.join(&new).exists());
        // keep protects the named one even when it is the oldest
        assert_eq!(prune_cache(&root, 0, Some(&mid)).unwrap(), 1000);
        assert!(root.join(&mid).exists() && !root.join(&new).exists());
        assert!(root.join("not-an-index/f").exists());
        assert_eq!(prune_cache(&root.join("missing"), 0, None).unwrap(), 0);
    }
}
