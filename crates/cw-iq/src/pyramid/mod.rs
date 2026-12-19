//! The waterfall pyramid of a wideband IQ file (T43.3b, M43): the spectrum rows of the whole file reduced to a ladder of
//! coarser levels, stored as `u8` codes of 0.5 dB in tiles, so that any view of the file (the whole band for an hour, or
//! 3 kHz for half an hour) is drawn from a few hundred cells instead of the file.
//!
//! Plan and numbers: `docs/results/t433-plan-piramida-i-t434-7.md` (sections 2 and 3), measurement:
//! `docs/results/t433a-pomiar-piramidy.md`.
//!
//! * [`build`]: [`PyramidBuild`] reads the file once (statistics and rows together), step by step, with progress and
//!   cancellation; the result does not depend on the number of threads, on the size of the steps or on the source of the
//!   reader.
//! * [`store`]: where the tiles live: [`MemStore`] (memory) and [`DirStore`] (a directory of the program's cache, with a
//!   checksum on every tile and on the metadata; a damaged or foreign index is refused, never trusted).
//! * [`view`]: [`choose_level`], [`render`] (a view to a grid of codes) and [`LiveDetail`] (the detail of a short view,
//!   computed from the file).
//!
//! **Layout of a level.** A level is a family ([`Family::Band`]: at most [`BAND_COLS_MAX`] columns from the time step
//! `2^3` rows; [`Family::Detail`]: at most [`DETAIL_COLS_MAX`] columns from `2^6` rows) and the exponent `a` of the
//! number of base rows (rows of [`WideSpectrum`](crate::spectrum::WideSpectrum), hop `N/4`) in a cell. A cell has two
//! planes: the mean power of its base rows and the maximum (frequency: always the maximum of the bins of a column, so a
//! narrow CW tone keeps its level). The last cell of a level may be made of fewer rows (the mean is over the rows there are).
//! Both planes are `u8`: `code = round((dB - offset_db) * 2)` clamped to 1..=255, code 0 = no power at all (a gap).

use crate::error::IqError;
use crate::iqfile::IqMeta;
use crate::scan::usable_from_filter;
use crate::spectrum::{fft_len, USABLE_FRACTION};
use crate::stats::FileStats;
use serde::{Deserialize, Serialize};

pub mod build;
pub mod store;
pub mod view;

pub use build::{build, PyramidBuild, Step};
pub use store::{prune_cache, CacheKey, DirStore, MemStore, Opened, TileStore};
pub use view::{choose_level, render, Choice, Grid, LiveDetail, View};

/// Version of the index format and of the ladder; another version is never read, the index is rebuilt.
pub const FORMAT_VERSION: u32 = 1;
/// Rows of a tile.
pub const TILE_ROWS: usize = 64;
/// Columns of a tile.
pub const TILE_COLS: usize = 1024;
/// Columns of the [`Family::Band`] levels (fewer when `N/4` is smaller).
pub const BAND_COLS_MAX: usize = 2048;
/// Columns of the [`Family::Detail`] levels (fewer when `N` is smaller).
pub const DETAIL_COLS_MAX: usize = 16384;
/// Exponent of the first [`Family::Band`] level (8 base rows per cell).
pub const BAND_FIRST_EXP: u32 = 3;
/// Exponent of the first [`Family::Detail`] level (64 base rows per cell).
pub const DETAIL_FIRST_EXP: u32 = 6;
/// Step of the quantization, dB.
pub const DB_STEP: f32 = 0.5;
/// The offset of the codes is this far below the median level of the first rows, dB.
pub const OFFSET_BELOW_FLOOR_DB: f32 = 40.0;
/// Offset of a file with no signal, dB.
pub const EMPTY_OFFSET_DB: f32 = -200.0;
/// Longest view that [`choose_level`] answers with [`Choice::Live`] (the detail computed from the file), seconds.
pub const LIVE_MAX_S: f64 = 120.0;
/// Largest index of one file, bytes; a longer file starts its levels coarser (see [`plan_levels`]).
pub const INDEX_MAX_BYTES: u64 = 1 << 30;
/// Largest total size of the indexes in the cache of the program, bytes (the least recently used are removed past it).
pub const CACHE_MAX_BYTES: u64 = 2 << 30;
/// Largest metadata file of an index, bytes.
pub const META_MAX_BYTES: u64 = 1 << 20;
/// Half-width of the window that smooths the levels of the rows, seconds.
pub const LEVEL_SMOOTH_S: f64 = 15.0;
/// Most pixels of a view in one direction.
pub const MAX_VIEW_PX: usize = 4096;
/// Bytes of one [`RowLevels`] in a tile.
pub const ROW_LEVELS_BYTES: usize = 16;
/// The offset of the codes lies within this many dB of zero (what [`PyramidMeta::check`] accepts).
pub const OFFSET_LIMIT_DB: f32 = 400.0;
/// Leading padding (zeros) is looked for in this many seconds at the start of the file; a file that is all zeros for that
/// long gets the offset of a file with no signal.
pub const OFFSET_PAD_SCAN_S: f64 = 300.0;
/// Rows of the start of the file that set the offset of the codes.
pub const OFFSET_ROWS: usize = 32;
/// The offset is looked for in this many seconds after the leading padding, at most.
pub const OFFSET_SCAN_S: f64 = 60.0;

