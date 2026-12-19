//! Views of a pyramid (T43.3b): which level draws a view ([`choose_level`]), the grid of codes of a view ([`render`]) and
//! the detail of a short view computed from the file ([`LiveDetail`]).
//!
//! A view is a rectangle `[t0, t1] × [f0, f1]` (seconds from the first frame; baseband Hz, the radio frequency is
//! `centre + f`) drawn on `px_time × px_freq` pixels; time and frequency are zoomed independently. A grid has row `y`
//! for time `t0 + y·(t1−t0)/px_time` (the earliest row first) and column `x` for the frequency from `f0` up; the editions
//! turn it to their orientation.
//!
//! **What a pixel is.** The pixel covers a range of source cells. In frequency the cells are combined by the maximum
//! (a narrow tone keeps its level); in time the peak plane by the maximum and the mean plane by the mean of the codes
//! (dB) of the rows that have power. A pixel inside one cell has the code of the cell; a pixel outside the file, or
//! in a gap, has code 0.
//!
//! **Time of a row.** A row stands at the time of the centre of its FFT window (`N/2fs`, 85 ms at 96 kHz), not of its
//! start: a base row covers one hop around that centre, from `r·hop/fs + `[`Geometry::row_origin_s`]` seconds, so the
//! picture is where the signal is in time and tracks laid on it (T43.4) meet it.

use super::*;
use crate::iqfile::IqReader;
use crate::spectrum::WideSpectrum;
use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::sync::Arc;

/// A rectangle of the file and the pixels it is drawn on.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// Start, seconds from the first frame.
    pub t0_s: f64,
    /// End, seconds.
    pub t1_s: f64,
    /// Lowest baseband frequency, Hz.
    pub f0_hz: f64,
    /// Highest baseband frequency, Hz.
    pub f1_hz: f64,
    /// Pixels in time.
    pub px_time: usize,
    /// Pixels in frequency.
    pub px_freq: usize,
    /// The plane that is drawn.
    pub plane: Plane,
}

impl View {
    /// Checks the numbers of a view (finite, in order, inside generous bounds, at most [`MAX_VIEW_PX`] pixels a side).
    pub fn check(&self) -> Result<(), IqError> {
        let ok = [self.t0_s, self.t1_s, self.f0_hz, self.f1_hz]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 1e9)
            && self.t1_s > self.t0_s
            && self.f1_hz > self.f0_hz
            && (self.t1_s - self.t0_s) >= 1e-3
            && (self.f1_hz - self.f0_hz) >= 1e-3
            && (1..=MAX_VIEW_PX).contains(&self.px_time)
            && (1..=MAX_VIEW_PX).contains(&self.px_freq);
        if ok {
            Ok(())
        } else {
            Err(IqError::Invalid("view out of range".into()))
        }
    }
}

/// How a view is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// From a stored level; `upscale` is how many times coarser than the pixels the level is, at least 1: up to 2 for a
    /// level that is fine enough, more for the best level there is when none is.
    Stored {
        /// The level.
        level: LevelId,
        /// 1 or more.
        upscale: f32,
    },
    /// No stored level is fine enough and the view is short ([`LIVE_MAX_S`]): the detail is computed from the file
    /// ([`LiveDetail`]).
    Live,
}

/// The grid of a view.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// Pixels in frequency (columns).
    pub w: usize,
    /// Pixels in time (rows).
    pub h: usize,
    /// Codes (0 = no power, else `offset + code/2` dB), `h` rows of `w`.
    pub codes: Vec<u8>,
    /// Noise level of every row, dB, smoothed over [`LEVEL_SMOOTH_S`] (median of the usable band).
    pub floor_db: Vec<f32>,
    /// Peak level of every row, dB, smoothed (99th percentile of the usable band).
    pub peak_db: Vec<f32>,
    /// `false` when the grid is not as fine as the view asks (a stored level shows while [`Choice::Live`] is wanted).
    pub exact: bool,
    /// What was chosen for the view.
    pub level: Choice,
}

fn cells(l: &LevelInfo, view: &View) -> f64 {
    ((view.t1_s - view.t0_s) / l.row_s).max(1.0) * ((view.f1_hz - view.f0_hz) / l.col_hz).max(1.0)
}

