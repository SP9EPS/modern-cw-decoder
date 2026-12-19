//! The pyramid build (T43.3b): one read of the file gives the statistics ([`StatsAccum`]) and the rows of every level,
//! step by step, with progress and cancellation.
//!
//! Every base row is computed by [`WideSpectrum`] (Hann window, `N` from the sample rate, hop `N/4`, power `|X|²/(Σw)²`),
//! reduced to the columns of the two families (the maximum of the bins of a column) and added to the first level of each
//! family; a completed cell is quantized, stored and merged into the next level of its family. The rows are computed on
//! `threads` threads (each a contiguous block of rows) and aggregated on one thread in the order of the rows, so the
//! result is bit for bit the same for any number of threads, any size of the steps and any source of the reader.

use super::*;
use crate::iqfile::IqReader;
use crate::progress::{Flow, Phase, Progress};
use crate::spectrum::WideSpectrum;
use crate::stats::{StatsAccum, ZERO_RUN_MIN};
use std::io::{Read, Seek};
use std::ops::Range;

/// Frames read at once (more for a long FFT, see [`PyramidBuild::step`]).
const READ_BLOCK: usize = 1 << 17;
/// Most threads that compute rows.
pub const MAX_THREADS: usize = 64;

/// What a call of [`PyramidBuild::step`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// More to do; the progress of the pass ([`Phase::Index`], frames read of all frames).
    More(Progress),
    /// The whole file is read; call [`PyramidBuild::finish`].
    Done,
}

/// A base row reduced to the columns of the two families.
struct Reduced {
    band: Vec<f32>,
    detail: Vec<f32>,
}

struct LevelState {
    info: LevelInfo,
    full: u64,
    sum: Vec<f64>,
    max: Vec<f32>,
    count: u64,
    emitted: u64,
    stored_rows: u64,
    tile_mean: Vec<u8>,
    tile_peak: Vec<u8>,
    tile_levels: Vec<RowLevels>,
    tile_row: u64,
    usable: Range<usize>,
}

impl LevelState {
    fn new(info: &LevelInfo, usable: Range<usize>) -> Self {
        LevelState {
            full: 1u64 << info.id.time_exp,
            sum: vec![0.0; info.cols],
            max: vec![0.0; info.cols],
            count: 0,
            emitted: 0,
            stored_rows: 0,
            tile_mean: Vec::new(),
            tile_peak: Vec::new(),
            tile_levels: Vec::new(),
            tile_row: 0,
            usable,
            info: info.clone(),
        }
    }
}

/// The build of a pyramid, driven by [`PyramidBuild::step`].
pub struct PyramidBuild<R: Read + Seek> {
    reader: IqReader<R>,
    geom: Geometry,
    plan: Vec<LevelInfo>,
    offset_db: f32,
    stats: StatsAccum,
    specs: Vec<WideSpectrum>,
    pend: Vec<(f32, f32)>,
    next_row: u64,
    fed: u64,
    read: u64,
    chains: [Vec<LevelState>; 2],
    scratch: Vec<(f32, f32)>,
}

/// `true` when a row starting at `start` (of `n` frames) touches one of the zero runs.
fn touches(runs: &[(u64, u64)], open: Option<(u64, u64)>, start: u64, n: u64) -> bool {
    runs.iter()
        .copied()
        .chain(open)
        .any(|(s, l)| s < start + n && s + l > start)
}

/// Frames of leading padding (as `stats::leading_pad_frames`) looked for in the first [`OFFSET_PAD_SCAN_S`] seconds only:
/// `None` when the file has nothing but zeros for that long (nothing to set an offset from, and no reason to read on
/// before the build has any progress to report).
fn leading_pad_capped<R: Read + Seek>(
    reader: &mut IqReader<R>,
    fs: f64,
) -> Result<Option<u64>, IqError> {
    reader.seek(0)?;
    let limit = (OFFSET_PAD_SCAN_S * fs) as u64;
    let mut buf: Vec<(f32, f32)> = Vec::with_capacity(READ_BLOCK);
    let mut zeros = 0u64;
    while zeros < limit {
        buf.clear();
        let want = READ_BLOCK.min((limit - zeros) as usize);
        if reader.read(&mut buf, want)? == 0 {
            break;
        }
        match buf.iter().position(|&(i, q)| i != 0.0 || q != 0.0) {
            Some(k) => {
                zeros += k as u64;
                return Ok(Some(if zeros >= ZERO_RUN_MIN { zeros } else { 0 }));
            }
            None => zeros += buf.len() as u64,
        }
    }
    // zeros to the end of the file (a short file) count as a padding as well, but there is no signal after it
    Ok(None)
}