/// The two ladders of levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Family {
    /// Few columns (at most [`BAND_COLS_MAX`]), fine in time: whole-band views.
    Band,
    /// Many columns (at most [`DETAIL_COLS_MAX`]), coarser in time: narrow bands over a long time.
    Detail,
}

/// The two planes of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Plane {
    /// Mean power of the base rows of the cell.
    Mean,
    /// Maximum power of the base rows of the cell.
    Peak,
}

impl Plane {
    /// Index into the pair arrays ([`RowLevels`]): 0 mean, 1 peak.
    pub fn index(self) -> usize {
        match self {
            Plane::Mean => 0,
            Plane::Peak => 1,
        }
    }
}

/// A level: the family and the exponent of the base rows per cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LevelId {
    /// The ladder.
    pub family: Family,
    /// A cell is `2^time_exp` base rows.
    pub time_exp: u32,
}

impl LevelId {
    /// Short name (`P3`, `S6`), used in file names.
    pub fn name(&self) -> String {
        let f = match self.family {
            Family::Band => 'P',
            Family::Detail => 'S',
        };
        format!("{f}{}", self.time_exp)
    }
}

/// The size of a level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LevelInfo {
    /// Which level.
    pub id: LevelId,
    /// Rows (cells in time).
    pub rows: u64,
    /// Columns (cells in frequency).
    pub cols: usize,
    /// Seconds in a row.
    pub row_s: f64,
    /// Hz in a column.
    pub col_hz: f64,
    /// Bins of the base row in a column.
    pub bins_per_col: usize,
}

impl LevelInfo {
    /// Tile rows of the level.
    pub fn tile_rows(&self) -> u64 {
        self.rows.div_ceil(TILE_ROWS as u64)
    }

    /// Tile columns of the level.
    pub fn tile_cols(&self) -> u32 {
        self.cols.div_ceil(TILE_COLS) as u32
    }

    /// Rows and columns of the tile `(tile_row, tile_col)`, or `None` when the tile is outside the level.
    pub fn tile_dims(&self, tile_row: u64, tile_col: u32) -> Option<(usize, usize)> {
        if tile_row >= self.tile_rows() || tile_col >= self.tile_cols() {
            return None;
        }
        let rows = (self.rows - tile_row * TILE_ROWS as u64).min(TILE_ROWS as u64) as usize;
        let cols = (self.cols - tile_col as usize * TILE_COLS).min(TILE_COLS);
        Some((rows, cols))
    }
}