fn ratio(l: &LevelInfo, view: &View) -> f64 {
    let need_row = (view.t1_s - view.t0_s) / view.px_time as f64;
    let need_col = (view.f1_hz - view.f0_hz) / view.px_freq as f64;
    (l.row_s / need_row).max(l.col_hz / need_col)
}

/// The best stored level for a view and how coarse it is (`ratio` ≤ 2 means fine enough).
fn best_level(meta: &PyramidMeta, view: &View) -> Option<(LevelId, f64, bool)> {
    let have: Vec<&LevelInfo> = meta.levels.iter().filter(|l| l.rows > 0).collect();
    let fine: Option<&&LevelInfo> = have
        .iter()
        .filter(|l| ratio(l, view) <= 2.0)
        .min_by(|a, b| {
            cells(a, view)
                .total_cmp(&cells(b, view))
                .then(a.id.cmp(&b.id))
        });
    if let Some(l) = fine {
        return Some((l.id, ratio(l, view).max(1.0), true));
    }
    have.iter()
        .min_by(|a, b| {
            ratio(a, view)
                .total_cmp(&ratio(b, view))
                .then(cells(a, view).total_cmp(&cells(b, view)))
                .then(a.id.cmp(&b.id))
        })
        .map(|l| (l.id, ratio(l, view).max(1.0), false))
}

/// The level that draws `view`: among the levels that are fine enough (a row and a column at most twice the size of a
/// pixel) the one with the fewest cells in the view; if there is none, [`Choice::Live`] for a view of at most
/// [`LIVE_MAX_S`], else the level nearest to the pixels, scaled up. An invalid view and an empty pyramid give
/// `Live` (there is nothing stored to draw).
pub fn choose_level(meta: &PyramidMeta, view: &View) -> Choice {
    if view.check().is_err() {
        return Choice::Live;
    }
    match best_level(meta, view) {
        Some((level, r, true)) => Choice::Stored {
            level,
            upscale: r as f32,
        },
        Some((level, r, false)) => {
            if view.t1_s - view.t0_s <= LIVE_MAX_S {
                Choice::Live
            } else {
                Choice::Stored {
                    level,
                    upscale: r as f32,
                }
            }
        }
        None => Choice::Live,
    }
}

struct Tiles<'a> {
    store: &'a mut dyn TileStore,
    level: LevelId,
    got: BTreeMap<(u64, u32), Option<Arc<Tile>>>,
}

impl Tiles<'_> {
    fn tile(&mut self, tr: u64, tc: u32) -> Result<Option<Arc<Tile>>, IqError> {
        if let Some(t) = self.got.get(&(tr, tc)) {
            return Ok(t.clone());
        }
        let t = self.store.get(self.level, tr, tc)?;
        self.got.insert((tr, tc), t.clone());
        Ok(t)
    }

    fn code(&mut self, plane: Plane, row: u64, col: usize) -> Result<u8, IqError> {
        let t = self.tile(row / TILE_ROWS as u64, (col / TILE_COLS) as u32)?;
        Ok(t.map_or(0, |t| {
            t.code(plane, (row % TILE_ROWS as u64) as usize, col % TILE_COLS)
        }))
    }

    fn row_levels(&mut self, row: u64) -> Result<Option<RowLevels>, IqError> {
        let t = self.tile(row / TILE_ROWS as u64, 0)?;
        Ok(t.and_then(|t| t.levels.get((row % TILE_ROWS as u64) as usize).copied()))
    }
}

/// Source range `[a, b)` of the interval `[lo, hi)` in cells of size `cell` from `origin`, clamped to `0..n`; `None` when
/// the interval is outside.
fn span(lo: f64, hi: f64, origin: f64, cell: f64, n: u64) -> Option<(u64, u64)> {
    let a = ((lo - origin) / cell).floor();
    let b = (((hi - origin) / cell).ceil()).max(a + 1.0);
    if b <= 0.0 || a >= n as f64 {
        return None;
    }
    Some((a.max(0.0) as u64, (b.min(n as f64)) as u64))
}