/// The offset of the codes (dB): the median over the first [`OFFSET_ROWS`] rows after the leading padding, that are
/// not touched by a run of zeros, of the median level of their usable bins, less [`OFFSET_BELOW_FLOOR_DB`];
/// [`EMPTY_OFFSET_DB`] when there is no such row in [`OFFSET_SCAN_S`] seconds or the padding lasts [`OFFSET_PAD_SCAN_S`]
/// seconds or more. Reads at most [`OFFSET_PAD_SCAN_S`] + [`OFFSET_SCAN_S`] seconds of the file and leaves the reader
/// anywhere. Frames that are not finite count as zeros; the result is finite and within the limits of the metadata.
pub fn compute_offset<R: Read + Seek>(
    reader: &mut IqReader<R>,
    geom: &Geometry,
) -> Result<f32, IqError> {
    let fs = f64::from(geom.sample_rate);
    let Some(pad) = leading_pad_capped(reader, fs)? else {
        return Ok(EMPTY_OFFSET_DB);
    };
    let pad = pad.min(geom.frames);
    reader.seek(pad)?;
    let mut spec = WideSpectrum::new(geom.sample_rate)?;
    spec.restart(pad);
    let limit = (pad + (OFFSET_SCAN_S * fs) as u64).min(geom.frames);
    let bin_hz = spec.bin_hz();
    let half = geom.n / 2;
    let n = geom.n as u64;
    let in_band = |j: usize| ((j as f64 - half as f64) * bin_hz).abs() <= geom.usable_hz;
    let (mut lo, mut hi) = (geom.n, 0);
    for j in 0..geom.n {
        if in_band(j) {
            lo = lo.min(j);
            hi = hi.max(j + 1);
        }
    }
    let mut medians: Vec<f32> = Vec::new();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    let (mut run_start, mut run_len) = (0u64, 0u64);
    let mut pos = pad;
    let mut buf: Vec<(f32, f32)> = Vec::with_capacity(READ_BLOCK);
    let mut row_db: Vec<f32> = Vec::new();
    while medians.len() < OFFSET_ROWS && pos < limit {
        buf.clear();
        let want = READ_BLOCK.min((limit - pos) as usize);
        if reader.read(&mut buf, want)? == 0 {
            break;
        }
        sanitize_frames(&mut buf);
        for (k, &(i, q)) in buf.iter().enumerate() {
            if i == 0.0 && q == 0.0 {
                if run_len == 0 {
                    run_start = pos + k as u64;
                }
                run_len += 1;
            } else {
                if run_len >= ZERO_RUN_MIN {
                    runs.push((run_start, run_len));
                }
                run_len = 0;
            }
        }
        pos += buf.len() as u64;
        let open = (run_len >= ZERO_RUN_MIN).then_some((run_start, run_len));
        spec.process(&buf, &mut |start, row| {
            if medians.len() >= OFFSET_ROWS || touches(&runs, open, start, n) {
                return;
            }
            row_db.clear();
            row_db.extend(
                row[lo..hi]
                    .iter()
                    .filter(|&&p| p > 0.0 && p.is_finite())
                    .map(|&p| 10.0 * p.log10()),
            );
            if !row_db.is_empty() {
                medians.push(median_and_p99(&mut row_db).0);
            }
        });
        // a row that is not complete yet starts after `pos - n`: older runs cannot touch it
        runs.retain(|&(s, l)| s + l + n > pos);
    }
    if medians.is_empty() {
        return Ok(EMPTY_OFFSET_DB);
    }
    medians.sort_by(f32::total_cmp);
    Ok((medians[medians.len() / 2] - OFFSET_BELOW_FLOOR_DB)
        .clamp(-OFFSET_LIMIT_DB, OFFSET_LIMIT_DB))
}

fn reduce(power: &[f32], band_bins: usize, detail_bins: usize) -> Reduced {
    // a power that is not finite (a huge finite sample overflows the square) counts as no power
    let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
    let fold = |bins: usize| -> Vec<f32> {
        if bins == 1 {
            power.iter().map(|&v| fin(v)).collect()
        } else {
            power
                .chunks_exact(bins)
                .map(|c| c.iter().fold(0.0f32, |a, &v| a.max(fin(v))))
                .collect()
        }
    };
    Reduced {
        band: fold(band_bins),
        detail: fold(detail_bins),
    }
}

/// The rows of a block of frames as [`Reduced`] rows (one spectrum analyser per call).
fn rows_of(
    spec: &mut WideSpectrum,
    frames: &[(f32, f32)],
    first_frame: u64,
    bins: (usize, usize),
) -> Vec<Reduced> {
    let mut out = Vec::new();
    spec.restart(first_frame);
    spec.process(frames, &mut |_, row| out.push(reduce(row, bins.0, bins.1)));
    out
}