/// The geometry of the file the pyramid describes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    /// Frames per second.
    pub sample_rate: u32,
    /// FFT length of a base row.
    pub n: usize,
    /// Frames between base rows (`n/4`).
    pub hop: usize,
    /// Frames of the file.
    pub frames: u64,
    /// Base rows of the file: `(frames - n) / hop + 1`.
    pub base_rows: u64,
    /// Centre frequency of the file, Hz.
    pub center_hz: Option<f64>,
    /// UTC of the first frame, Unix seconds.
    pub start_unix: Option<f64>,
    /// Half of the usable band, Hz (the `filter` attribute or `0.48 fs`).
    pub usable_hz: f64,
}

impl Geometry {
    /// The geometry of a file; an error when the rate is outside 1000..2000000 Hz or the file is shorter than one FFT.
    pub fn from_meta(meta: &IqMeta) -> Result<Geometry, IqError> {
        let n = fft_len(meta.sample_rate)?;
        if meta.frames < n as u64 {
            return Err(IqError::Invalid(format!(
                "the file has {} frames, less than one FFT of {n}",
                meta.frames
            )));
        }
        let fs = f64::from(meta.sample_rate);
        let hop = n / 4;
        Ok(Geometry {
            sample_rate: meta.sample_rate,
            n,
            hop,
            frames: meta.frames,
            base_rows: (meta.frames - n as u64) / hop as u64 + 1,
            center_hz: meta.center_hz,
            start_unix: meta.start_unix,
            usable_hz: usable_from_filter(meta).unwrap_or(USABLE_FRACTION * fs),
        })
    }

    /// Frequency of the lower edge of column 0, Hz: bin `j` of a row is centred on `(j - n/2) · fs/n`, so the first bin
    /// reaches half a bin below `-fs/2`; column `c` covers `origin + c · col_hz` up to the next column.
    pub fn grid_origin_hz(&self) -> f64 {
        let fs = f64::from(self.sample_rate);
        -fs / 2.0 - fs / self.n as f64 / 2.0
    }

    /// Seconds between base rows.
    pub fn base_row_s(&self) -> f64 {
        self.hop as f64 / f64::from(self.sample_rate)
    }

    /// Seconds from the start of the file to the start of the cell of base row 0 when a cell is centred on the centre of
    /// its FFT window: `(N − hop) / 2fs` (64 ms at 96 kHz). A base row `r` stands at the time of its window centre,
    /// `r · hop/fs + N/2fs`, and covers one hop around it, `[r · hop/fs + row_origin_s(), +hop/fs)`; a level row `k` of
    /// `2^a` base rows covers `[k · row_s + row_origin_s(), +row_s)`.
    pub fn row_origin_s(&self) -> f64 {
        (self.n - self.hop) as f64 / 2.0 / f64::from(self.sample_rate)
    }

    /// Checks that the numbers agree with each other (a metadata file is not trusted).
    pub fn check(&self) -> Result<(), IqError> {
        let bad = |m: &str| Err(IqError::Format(format!("index geometry: {m}")));
        let Ok(n) = fft_len(self.sample_rate) else {
            return bad("sample rate");
        };
        if self.n != n || self.hop != n / 4 || self.frames < n as u64 {
            return bad("FFT length");
        }
        if self.base_rows != (self.frames - n as u64) / self.hop as u64 + 1 {
            return bad("rows");
        }
        if !(self.usable_hz.is_finite()
            && self.usable_hz > 0.0
            && self.usable_hz <= f64::from(self.sample_rate))
        {
            return bad("usable band");
        }
        if self.center_hz.is_some_and(|c| !c.is_finite())
            || self.start_unix.is_some_and(|c| !c.is_finite())
        {
            return bad("centre or start");
        }
        Ok(())
    }
}

/// The columns of a level: `(columns, bins per column)`.
pub fn level_cols(geometry: &Geometry, family: Family) -> (usize, usize) {
    let cols = match family {
        Family::Band => BAND_COLS_MAX.min(geometry.n / 4),
        Family::Detail => DETAIL_COLS_MAX.min(geometry.n),
    };
    (cols, geometry.n / cols)
}