/// Draws `view` from the stored levels of `store` (the level [`choose_level`] picks; the best one there is while
/// [`Choice::Live`] is wanted, with `exact` false). Tiles that are not in the store (a build in progress) draw as code 0.
pub fn render(meta: &PyramidMeta, store: &mut dyn TileStore, view: &View) -> Result<Grid, IqError> {
    view.check()?;
    let choice = choose_level(meta, view);
    let (level, exact) = match choice {
        Choice::Stored { level, .. } => (Some(level), true),
        Choice::Live => (best_level(meta, view).map(|b| b.0), false),
    };
    let (w, h) = (view.px_freq, view.px_time);
    let mut grid = Grid {
        w,
        h,
        codes: vec![0; w * h],
        floor_db: vec![-200.0; h],
        peak_db: vec![-200.0; h],
        exact,
        level: choice,
    };
    let Some(info) = level.and_then(|id| meta.level(id)) else {
        return Ok(grid);
    };
    let origin = meta.geometry.grid_origin_hz();
    let shift = meta.geometry.row_origin_s();
    let (dt, df) = (
        (view.t1_s - view.t0_s) / h as f64,
        (view.f1_hz - view.f0_hz) / w as f64,
    );
    let mut tiles = Tiles {
        store,
        level: info.id,
        got: BTreeMap::new(),
    };
    let xs: Vec<Option<(u64, u64)>> = (0..w)
        .map(|x| {
            let fa = view.f0_hz + x as f64 * df;
            span(fa, fa + df, origin, info.col_hz, info.cols as u64)
        })
        .collect();
    for y in 0..h {
        let ta = view.t0_s + y as f64 * dt;
        let Some((ra, rb)) = span(ta, ta + dt, shift, info.row_s, info.rows) else {
            continue;
        };
        let out = &mut grid.codes[y * w..(y + 1) * w];
        let mut sum = vec![0u32; w];
        let mut cnt = vec![0u32; w];
        let mut peak = vec![0u8; w];
        for r in ra..rb {
            for (x, rng) in xs.iter().enumerate() {
                let Some((ca, cb)) = *rng else {
                    continue;
                };
                let mut m = 0u8;
                for c in ca..cb {
                    m = m.max(tiles.code(view.plane, r, c as usize)?);
                }
                if m > 0 {
                    sum[x] += u32::from(m);
                    cnt[x] += 1;
                    peak[x] = peak[x].max(m);
                }
            }
        }
        for x in 0..w {
            out[x] = match view.plane {
                Plane::Peak => peak[x],
                Plane::Mean if cnt[x] > 0 => ((sum[x] + cnt[x] / 2) / cnt[x]) as u8,
                Plane::Mean => 0,
            };
        }
    }
    // levels of the rows: the mean over the rows within LEVEL_SMOOTH_S of the pixel row, from the stored rows
    let pi = view.plane.index();
    let half_rows = LEVEL_SMOOTH_S / info.row_s;
    let lo_t = (view.t0_s - shift) / info.row_s - half_rows;
    let hi_t = (view.t1_s - shift) / info.row_s + half_rows;
    let lo = lo_t.floor().max(0.0) as u64;
    let hi = (hi_t.ceil().max(0.0) as u64).min(info.rows);
    if hi > lo {
        let n = (hi - lo) as usize;
        let mut pre = vec![(0f64, 0f64, 0u32); n + 1];
        for i in 0..n {
            let lv = tiles.row_levels(lo + i as u64)?;
            // a gap or a padded row has no level (-200 dB): it must not pull the mean of its neighbours down
            let (f, p, c) = lv
                .filter(|l| l.floor_db[pi] > NO_LEVEL_DB && l.peak_db[pi] > NO_LEVEL_DB)
                .map_or((0.0, 0.0, 0), |l| {
                    (f64::from(l.floor_db[pi]), f64::from(l.peak_db[pi]), 1)
                });
            pre[i + 1] = (pre[i].0 + f, pre[i].1 + p, pre[i].2 + c);
        }
        let mut last = (-200.0f32, -200.0f32);
        for y in 0..h {
            let tc = (view.t0_s + (y as f64 + 0.5) * dt - shift) / info.row_s;
            let a = (((tc - half_rows).floor().max(lo as f64)) as u64 - lo) as usize;
            let b = ((((tc + half_rows).ceil()).max(lo as f64 + 1.0)).min(hi as f64) as u64 - lo)
                as usize;
            if a < b && pre[b].2 > pre[a].2 {
                let c = f64::from(pre[b].2 - pre[a].2);
                last = (
                    ((pre[b].0 - pre[a].0) / c) as f32,
                    ((pre[b].1 - pre[a].1) / c) as f32,
                );
            }
            grid.floor_db[y] = last.0;
            grid.peak_db[y] = last.1;
        }
    }
    Ok(grid)
}