impl<R: Read + Seek> PyramidBuild<R> {
    /// Starts the build of the file in `reader` with `threads` threads for the FFTs (0 and 1: no thread is spawned).
    /// Reads the first seconds of the file to set the offset of the codes ([`compute_offset`]).
    pub fn new(mut reader: IqReader<R>, threads: usize) -> Result<Self, IqError> {
        let meta = reader.meta().clone();
        let geom = Geometry::from_meta(&meta)?;
        let plan = plan_levels(&geom);
        let offset_db = compute_offset(&mut reader, &geom)?;
        reader.seek(0)?;
        let threads = threads.clamp(1, MAX_THREADS);
        let specs = (0..threads)
            .map(|_| WideSpectrum::new(geom.sample_rate))
            .collect::<Result<Vec<_>, _>>()?;
        let chain = |family: Family| -> Vec<LevelState> {
            plan.iter()
                .filter(|l| l.id.family == family)
                .map(|l| LevelState::new(l, usable_cols(&geom, l)))
                .collect()
        };
        Ok(PyramidBuild {
            stats: StatsAccum::new(meta.sample_rate, meta.format),
            chains: [chain(Family::Band), chain(Family::Detail)],
            reader,
            geom,
            plan,
            offset_db,
            specs,
            pend: Vec::new(),
            next_row: 0,
            fed: 0,
            read: 0,
            scratch: Vec::new(),
        })
    }

    /// The geometry of the file.
    pub fn geometry(&self) -> &Geometry {
        &self.geom
    }

    /// The offset of the codes, dB.
    pub fn offset_db(&self) -> f32 {
        self.offset_db
    }

    /// Frames read so far.
    pub fn frames_read(&self) -> u64 {
        self.read
    }

    /// The progress of the pass.
    pub fn progress(&self) -> Progress {
        Progress {
            phase: Phase::Index,
            done: self.read,
            total: self.geom.frames,
        }
    }

    /// Reads up to `max_frames` (at least 1) frames, computes the rows they complete and stores the tiles that are
    /// full. The result does not depend on `max_frames`.
    pub fn step(&mut self, store: &mut dyn TileStore, max_frames: u64) -> Result<Step, IqError> {
        let total = self.geom.frames;
        if self.read >= total {
            return Ok(Step::Done);
        }
        let chunk = READ_BLOCK.max(2 * self.geom.n);
        let mut left = max_frames.max(1).min(total - self.read);
        while left > 0 {
            let want = (left as usize).min(chunk);
            self.scratch.clear();
            let n = self.reader.read(&mut self.scratch, want)?;
            if n == 0 {
                return Err(IqError::Format(
                    "the file ended before its last frame".into(),
                ));
            }
            sanitize_frames(&mut self.scratch);
            self.stats.push(&self.scratch);
            if self.next_row < self.geom.base_rows {
                self.pend.extend_from_slice(&self.scratch);
            }
            self.read += n as u64;
            left -= n as u64;
            self.compute_rows(store)?;
        }
        Ok(if self.read >= total {
            Step::Done
        } else {
            Step::More(self.progress())
        })
    }