fn level_rows(base_rows: u64, exp: u32) -> u64 {
    base_rows.div_ceil(1u64 << exp)
}

fn family_levels(geometry: &Geometry, family: Family, first: u32) -> Vec<LevelInfo> {
    let (cols, bins) = level_cols(geometry, family);
    let fs = f64::from(geometry.sample_rate);
    let mut out = Vec::new();
    let mut a = first;
    loop {
        let rows = level_rows(geometry.base_rows, a);
        out.push(LevelInfo {
            id: LevelId {
                family,
                time_exp: a,
            },
            rows,
            cols,
            row_s: (1u64 << a) as f64 * geometry.hop as f64 / fs,
            col_hz: bins as f64 * fs / geometry.n as f64,
            bins_per_col: bins,
        });
        if rows <= 1 || a >= 62 {
            break;
        }
        a += 1;
    }
    out
}

/// Bytes of the tiles of a list of levels (codes of both planes and the levels of the rows; the checksums are extra).
pub fn index_bytes(levels: &[LevelInfo]) -> u64 {
    levels
        .iter()
        .map(|l| {
            l.rows
                .saturating_mul(l.cols as u64)
                .saturating_mul(2)
                .saturating_add(l.rows.saturating_mul(ROW_LEVELS_BYTES as u64))
        })
        .fold(0u64, u64::saturating_add)
}

/// The levels of a file, from its geometry alone (so they are the same for every build and every reader): the Band
/// levels from `2^3` rows and the Detail levels from `2^6` rows, up to the level of one row. When the tiles would be
/// longer than [`INDEX_MAX_BYTES`], the first level of both families moves up by one until they fit.
pub fn plan_levels(geometry: &Geometry) -> Vec<LevelInfo> {
    let mut shift = 0;
    loop {
        let mut v = family_levels(geometry, Family::Band, BAND_FIRST_EXP + shift);
        v.extend(family_levels(
            geometry,
            Family::Detail,
            DETAIL_FIRST_EXP + shift,
        ));
        let more = v.iter().any(|l| l.rows > 1);
        if index_bytes(&v) <= INDEX_MAX_BYTES || !more || shift >= 40 {
            return v;
        }
        shift += 1;
    }
}

/// Columns of a level that lie in the usable band.
pub fn usable_cols(geometry: &Geometry, info: &LevelInfo) -> std::ops::Range<usize> {
    let origin = geometry.grid_origin_hz();
    let centre = |c: usize| origin + (c as f64 + 0.5) * info.col_hz;
    let lo = (0..info.cols)
        .find(|&c| centre(c).abs() <= geometry.usable_hz)
        .unwrap_or(0);
    let hi = (0..info.cols)
        .rev()
        .find(|&c| centre(c).abs() <= geometry.usable_hz)
        .map_or(0, |c| c + 1);
    lo..hi.max(lo)
}

/// Noise and peak level of a stored row, dB, for `[Mean, Peak]`: the median of the columns of the usable band and their
/// 99th percentile. The renderer smooths them over [`LEVEL_SMOOTH_S`] so that the colours do not depend on the level that
/// is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RowLevels {
    /// Median level of the row, per plane.
    pub floor_db: [f32; 2],
    /// 99th percentile of the row, per plane.
    pub peak_db: [f32; 2],
}

/// A tile: `rows × cols` cells of both planes.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// The level.
    pub level: LevelId,
    /// Tile row.
    pub tile_row: u64,
    /// Tile column.
    pub tile_col: u32,
    /// Rows in the tile (at most [`TILE_ROWS`]).
    pub rows: usize,
    /// Columns in the tile (at most [`TILE_COLS`]).
    pub cols: usize,
    /// Codes of the mean plane, row by row.
    pub mean: Vec<u8>,
    /// Codes of the peak plane, row by row.
    pub peak: Vec<u8>,
    /// Levels of the rows; only the tiles of tile column 0 carry them (the others have none).
    pub levels: Vec<RowLevels>,
}