/// A row level at or below this (dB) stands for a row without power (a gap, the padding): [`median_and_p99`] gives -200.
const NO_LEVEL_DB: f32 = -150.0;

/// Most frames [`LiveDetail::step`] holds in memory at once (8 bytes each), whatever `max_rows` is asked.
pub const LIVE_MAX_BUFFER_FRAMES: usize = 1 << 22;

/// The detail of a short view computed from the file: the spectrum rows of the base geometry for the view, drawn on its
/// pixels. Step by step ([`LiveDetail::step`]) so that a view can be dropped when the user moves on.
pub struct LiveDetail {
    view: View,
    geom: Geometry,
    offset_db: f32,
    spec: WideSpectrum,
    r0: u64,
    r1: u64,
    next: u64,
    /// Base rows `[a, b)` of every pixel row (as [`render`] takes the cells of a pixel); both ends grow with the pixel.
    spans: Vec<(i64, i64)>,
    bins: Vec<Option<(usize, usize)>>,
    sum: Vec<f64>,
    max: Vec<f32>,
    count: Vec<u32>,
    scratch: Vec<(f32, f32)>,
}

impl LiveDetail {
    /// Prepares the detail of `view` of the file the pyramid describes.
    pub fn new(meta: &PyramidMeta, view: &View) -> Result<Self, IqError> {
        view.check()?;
        let g = meta.geometry.clone();
        g.check()?;
        let fs = f64::from(g.sample_rate);
        let hop_s = g.hop as f64 / fs;
        let shift = g.row_origin_s();
        let dt = (view.t1_s - view.t0_s) / view.px_time as f64;
        let spans: Vec<(i64, i64)> = (0..view.px_time)
            .map(|y| {
                let ta = view.t0_s + y as f64 * dt;
                let tb = view.t0_s + (y + 1) as f64 * dt;
                let a = ((ta - shift) / hop_s).floor() as i64;
                let b = (((tb - shift) / hop_s).ceil() as i64).max(a + 1);
                (a, b)
            })
            .collect();
        let r0 = spans.first().map_or(0, |s| s.0).max(0) as u64;
        let r1 = (spans.last().map_or(0, |s| s.1).max(0) as u64).min(g.base_rows);
        let spec = WideSpectrum::new(g.sample_rate)?;
        let bin_hz = spec.bin_hz();
        let origin = g.grid_origin_hz();
        let df = (view.f1_hz - view.f0_hz) / view.px_freq as f64;
        let bins = (0..view.px_freq)
            .map(|x| {
                let fa = view.f0_hz + x as f64 * df;
                span(fa, fa + df, origin, bin_hz, g.n as u64).map(|(a, b)| (a as usize, b as usize))
            })
            .collect();
        let cells = view.px_freq * view.px_time;
        Ok(LiveDetail {
            view: view.clone(),
            offset_db: meta.offset_db,
            geom: g,
            spec,
            r0,
            r1: r1.max(r0),
            next: r0,
            spans,
            bins,
            sum: vec![0.0; cells],
            max: vec![0.0; cells],
            count: vec![0; view.px_time],
            scratch: Vec::new(),
        })
    }

    /// Rows to compute and rows done.
    pub fn progress(&self) -> (u64, u64) {
        (self.next - self.r0, self.r1 - self.r0)
    }