    fn compute_rows(&mut self, store: &mut dyn TileStore) -> Result<(), IqError> {
        let (n, hop) = (self.geom.n, self.geom.hop);
        if self.pend.len() < n {
            return Ok(());
        }
        let avail = ((self.pend.len() - n) / hop + 1) as u64;
        let rows = avail.min(self.geom.base_rows - self.next_row) as usize;
        if rows == 0 {
            self.pend.clear();
            return Ok(());
        }
        let bins = (
            self.chains[0][0].info.bins_per_col,
            self.chains[1][0].info.bins_per_col,
        );
        let first = self.next_row * hop as u64;
        let t = self.specs.len().min(rows);
        let per = rows.div_ceil(t);
        let ranges: Vec<(usize, usize)> = (0..t)
            .map(|i| (i * per, ((i + 1) * per).min(rows)))
            .filter(|&(a, b)| a < b)
            .collect();
        let pend = &self.pend;
        let slice = |a: usize, b: usize| &pend[a * hop..(b - 1) * hop + n];
        let blocks: Vec<Vec<Reduced>> = if ranges.len() <= 1 {
            vec![rows_of(&mut self.specs[0], slice(0, rows), first, bins)]
        } else {
            let results = std::thread::scope(|sc| {
                let mut handles = Vec::new();
                for (spec, &(a, b)) in self.specs.iter_mut().zip(&ranges) {
                    let frames = slice(a, b);
                    let start = first + (a * hop) as u64;
                    let h = std::thread::Builder::new()
                        .spawn_scoped(sc, move || rows_of(spec, frames, start, bins))
                        .map_err(|e| IqError::io("starting a thread of the pyramid build", e))?;
                    handles.push(h);
                }
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().map_err(|_| {
                            IqError::Invalid("a thread of the pyramid build failed".into())
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()
            })?;
            results
        };
        for r in blocks.into_iter().flatten() {
            self.feed(store, &r)?;
        }
        self.next_row += rows as u64;
        self.pend.drain(..rows * hop);
        if self.next_row >= self.geom.base_rows {
            self.pend.clear();
        }
        Ok(())
    }

    fn feed(&mut self, store: &mut dyn TileStore, r: &Reduced) -> Result<(), IqError> {
        for (ci, row) in [(0usize, &r.band), (1usize, &r.detail)] {
            let st = &mut self.chains[ci][0];
            for ((s, m), &v) in st.sum.iter_mut().zip(st.max.iter_mut()).zip(row) {
                *s += f64::from(v);
                if v > *m {
                    *m = v;
                }
            }
            st.count += 1;
            if st.count == st.full {
                self.complete(store, ci, 0)?;
            }
        }
        self.fed += 1;
        if self.fed == self.geom.base_rows {
            for ci in 0..2 {
                for k in 0..self.chains[ci].len() {
                    if self.chains[ci][k].count > 0 {
                        self.complete(store, ci, k)?;
                    }
                }
                for k in 0..self.chains[ci].len() {
                    self.put_tile_row(store, ci, k)?;
                }
            }
        }
        Ok(())
    }

    /// Completes the pending cell of level `k` of chain `ci` and everything above that it completes.
    fn complete(
        &mut self,
        store: &mut dyn TileStore,
        ci: usize,
        mut k: usize,
    ) -> Result<(), IqError> {
        loop {
            self.emit(store, ci, k)?;
            let (lo, hi) = self.chains[ci].split_at_mut(k + 1);
            let Some(next) = hi.first_mut() else {
                return Ok(());
            };
            let cur = &mut lo[k];
            for ((ns, nm), (cs, cm)) in next
                .sum
                .iter_mut()
                .zip(next.max.iter_mut())
                .zip(cur.sum.iter().zip(cur.max.iter()))
            {
                *ns += *cs;
                if *cm > *nm {
                    *nm = *cm;
                }
            }
            next.count += cur.count;
            cur.sum.iter_mut().for_each(|v| *v = 0.0);
            cur.max.iter_mut().for_each(|v| *v = 0.0);
            cur.count = 0;
            if next.count == next.full {
                k += 1;
            } else {
                return Ok(());
            }
        }
    }

    /// Quantizes the pending cell row of a level into its tile buffer (the sums stay for the merge into the next level).
    fn emit(&mut self, store: &mut dyn TileStore, ci: usize, k: usize) -> Result<(), IqError> {
        let off = self.offset_db;
        let st = &mut self.chains[ci][k];
        let count = st.count as f64;
        let cols = st.info.cols;
        let (mut mdb, mut pdb) = (Vec::new(), Vec::new());
        for c in 0..cols {
            let mean = st.sum[c] / count;
            let peak = f64::from(st.max[c]);
            let dm = if mean > 0.0 {
                10.0 * mean.log10()
            } else {
                f64::NEG_INFINITY
            };
            let dp = if peak > 0.0 {
                10.0 * peak.log10()
            } else {
                f64::NEG_INFINITY
            };
            st.tile_mean.push(db_to_code(off, dm));
            st.tile_peak.push(db_to_code(off, dp));
            if st.usable.contains(&c) {
                if dm.is_finite() {
                    mdb.push(dm as f32);
                }
                if dp.is_finite() {
                    pdb.push(dp as f32);
                }
            }
        }
        let (mf, mp) = median_and_p99(&mut mdb);
        let (pf, pp) = median_and_p99(&mut pdb);
        st.tile_levels.push(RowLevels {
            floor_db: [mf, pf],
            peak_db: [mp, pp],
        });
        st.emitted += 1;
        if st.tile_levels.len() == TILE_ROWS {
            self.put_tile_row(store, ci, k)?;
        }
        Ok(())
    }

    /// Stores the tiles of the rows in the tile buffer of a level (all columns) and empties the buffer.
    fn put_tile_row(
        &mut self,
        store: &mut dyn TileStore,
        ci: usize,
        k: usize,
    ) -> Result<(), IqError> {
        let st = &mut self.chains[ci][k];
        let rows = st.tile_levels.len();
        if rows == 0 {
            return Ok(());
        }
        let cols = st.info.cols;
        for tc in 0..st.info.tile_cols() {
            let c0 = tc as usize * TILE_COLS;
            let w = (cols - c0).min(TILE_COLS);
            let cut = |plane: &[u8]| -> Vec<u8> {
                (0..rows)
                    .flat_map(|r| plane[r * cols + c0..r * cols + c0 + w].iter().copied())
                    .collect()
            };
            store.put(Tile {
                level: st.info.id,
                tile_row: st.tile_row,
                tile_col: tc,
                rows,
                cols: w,
                mean: cut(&st.tile_mean),
                peak: cut(&st.tile_peak),
                levels: if tc == 0 {
                    st.tile_levels.clone()
                } else {
                    Vec::new()
                },
            })?;
        }
        st.stored_rows += rows as u64;
        st.tile_row += 1;
        st.tile_mean.clear();
        st.tile_peak.clear();
        st.tile_levels.clear();
        Ok(())
    }

    /// What is in the store now, as a pyramid that is not complete: the levels have the rows that are stored (whole tile
    /// rows), the statistics are those of the frames read so far. It can be drawn with [`render`] while the build goes on.
    pub fn snapshot(&self) -> PyramidMeta {
        let mut levels = self.plan.clone();
        for l in &mut levels {
            let ci = usize::from(l.id.family == Family::Detail);
            if let Some(st) = self.chains[ci].iter().find(|s| s.info.id == l.id) {
                l.rows = st.stored_rows;
            }
        }
        PyramidMeta {
            version: FORMAT_VERSION,
            geometry: self.geom.clone(),
            offset_db: self.offset_db,
            levels,
            stats: self.stats.clone().finish(),
            complete: false,
        }
    }

    /// Seconds of the file whose rows are in the store (finest level).
    pub fn rows_ready_s(&self) -> f64 {
        self.snapshot().rows_ready_s()
    }

    /// Ends a build that read the whole file: the metadata (complete) goes to the store; returns it with the statistics
    /// and the reader (positioned at the end).
    pub fn finish(
        self,
        store: &mut dyn TileStore,
    ) -> Result<(PyramidMeta, crate::stats::FileStats, IqReader<R>), IqError> {
        if self.read < self.geom.frames {
            return Err(IqError::Invalid(
                "the pyramid build has not read the whole file".into(),
            ));
        }
        let stats = self.stats.finish();
        for st in self.chains.iter().flatten() {
            if st.stored_rows != st.info.rows {
                return Err(IqError::Invalid(format!(
                    "level {} has {} rows of {}",
                    st.info.id.name(),
                    st.stored_rows,
                    st.info.rows
                )));
            }
        }
        let meta = PyramidMeta {
            version: FORMAT_VERSION,
            geometry: self.geom,
            offset_db: self.offset_db,
            levels: self.plan,
            stats: stats.clone(),
            complete: true,
        };
        store.finish(&meta)?;
        Ok((meta, stats, self.reader))
    }
}

/// Builds the pyramid of the file in `reader` into `store`: steps of about a million frames, `progress` after each
/// ([`Phase::Index`]); [`Flow::Cancel`] ends it with [`IqError::Cancelled`] (what is in the store stays, the index has no
/// metadata and so is not complete).
pub fn build<R: Read + Seek>(
    reader: IqReader<R>,
    threads: usize,
    store: &mut dyn TileStore,
    progress: &mut dyn FnMut(Progress) -> Flow,
) -> Result<(PyramidMeta, IqReader<R>), IqError> {
    let mut b = PyramidBuild::new(reader, threads)?;
    loop {
        match b.step(store, 1 << 20)? {
            Step::Done => break,
            Step::More(p) => {
                if progress(p) == Flow::Cancel {
                    return Err(IqError::Cancelled);
                }
            }
        }
    }
    progress(b.progress());
    let (meta, _, reader) = b.finish(store)?;
    Ok((meta, reader))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduce_takes_the_maximum_of_the_bins_of_a_column() {
        let p: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let r = reduce(&p, 4, 1);
        assert_eq!(r.band, vec![3.0, 7.0, 11.0, 15.0]);
        assert_eq!(r.detail, p);
    }

    #[test]
    fn touches_sees_overlaps_and_the_open_run() {
        let runs = vec![(100u64, 70u64)];
        assert!(touches(&runs, None, 0, 101));
        assert!(!touches(&runs, None, 0, 100));
        assert!(!touches(&runs, None, 170, 50));
        assert!(touches(&[], Some((10, 64)), 0, 11));
    }
}