impl Tile {
    /// Code of a cell of a plane (`row`, `col` inside the tile).
    pub fn code(&self, plane: Plane, row: usize, col: usize) -> u8 {
        let v = match plane {
            Plane::Mean => &self.mean,
            Plane::Peak => &self.peak,
        };
        v.get(row * self.cols + col).copied().unwrap_or(0)
    }

    /// Bytes of the tile body (both planes and the levels of the rows), without the checksum.
    pub fn body_len(rows: usize, cols: usize, with_levels: bool) -> usize {
        rows * cols * 2
            + if with_levels {
                rows * ROW_LEVELS_BYTES
            } else {
                0
            }
    }

    /// The tile body as bytes: mean plane, peak plane, then the levels (little-endian `f32`).
    pub fn body(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(Self::body_len(
            self.rows,
            self.cols,
            !self.levels.is_empty(),
        ));
        b.extend_from_slice(&self.mean);
        b.extend_from_slice(&self.peak);
        for l in &self.levels {
            for v in l.floor_db.iter().chain(l.peak_db.iter()) {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b
    }

    /// The tile from its body; the sizes must agree exactly (an error, not a panic, for a body of another length).
    pub fn from_body(
        level: LevelId,
        tile_row: u64,
        tile_col: u32,
        rows: usize,
        cols: usize,
        body: &[u8],
    ) -> Result<Tile, IqError> {
        let with = tile_col == 0;
        if rows == 0
            || cols == 0
            || rows > TILE_ROWS
            || cols > TILE_COLS
            || body.len() != Self::body_len(rows, cols, with)
        {
            return Err(IqError::Format("tile of the wrong size".into()));
        }
        let plane = rows * cols;
        let mut levels = Vec::new();
        if with {
            for r in body[2 * plane..].as_chunks::<ROW_LEVELS_BYTES>().0 {
                let f = |i: usize| {
                    f32::from_le_bytes([r[4 * i], r[4 * i + 1], r[4 * i + 2], r[4 * i + 3]])
                };
                levels.push(RowLevels {
                    floor_db: [f(0), f(1)],
                    peak_db: [f(2), f(3)],
                });
            }
        }
        Ok(Tile {
            level,
            tile_row,
            tile_col,
            rows,
            cols,
            mean: body[..plane].to_vec(),
            peak: body[plane..2 * plane].to_vec(),
            levels,
        })
    }
}

/// What a pyramid is: its geometry, the offset of its codes, its levels and the statistics of the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PyramidMeta {
    /// [`FORMAT_VERSION`].
    pub version: u32,
    /// The file.
    pub geometry: Geometry,
    /// Level of code 0 (the code of a level `L` dB is `(L - offset_db) * 2`), dB.
    pub offset_db: f32,
    /// The levels, [`Family::Band`] first.
    pub levels: Vec<LevelInfo>,
    /// Statistics of the file (zero runs, gaps, levels), from the same pass.
    pub stats: FileStats,
    /// All rows are in; an interrupted build is not complete.
    pub complete: bool,
}

impl PyramidMeta {
    /// The level `id`, if the pyramid has it.
    pub fn level(&self, id: LevelId) -> Option<&LevelInfo> {
        self.levels.iter().find(|l| l.id == id)
    }

    /// Seconds of the file that the finest level has in the index.
    pub fn rows_ready_s(&self) -> f64 {
        self.levels
            .iter()
            .map(|l| l.rows as f64 * l.row_s)
            .fold(0.0, f64::max)
            .min(self.geometry.frames as f64 / f64::from(self.geometry.sample_rate))
    }