    /// Computes up to `max_rows` more rows (at least 1) from `reader`; `None` while there is more, the grid when the last
    /// row is in. The levels of the rows of the grid are those of the best stored level in `store`.
    pub fn step<R: Read + Seek>(
        &mut self,
        reader: &mut IqReader<R>,
        meta: &PyramidMeta,
        store: &mut dyn TileStore,
        max_rows: usize,
    ) -> Result<Option<Grid>, IqError> {
        let (n, hop) = (self.geom.n, self.geom.hop);
        if self.next < self.r1 {
            // at most LIVE_MAX_BUFFER_FRAMES frames are held at once whatever `max_rows` is (the result does not depend on it)
            let cap = (LIVE_MAX_BUFFER_FRAMES.saturating_sub(n) / hop + 1).max(1);
            let k = (max_rows.max(1).min(cap) as u64).min(self.r1 - self.next) as usize;
            let first = self.next * hop as u64;
            let want = (k - 1) * hop + n;
            reader.seek(first)?;
            self.scratch.clear();
            while self.scratch.len() < want {
                let need = want - self.scratch.len();
                let got = reader.read(&mut self.scratch, need)?;
                if got == 0 {
                    return Err(IqError::Format("the file ended inside a row".into()));
                }
            }
            self.spec.restart(first);
            sanitize_frames(&mut self.scratch);
            let w = self.view.px_freq;
            let (bins, spans, sum, max, count) = (
                &self.bins,
                &self.spans,
                &mut self.sum,
                &mut self.max,
                &mut self.count,
            );
            let mut cols = vec![0.0f32; w];
            self.spec.process(&self.scratch, &mut |start, row| {
                let r = (start / hop as u64) as i64;
                // the pixel rows that take this base row: those whose span holds it
                let ya = spans.partition_point(|s| s.1 <= r);
                let yb = spans.partition_point(|s| s.0 <= r);
                if ya >= yb {
                    return;
                }
                for (c, b) in cols.iter_mut().zip(bins) {
                    *c = b.map_or(0.0, |(a, e)| {
                        row[a..e]
                            .iter()
                            .fold(0.0f32, |m, &v| if v.is_finite() { m.max(v) } else { m })
                    });
                }
                for y in ya..yb {
                    count[y] += 1;
                    for (x, &m) in cols.iter().enumerate() {
                        sum[y * w + x] += f64::from(m);
                        if m > max[y * w + x] {
                            max[y * w + x] = m;
                        }
                    }
                }
            });
            self.next += k as u64;
        }
        if self.next < self.r1 {
            return Ok(None);
        }
        self.finish_grid(meta, store).map(Some)
    }

    fn finish_grid(&self, meta: &PyramidMeta, store: &mut dyn TileStore) -> Result<Grid, IqError> {
        let (w, h) = (self.view.px_freq, self.view.px_time);
        let mut codes = vec![0u8; w * h];
        for y in 0..h {
            if self.count[y] == 0 {
                continue;
            }
            for x in 0..w {
                let i = y * w + x;
                let p = match self.view.plane {
                    Plane::Mean => self.sum[i] / f64::from(self.count[y]),
                    Plane::Peak => f64::from(self.max[i]),
                };
                codes[i] = db_to_code(
                    self.offset_db,
                    if p > 0.0 {
                        10.0 * p.log10()
                    } else {
                        f64::NEG_INFINITY
                    },
                );
            }
        }
        // levels of the rows: the ones the stored view of the same rectangle has
        let stored = render(
            meta,
            store,
            &View {
                px_time: h,
                px_freq: 1,
                ..self.view.clone()
            },
        )?;
        Ok(Grid {
            w,
            h,
            codes,
            floor_db: stored.floor_db,
            peak_db: stored.peak_db,
            exact: true,
            level: Choice::Live,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta_of(rate: u32, seconds: u64) -> PyramidMeta {
        let frames = u64::from(rate) * seconds;
        let n = crate::spectrum::fft_len(rate).unwrap();
        let g = Geometry {
            sample_rate: rate,
            n,
            hop: n / 4,
            frames,
            base_rows: (frames - n as u64) / (n as u64 / 4) + 1,
            center_hz: Some(14_050_000.0),
            start_unix: None,
            usable_hz: 0.48 * f64::from(rate),
        };
        PyramidMeta {
            version: FORMAT_VERSION,
            levels: plan_levels(&g),
            geometry: g,
            offset_db: -120.0,
            stats: crate::stats::StatsAccum::new(rate, crate::iqfile::SampleFormat::S24).finish(),
            complete: true,
        }
    }

    fn view(t: f64, f: f64) -> View {
        View {
            t0_s: 100.0,
            t1_s: 100.0 + t,
            f0_hz: -f / 2.0,
            f1_hz: f / 2.0,
            px_time: 600,
            px_freq: 1000,
            plane: Plane::Mean,
        }
    }

    fn id(f: Family, a: u32) -> LevelId {
        LevelId {
            family: f,
            time_exp: a,
        }
    }

    #[test]
    fn choose_level_gives_the_table_of_the_plan() {
        let m = meta_of(96_000, 3600);
        let stored = |f, a, up: f32| Choice::Stored {
            level: id(f, a),
            upscale: up,
        };
        // 1 h x 96 kHz -> P 8
        let c = choose_level(&m, &view(3500.0, 96_000.0));
        assert!(
            matches!(c, Choice::Stored { level, upscale } if level == id(Family::Band, 8) && upscale <= 2.0),
            "{c:?}"
        );
        // 10 min x 96 kHz -> P 5
        let c = choose_level(&m, &view(600.0, 96_000.0));
        assert!(
            matches!(c, Choice::Stored { level, .. } if level == id(Family::Band, 5)),
            "{c:?}"
        );
        // 30 min x 3 kHz -> S 7
        let c = choose_level(&m, &view(1800.0, 3000.0));
        assert!(
            matches!(c, Choice::Stored { level, .. } if level == id(Family::Detail, 7)),
            "{c:?}"
        );
        // 10 min x 6 kHz: none is fine enough, the view is long: S 6 scaled up by 2.7
        match choose_level(&m, &view(600.0, 6000.0)) {
            Choice::Stored { level, upscale } => {
                assert_eq!(level, id(Family::Detail, 6));
                assert!((upscale - 2.73).abs() < 0.01, "{upscale}");
            }
            c => panic!("{c:?}"),
        }
        // 60 s x 3 kHz -> the detail from the file
        assert_eq!(choose_level(&m, &view(60.0, 3000.0)), Choice::Live);
        // an invalid view
        let mut v = view(60.0, 3000.0);
        v.t1_s = v.t0_s;
        assert_eq!(choose_level(&m, &v), Choice::Live);
        let _ = stored(Family::Band, 3, 1.0);
    }

    #[test]
    fn views_are_checked() {
        let v = view(10.0, 1000.0);
        v.check().unwrap();
        for bad in [
            View {
                t1_s: f64::NAN,
                ..v.clone()
            },
            View {
                f0_hz: 5.0,
                f1_hz: 5.0,
                ..v.clone()
            },
            View {
                px_time: 0,
                ..v.clone()
            },
            View {
                px_freq: MAX_VIEW_PX + 1,
                ..v.clone()
            },
            View {
                t0_s: -1e12,
                ..v.clone()
            },
        ] {
            assert!(bad.check().is_err());
        }
    }

    #[test]
    fn span_clamps_to_the_level() {
        assert_eq!(span(0.0, 1.0, 0.0, 1.0, 10), Some((0, 1)));
        assert_eq!(span(2.5, 3.5, 0.0, 1.0, 10), Some((2, 4)));
        assert_eq!(span(-5.0, -1.0, 0.0, 1.0, 10), None);
        assert_eq!(span(10.0, 11.0, 0.0, 1.0, 10), None);
        assert_eq!(span(-0.5, 0.5, 0.0, 1.0, 10), Some((0, 1)));
        assert_eq!(span(9.5, 20.0, 0.0, 1.0, 10), Some((9, 10)));
    }

    #[test]
    fn rendering_a_pyramid_without_rows_gives_an_empty_grid() {
        let mut m = meta_of(96_000, 60);
        for l in &mut m.levels {
            l.rows = 0;
        }
        let g = render(&m, &mut MemStore::new(), &view(30.0, 96_000.0)).unwrap();
        assert!(g.codes.iter().all(|&c| c == 0));
        assert!(!g.exact);
        assert_eq!((g.w, g.h), (1000, 600));
    }
}