    /// Checks a metadata that came from outside against the rules that build it: the same version, a consistent geometry
    /// and the levels of [`plan_levels`] (a complete index has all their rows). Nothing in the numbers can ask for more than
    /// the plan allows.
    pub fn check(&self) -> Result<(), IqError> {
        if self.version != FORMAT_VERSION {
            return Err(IqError::Format(format!(
                "index version {} (this program reads {FORMAT_VERSION})",
                self.version
            )));
        }
        self.geometry.check()?;
        let plan = plan_levels(&self.geometry);
        if self.complete {
            if self.levels != plan {
                return Err(IqError::Format("index levels do not match the file".into()));
            }
        } else if self.levels.len() != plan.len()
            || self
                .levels
                .iter()
                .zip(&plan)
                .any(|(a, b)| a.id != b.id || a.cols != b.cols || a.rows > b.rows)
        {
            return Err(IqError::Format("index levels do not match the file".into()));
        }
        if !self.offset_db.is_finite()
            || !(-OFFSET_LIMIT_DB..=OFFSET_LIMIT_DB).contains(&self.offset_db)
        {
            return Err(IqError::Format("index offset".into()));
        }
        // the sizes of the levels are what the plan says they are (a complete index also has all the rows)
        if self.levels.iter().zip(&plan).any(|(a, b)| {
            a.row_s != b.row_s || a.col_hz != b.col_hz || a.bins_per_col != b.bins_per_col
        }) {
            return Err(IqError::Format("index levels do not match the file".into()));
        }
        Ok(())
    }
}

/// Makes the frames of a file safe for the spectra: a frame with a sample that is not finite (a float file can hold NaN
/// and infinities) becomes a frame of zeros, a gap, so that one bad sample does not poison the means of a whole row.
pub(crate) fn sanitize_frames(frames: &mut [(f32, f32)]) {
    for f in frames {
        if !(f.0.is_finite() && f.1.is_finite()) {
            *f = (0.0, 0.0);
        }
    }
}

/// The code of a level (dB): `round((db - offset) / 0.5)` in 1..=255; code 0 is only for no power at all (`db` = −∞).
pub fn db_to_code(offset_db: f32, db: f64) -> u8 {
    if db == f64::NEG_INFINITY || db.is_nan() {
        return 0;
    }
    let c = ((db - f64::from(offset_db)) / f64::from(DB_STEP)).round();
    c.clamp(1.0, 255.0) as u8
}

/// The level of a code, dB ([`f32::NEG_INFINITY`] for code 0).
pub fn code_to_db(offset_db: f32, code: u8) -> f32 {
    if code == 0 {
        f32::NEG_INFINITY
    } else {
        offset_db + f32::from(code) * DB_STEP
    }
}

/// FNV-1a 64-bit hash (the checksum of tiles and metadata, and the key of a file: recognition, not security).
pub fn fnv64(data: &[u8]) -> u64 {
    fnv64_update(0xcbf2_9ce4_8422_2325, data)
}

/// Continues an FNV-1a hash with more bytes.
pub fn fnv64_update(mut h: u64, data: &[u8]) -> u64 {
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Median and 99th percentile of the values of a row, dB (zero-power cells are not in `db`); `(-200, -200)` for none.
pub(crate) fn median_and_p99(db: &mut [f32]) -> (f32, f32) {
    if db.is_empty() {
        return (-200.0, -200.0);
    }
    let n = db.len();
    let p99 = ((n as f64 * 0.99).ceil() as usize).clamp(1, n) - 1;
    let (_, hi, _) = db.select_nth_unstable_by(p99, f32::total_cmp);
    let hi = *hi;
    let mid = n / 2;
    let (_, m, _) = db.select_nth_unstable_by(mid, f32::total_cmp);
    (*m, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom(rate: u32, frames: u64) -> Geometry {
        let n = fft_len(rate).unwrap();
        Geometry {
            sample_rate: rate,
            n,
            hop: n / 4,
            frames,
            base_rows: (frames - n as u64) / (n as u64 / 4) + 1,
            center_hz: Some(7_048_000.0),
            start_unix: None,
            usable_hz: 0.48 * f64::from(rate),
        }
    }

    #[test]
    fn the_ladder_of_one_hour_at_96_khz_is_the_one_of_the_plan() {
        let g = geom(96_000, 96_000 * 3600);
        assert_eq!((g.n, g.hop), (16384, 4096));
        let v = plan_levels(&g);
        let band: Vec<_> = v.iter().filter(|l| l.id.family == Family::Band).collect();
        let detail: Vec<_> = v.iter().filter(|l| l.id.family == Family::Detail).collect();
        // 84 375 base rows: the plan counted the levels whose cells are all whole (P a = 3..16); here the last cell of a
        // level may be partial, so the file is covered to its end and the level of one row is a = 17
        assert_eq!(band.len(), 15, "P a = 3..17");
        assert_eq!(detail.len(), 12, "S a = 6..17");
        assert_eq!(band[0].id.time_exp, 3);
        assert_eq!(band[0].cols, 2048);
        assert!((band[0].row_s - 0.3413).abs() < 1e-3);
        assert!((band[0].col_hz - 46.875).abs() < 1e-9);
        assert_eq!(detail[0].cols, 16384);
        assert!((detail[0].row_s - 2.7307).abs() < 1e-3);
        assert!((detail[0].col_hz - 5.859375).abs() < 1e-9);
        assert_eq!(v.last().unwrap().rows, 1);
        // 173 MB per hour (plan, 2.3): the sum of the tiles
        let mb = index_bytes(&v) as f64 / 1e6;
        assert!((165.0..185.0).contains(&mb), "{mb}");
    }

    #[test]
    fn small_files_and_rates_have_fewer_columns_and_a_long_file_starts_coarser() {
        let g = geom(32_000, 32_000 * 570);
        assert_eq!(
            (
                g.n,
                level_cols(&g, Family::Band),
                level_cols(&g, Family::Detail)
            ),
            (4096, (1024, 4), (4096, 1))
        );
        // two weeks at 2 MS/s: the plan shifts the first levels up until the index fits
        let big = geom(2_000_000, 2_000_000 * 3600 * 24 * 14);
        let v = plan_levels(&big);
        assert!(index_bytes(&v) <= INDEX_MAX_BYTES);
        assert!(v[0].id.time_exp > BAND_FIRST_EXP);
        // 2 MHz: 262144 bins, 16 per Detail column
        assert_eq!(level_cols(&big, Family::Detail), (16384, 16));
        // the rule depends on the geometry alone
        assert_eq!(plan_levels(&big), v);
    }

    #[test]
    fn geometry_refuses_short_files_and_inconsistent_numbers() {
        let mut g = geom(96_000, 96_000 * 10);
        g.check().unwrap();
        g.base_rows += 1;
        assert!(g.check().is_err());
        let mut g = geom(96_000, 96_000 * 10);
        g.usable_hz = f64::NAN;
        assert!(g.check().is_err());
        let mut g = geom(96_000, 96_000 * 10);
        g.n = 8192;
        assert!(g.check().is_err());
    }

    #[test]
    fn tile_dims_follow_the_level() {
        let g = geom(96_000, 96_000 * 100);
        let v = plan_levels(&g);
        let l = &v[0];
        assert_eq!(l.tile_cols(), 2);
        let (r, c) = l.tile_dims(0, 1).unwrap();
        assert_eq!((r, c), (TILE_ROWS.min(l.rows as usize), 1024));
        assert!(l.tile_dims(l.tile_rows(), 0).is_none());
        assert!(l.tile_dims(0, 2).is_none());
    }

    #[test]
    fn codes_round_trip_within_a_quarter_db() {
        for db in [-120.0f64, -100.3, -60.0, -59.74, -10.0] {
            let off = -130.0f32;
            let c = db_to_code(off, db);
            let back = f64::from(code_to_db(off, c));
            assert!((back - db).abs() <= 0.25 + 1e-6, "{db} {back}");
        }
        assert_eq!(db_to_code(-100.0, f64::NEG_INFINITY), 0);
        assert_eq!(code_to_db(-100.0, 0), f32::NEG_INFINITY);
        assert_eq!(db_to_code(-100.0, -300.0), 1, "clamped, never the gap code");
        assert_eq!(db_to_code(-100.0, 500.0), 255);
    }

    #[test]
    fn tile_bodies_round_trip_and_refuse_wrong_sizes() {
        let id = LevelId {
            family: Family::Band,
            time_exp: 3,
        };
        let t = Tile {
            level: id,
            tile_row: 2,
            tile_col: 0,
            rows: 2,
            cols: 3,
            mean: vec![1, 2, 3, 4, 5, 6],
            peak: vec![7, 8, 9, 10, 11, 12],
            levels: vec![
                RowLevels {
                    floor_db: [-90.5, -80.25],
                    peak_db: [-60.0, -50.0],
                };
                2
            ],
        };
        let b = t.body();
        assert_eq!(b.len(), Tile::body_len(2, 3, true));
        assert_eq!(Tile::from_body(id, 2, 0, 2, 3, &b).unwrap(), t);
        assert!(Tile::from_body(id, 2, 0, 2, 3, &b[1..]).is_err());
        assert!(Tile::from_body(id, 2, 0, 0, 3, &b).is_err());
        assert!(Tile::from_body(id, 2, 0, 2, TILE_COLS + 1, &b).is_err());
        assert_eq!(t.code(Plane::Peak, 1, 2), 12);
        assert_eq!(t.code(Plane::Mean, 9, 9), 0);
    }

    #[test]
    fn fnv_is_the_standard_one_and_percentiles_are_ordered() {
        assert_eq!(fnv64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv64_update(fnv64(b"ab"), b"c"), fnv64(b"abc"));
        let mut v: Vec<f32> = (0..200).map(|i| i as f32).collect();
        let (m, p) = median_and_p99(&mut v);
        assert_eq!(m, 100.0);
        assert_eq!(p, 197.0);
        assert_eq!(median_and_p99(&mut []), (-200.0, -200.0));
    }

    #[test]
    fn usable_columns_cut_the_edges() {
        let g = geom(96_000, 96_000 * 10);
        let v = plan_levels(&g);
        let r = usable_cols(&g, &v[0]);
        // 0.48 fs of 2048 columns: about 0.96 of them
        let frac = (r.end - r.start) as f64 / 2048.0;
        assert!((frac - 0.96).abs() < 0.01, "{frac}");
        assert!(r.start > 0 && r.end < 2048);
    }

    #[test]
    fn meta_check_refuses_other_versions_and_other_levels() {
        let g = geom(96_000, 96_000 * 100);
        let stats =
            crate::stats::StatsAccum::new(96_000, crate::iqfile::SampleFormat::S24).finish();
        let m = PyramidMeta {
            version: FORMAT_VERSION,
            levels: plan_levels(&g),
            geometry: g,
            offset_db: -120.0,
            stats,
            complete: true,
        };
        m.check().unwrap();
        let mut bad = m.clone();
        bad.version = 2;
        assert!(bad.check().is_err());
        let mut bad = m.clone();
        bad.levels[0].rows += 1;
        assert!(bad.check().is_err());
        let mut bad = m.clone();
        bad.levels.pop();
        assert!(bad.check().is_err());
        let mut bad = m.clone();
        bad.offset_db = f32::NAN;
        assert!(bad.check().is_err());
        // an interrupted build with the sizes of the levels changed
        for edit in [
            |l: &mut LevelInfo| l.row_s *= 2.0,
            |l: &mut LevelInfo| l.col_hz *= 2.0,
            |l: &mut LevelInfo| l.bins_per_col += 1,
        ] {
            let mut bad = m.clone();
            bad.complete = false;
            edit(&mut bad.levels[0]);
            assert!(bad.check().is_err());
        }
        assert!(m.level(m.levels[0].id).is_some());
        assert!(m.rows_ready_s() > 0.0);
    }
}
