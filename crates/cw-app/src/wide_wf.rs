//! The wide-band waterfall of an IQ file (T43.3c, M43): the rectangle of the file that the view shows, the axes in kHz of the
//! radio frequency and in UTC, the colours of a grid of codes, and the job that builds the pyramid of the file in a thread and
//! draws the views from it. The drawing and the mouse are in `wide_wf_ui.rs`; the page has the same rules in `web/waterfall-wide.js`
//! (the vectors `testdata/ui/wide-wf-vectors.json` are checked by both).
//!
//! Plan: `docs/results/t433-plan-piramida-i-t434-7.md` (section 4).

use crate::waterfall::{scale_of_active, unit_of};
use cw_iq::pyramid::{
    code_to_db, render, CacheKey, DirStore, Geometry, Grid, LiveDetail, MemStore, Opened, Plane,
    PyramidBuild, PyramidMeta, Step, TileStore, CACHE_MAX_BYTES, LIVE_MAX_S,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub use cw_iq::wideview::{
    clock_text, freq_label, freq_steps_hz, freq_ticks, length_text, pick_step, time_label,
    time_ticks, Extent, ViewAct, WideView, KEY_STEP, PAGE_STEP, TIME_STEPS_S, ZOOM_STEP,
};

/// The scale `(dark end, span)` of one row of the grid, dB: the floor and peak of the row (smoothed by the renderer) and the
/// contrast and Auto settings, as the audio waterfall has them, with the dark end lifted ([`cw_iq::wideview::LIFT_DB`]: the noise
/// is nearly black and the tracks use the palette); the floor of the usable band is the "active" floor.
pub fn row_scale(floor_db: f32, peak_db: f32, range_db: f32, auto: bool) -> (f32, f32) {
    let (lo, span) = scale_of_active(floor_db, peak_db, floor_db, range_db, auto);
    cw_iq::wideview::lifted_scale(lo, span)
}

/// The level `0..=1` of a code on a scale: `None` for code 0 (no power: a gap, drawn as the ground).
pub fn code_unit(offset_db: f32, code: u8, lo: f32, span: f32) -> Option<f32> {
    (code != 0).then(|| unit_of(code_to_db(offset_db, code), lo, span))
}

/// The levels of a grid, row by row (`h` rows of `w`): `None` where the code is 0; `widen` lightens the neighbours of a thin track.
pub fn grid_units(
    grid: &Grid,
    offset_db: f32,
    range_db: f32,
    auto: bool,
    widen: bool,
) -> Vec<Option<f32>> {
    let mut out = Vec::with_capacity(grid.codes.len());
    for y in 0..grid.h {
        let floor = grid.floor_db.get(y).copied().unwrap_or(-200.0);
        let peak = grid.peak_db.get(y).copied().unwrap_or(-200.0);
        let (lo, span) = row_scale(floor, peak, range_db, auto);
        let row: Vec<Option<f32>> = grid.codes[y * grid.w..(y + 1) * grid.w]
            .iter()
            .map(|&c| code_unit(offset_db, c, lo, span))
            .collect();
        if widen {
            out.extend(cw_iq::wideview::widen_row(&row));
        } else {
            out.extend(row);
        }
    }
    out
}

/// The picture of a grid as RGBA for a texture. Vertical: `w` pixels of frequency across, the later time on top. Horizontal: the
/// later time to the right, the frequency down (the lowest on top), as the audio waterfall. A cell without power is the ground of
/// the look. Returns `(width, height, rgba)`.
pub fn grid_rgba(
    grid: &Grid,
    offset_db: f32,
    range_db: f32,
    auto: bool,
    style: &crate::waterfall_look::Style,
    horizontal: bool,
    widen: bool,
) -> (usize, usize, Vec<u8>) {
    let units = grid_units(grid, offset_db, range_db, auto, widen);
    let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
    let (w, h) = (grid.w, grid.h);
    let (iw, ih) = if horizontal { (h, w) } else { (w, h) };
    let mut out = ground.repeat(iw * ih);
    for y in 0..h {
        for x in 0..w {
            let Some(u) = units[y * w + x] else { continue };
            let c = style.lut[crate::waterfall::level_index(u)];
            let (px, py) = if horizontal { (y, x) } else { (x, h - 1 - y) };
            let o = (py * iw + px) * 4;
            out[o..o + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    (iw, ih, out)
}

/// The picture of the map of the wide view: a strip of time, one pixel across: every row is lit by how busy it is
/// ([`cw_iq::wideview::occupancy`]), on the scale of the look; a row without power stays the ground. Vertical: the later time on top.
/// Horizontal: the later time to the right. Returns `(width, height, rgba)`.
pub fn map_rgba(
    grid: &Grid,
    offset_db: f32,
    style: &crate::waterfall_look::Style,
    horizontal: bool,
) -> (usize, usize, Vec<u8>) {
    let occ = cw_iq::wideview::occupancy(&grid.codes, grid.w, grid.h, &grid.floor_db, offset_db);
    let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
    let n = occ.len().max(1);
    let (iw, ih) = if horizontal { (n, 1) } else { (1, n) };
    let mut out = ground.repeat(iw * ih);
    for (y, &o) in occ.iter().enumerate() {
        if o < 0.0 {
            continue;
        }
        // a few busy cells already show: the square root lifts the low shares; the scale stops at about 0.57 of the palette so that
        // the map is not the brightest thing of the view (U8, 2026-12-12); the page's `mapRgba` has the same formula
        let u = 0.12 + 0.45 * o.sqrt();
        let c = style.lut[crate::waterfall::level_index(u)];
        let p = if horizontal { y } else { n - 1 - y } * 4;
        out[p..p + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
    }
    (iw, ih, out)
}

/// Why an index is kept in memory only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MemWhy {
    /// The cache folder cannot be used (no folder, or the disk failed while writing).
    Folder,
    /// Another window or run is building the index of the same file: its folder is left alone.
    Busy,
}

/// What the build of the index is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// The file is being read.
    Building,
    /// The index is complete (built or found in the cache).
    Done,
    /// The user stopped the build; what is ready can be shown.
    Cancelled,
    /// The index could not be made; the text says why.
    Failed(String),
}

struct State {
    meta: Option<PyramidMeta>,
    done_frames: u64,
    total_frames: u64,
    phase: Phase,
    /// Counts every change of `meta`.
    version: u64,
    /// Why the index is only in memory, when it is.
    memory_why: Option<MemWhy>,
}

struct Shared {
    store: Mutex<Option<Box<dyn TileStore + Send>>>,
    state: Mutex<State>,
    /// The window wants the store, which the build has: the build lets it in after its step (T44.42).
    wanted: AtomicBool,
}

/// How long the build waits after a step for a window that wants the store: a little more than a frame. (One that is not drawn does not come.)
const LET_IN: std::time::Duration = std::time::Duration::from_millis(40);

impl Shared {
    /// The store for the thread of the window, which does not wait for a step of the build: `None` = not now, ask again in the next frame.
    fn store_now(&self) -> Option<MutexGuard<'_, Option<Box<dyn TileStore + Send>>>> {
        let store = self.store.try_lock().ok();
        self.wanted.store(store.is_none(), Ordering::Relaxed);
        store
    }

    /// Between two steps of the build, with the store free: gives the window its turn.
    fn let_the_window_in(&self) {
        let since = std::time::Instant::now();
        while self.wanted.load(Ordering::Relaxed) && since.elapsed() < LET_IN {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.wanted.store(false, Ordering::Relaxed);
    }
}

/// A copy of what the job has now, for the frame.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The pyramid as far as it is built (complete when `phase` is [`Phase::Done`]).
    pub meta: Option<PyramidMeta>,
    /// Frames read of all frames.
    pub done_frames: u64,
    /// Frames of the file.
    pub total_frames: u64,
    /// What is going on.
    pub phase: Phase,
    /// Changes whenever the pyramid does.
    pub version: u64,
    /// Why the index is only in memory (`None`: it is on disk).
    pub memory_why: Option<MemWhy>,
}

/// The program's cache of the indexes: `%LOCALAPPDATA%\ModernCwDecoder\wfcache` on Windows, `$XDG_CACHE_HOME` or `~/.cache`
/// elsewhere (`modern-cw-decoder/wfcache`), the temp folder when neither is there. Never next to the recording.
pub fn cache_root() -> PathBuf {
    #[cfg(test)]
    return cw_testkit::temp_dir().join("wfcache"); // the home folder of who runs the tests stays as it is
    #[cfg(not(test))]
    cache_root_from(
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
        cfg!(windows),
    )
}

/// [`cache_root`] from the values of the environment (for the tests).
pub fn cache_root_from(
    local_app_data: Option<PathBuf>,
    xdg_cache: Option<PathBuf>,
    home: Option<PathBuf>,
    windows: bool,
) -> PathBuf {
    let abs = |p: PathBuf| p.is_absolute().then_some(p);
    if windows {
        if let Some(p) = local_app_data.and_then(abs) {
            return p.join("ModernCwDecoder").join("wfcache");
        }
    }
    if let Some(p) = xdg_cache.and_then(abs) {
        return p.join("modern-cw-decoder").join("wfcache");
    }
    if let Some(p) = home.and_then(abs) {
        return p.join(".cache").join("modern-cw-decoder").join("wfcache");
    }
    std::env::temp_dir()
        .join("modern-cw-decoder")
        .join("wfcache")
}

/// Frames a build reads between two looks at the cancel flag (and two publications of the picture).
const BUILD_STEP_FRAMES: u64 = 1 << 18;

fn set_state(shared: &Shared, f: impl FnOnce(&mut State)) {
    if let Ok(mut s) = shared.state.lock() {
        f(&mut s);
        s.version += 1;
    }
}

fn fail(shared: &Shared, text: String) {
    set_state(shared, |s| s.phase = Phase::Failed(text));
}

/// The body of the thread of the build: finds the index in the cache or builds it (into the cache, or into memory when the cache
/// is not usable), publishing what is ready after each step.
fn run_build(path: &Path, cache: &Path, shared: &Shared, cancel: &AtomicBool, threads: usize) {
    let reader = match cw_iq::iqfile::IqReader::open(path) {
        Ok(r) => r,
        Err(e) => return fail(shared, e.to_string()),
    };
    let geometry = match Geometry::from_meta(reader.meta()) {
        Ok(g) => g,
        Err(e) => return fail(shared, e.to_string()),
    };
    let key = CacheKey::of_file(path).ok();
    let mut dir_name = None;
    let mut on_disk = true;
    let store: Box<dyn TileStore + Send> = match key
        .as_ref()
        .map(|k| DirStore::open_or_create_expecting(cache, k, Some(&geometry)))
    {
        Some(Ok(Opened::Ready(store, meta))) => {
            if let Some(k) = &key {
                dir_name = Some(k.dir_name());
            }
            let frames = geometry.frames;
            set_state(shared, |s| {
                s.meta = Some(*meta);
                s.done_frames = frames;
                s.total_frames = frames;
                s.phase = Phase::Done;
            });
            if let Ok(mut g) = shared.store.lock() {
                *g = Some(Box::new(store));
            }
            if let Some(d) = dir_name {
                let _ = cw_iq::pyramid::prune_cache(cache, CACHE_MAX_BYTES, Some(&d));
            }
            return;
        }
        Some(Ok(Opened::Fresh(store))) => {
            if let Some(k) = &key {
                dir_name = Some(k.dir_name());
            }
            Box::new(store)
        }
        // a build of the same file in another window or run: its folder is not touched, the index stays in memory
        Some(Err(cw_iq::error::IqError::Busy(_))) => {
            set_state(shared, |s| s.memory_why = Some(MemWhy::Busy));
            on_disk = false;
            Box::new(MemStore::new())
        }
        // no key, or the cache folder cannot be used
        _ => {
            set_state(shared, |s| s.memory_why = Some(MemWhy::Folder));
            on_disk = false;
            Box::new(MemStore::new())
        }
    };
    if let Ok(mut g) = shared.store.lock() {
        *g = Some(store);
    }
    loop {
        match build_into(path, shared, cancel, threads, geometry.frames) {
            Ok(Some(meta)) => {
                set_state(shared, |s| {
                    s.meta = Some(meta);
                    s.done_frames = geometry.frames;
                    s.total_frames = geometry.frames;
                    s.phase = Phase::Done;
                });
                if let Some(d) = dir_name {
                    let _ = cw_iq::pyramid::prune_cache(cache, CACHE_MAX_BYTES, Some(&d));
                }
                return;
            }
            // cancelled: the state says so
            Ok(None) => return,
            // the disk failed while writing (full, removed): the build starts again in memory, with the note
            Err(cw_iq::error::IqError::Io { .. }) if on_disk => {
                on_disk = false;
                dir_name = None;
                set_state(shared, |s| {
                    s.memory_why = Some(MemWhy::Folder);
                    s.done_frames = 0;
                    s.meta = None;
                });
                if let Ok(mut g) = shared.store.lock() {
                    *g = Some(Box::new(MemStore::new()));
                }
            }
            Err(e) => return fail(shared, e.to_string()),
        }
    }
}

/// One pass of the build into the store of `shared`: `Ok(Some(meta))` when it finished, `Ok(None)` when it was cancelled (the
/// state is set), an error when the reading or the store failed.
fn build_into(
    path: &Path,
    shared: &Shared,
    cancel: &AtomicBool,
    threads: usize,
    total: u64,
) -> Result<Option<PyramidMeta>, cw_iq::error::IqError> {
    let reader = cw_iq::iqfile::IqReader::open(path)?;
    let mut build = PyramidBuild::new(reader, threads)?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            set_state(shared, |s| {
                s.phase = Phase::Cancelled;
                s.meta = Some(build.snapshot());
                s.done_frames = build.frames_read();
            });
            return Ok(None);
        }
        let step = {
            let mut g = shared
                .store
                .lock()
                .map_err(|_| cw_iq::error::IqError::Invalid("the index is locked".into()))?;
            let store = g
                .as_mut()
                .ok_or_else(|| cw_iq::error::IqError::Invalid("the index is gone".into()))?;
            build.step(store.as_mut(), BUILD_STEP_FRAMES)?
        };
        match step {
            Step::More(_) => {
                let snap = build.snapshot();
                let read = build.frames_read();
                set_state(shared, |s| {
                    s.meta = Some(snap);
                    s.done_frames = read;
                    s.total_frames = total;
                });
                shared.let_the_window_in();
            }
            Step::Done => break,
        }
    }
    let mut g = shared
        .store
        .lock()
        .map_err(|_| cw_iq::error::IqError::Invalid("the index is locked".into()))?;
    let store = g
        .as_mut()
        .ok_or_else(|| cw_iq::error::IqError::Invalid("the index is gone".into()))?;
    let (meta, _, _) = build.finish(store.as_mut())?;
    Ok(Some(meta))
}

/// How the grid on screen was made: the key says whether it is still the grid the view asks for.
#[derive(Clone, Debug, PartialEq)]
struct GridKey {
    view: [u64; 4],
    px: (usize, usize),
    plane: Plane,
    version: u64,
}

/// The detail of a short view being computed in a thread (variant b: the picture from the stored level is on screen meanwhile).
struct Detail {
    key: GridKey,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<(u64, u64)>>,
    result: Arc<Mutex<Option<Grid>>>,
}

/// A grid and what it was made for.
pub struct Drawn {
    /// The codes and levels of the pixels.
    pub grid: Grid,
    key: GridKey,
    /// Changes whenever `grid` does (the texture is made again).
    pub serial: u64,
}

/// The wide-band view of one open IQ file: the build of its index in a thread, the view, the cursor and the drawn grid.
pub struct WideWf {
    /// The file.
    pub path: PathBuf,
    shared: Arc<Shared>,
    cancel: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// What is shown.
    pub view: WideView,
    /// The plane drawn: the mean or the peaks.
    pub plane: Plane,
    /// The cursor stays in view (set again by "To the cursor").
    pub follow: bool,
    /// The cursor, seconds from the first frame.
    pub cursor_s: f64,
    drawn: Option<Drawn>,
    serial: u64,
    detail: Option<Detail>,
    /// The time the view last changed (the detail waits for it to rest), seconds of the UI clock.
    changed_at: f64,
    /// The first frame the view was set to the whole file from the extent.
    pub initialised: bool,
    /// The pointer is dragging the picture (the following of the cursor waits).
    pub drag: bool,
    /// The map of the whole file: the grid, what it was made for and its serial.
    map: Option<(MapKey, Grid, u64)>,
    /// The UI clock when the grid of the picture was last made (a build in progress draws it a few times a second).
    last_render_s: f64,
    last_map_s: f64,
}

/// What the grid of the map was made for.
#[derive(Clone, Debug, PartialEq)]
struct MapKey {
    px: (usize, usize),
    plane: Plane,
    version: u64,
    duration: u64,
}

impl WideWf {
    /// Starts the build of the index of `path` in a thread (`threads` for the FFTs, 1 when unsure).
    pub fn start(path: PathBuf, cache: PathBuf, threads: usize) -> Self {
        let shared = Arc::new(Shared {
            store: Mutex::new(None),
            state: Mutex::new(State {
                meta: None,
                done_frames: 0,
                total_frames: 0,
                phase: Phase::Building,
                version: 0,
                memory_why: None,
            }),
            wanted: AtomicBool::new(false),
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, s, c) = (path.clone(), shared.clone(), cancel.clone());
        let handle = std::thread::Builder::new()
            .name("wf-index".into())
            .spawn(move || run_build(&p, &cache, &s, &c, threads))
            .ok();
        if handle.is_none() {
            fail(&shared, "the thread of the build did not start".into());
        }
        WideWf {
            path,
            shared,
            cancel,
            handle,
            view: WideView {
                t0: 0.0,
                t1: 1.0,
                f0: -0.5,
                f1: 0.5,
            },
            plane: Plane::Mean,
            follow: FOLLOW_AVAILABLE,
            cursor_s: 0.0,
            drawn: None,
            serial: 0,
            detail: None,
            changed_at: 0.0,
            initialised: false,
            drag: false,
            map: None,
            last_render_s: f64::NEG_INFINITY,
            last_map_s: f64::NEG_INFINITY,
        }
    }

    /// A job that is "building" for ever (no thread): for the tests of what the window does while the index is built.
    #[cfg(test)]
    pub(crate) fn building_forever(path: PathBuf) -> Self {
        let mut w = Self::start(path.clone(), cw_testkit::temp_dir().join("cw-none"), 1);
        // the real thread is stopped and joined; the state stays as it is made here
        w.cancel.store(true, Ordering::Relaxed);
        if let Some(h) = w.handle.take() {
            let _ = h.join();
        }
        w.cancel.store(false, Ordering::Relaxed);
        set_state(&w.shared, |s| {
            s.phase = Phase::Building;
            s.meta = None;
            s.done_frames = 0;
            s.total_frames = 100;
        });
        w
    }

    /// Whether the build was asked to stop (for the tests).
    #[cfg(test)]
    pub(crate) fn cancel_requested(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// What the job has now.
    pub fn snapshot(&self) -> Snapshot {
        match self.shared.state.lock() {
            Ok(s) => Snapshot {
                meta: s.meta.clone(),
                done_frames: s.done_frames,
                total_frames: s.total_frames,
                phase: s.phase.clone(),
                version: s.version,
                memory_why: s.memory_why,
            },
            Err(_) => Snapshot {
                meta: None,
                done_frames: 0,
                total_frames: 0,
                phase: Phase::Failed("the state of the build is locked".into()),
                version: 0,
                memory_why: None,
            },
        }
    }

    /// Stops the build ("Cancel"): what is ready stays on the screen.
    pub fn cancel_build(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Progress of the detail of the view, `(rows done, rows)`, while it is being computed.
    pub fn detail_progress(&self) -> Option<(u64, u64)> {
        self.detail
            .as_ref()
            .and_then(|d| d.progress.lock().ok().map(|p| *p))
    }

    /// Stops the detail being computed.
    pub fn cancel_detail(&mut self) {
        if let Some(d) = self.detail.take() {
            d.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Notes that the view changed at `now_s` (the detail of a short view waits until it rests).
    pub fn view_changed(&mut self, now_s: f64) {
        self.changed_at = now_s;
        self.cancel_detail();
    }

    /// Makes the grid of the view for `px_time × px_freq` pixels when it is not the one that is there: from the stored levels at
    /// once, and for a short view the detail is started (after the view rested for 0.3 s) and replaces the grid when it is ready.
    /// Returns `true` when the grid changed.
    pub fn refresh(&mut self, snap: &Snapshot, px_time: usize, px_freq: usize, now_s: f64) -> bool {
        let Some(meta) = snap.meta.as_ref() else {
            return false;
        };
        let key = GridKey {
            view: [
                self.view.t0.to_bits(),
                self.view.t1.to_bits(),
                self.view.f0.to_bits(),
                self.view.f1.to_bits(),
            ],
            px: (px_time, px_freq),
            plane: self.plane,
            version: snap.version,
        };
        // a finished detail takes the place of the grid it was made for
        if let Some(d) = &self.detail {
            let ready = d.result.lock().ok().and_then(|mut r| r.take());
            if let Some(grid) = ready {
                let mut k = d.key.clone();
                k.version = snap.version;
                if k.view == key.view && k.px == key.px && k.plane == key.plane {
                    self.serial += 1;
                    self.drawn = Some(Drawn {
                        grid,
                        key: key.clone(),
                        serial: self.serial,
                    });
                    self.detail = None;
                    return true;
                }
            }
        }
        if self.drawn.as_ref().is_some_and(|d| d.key == key) {
            self.maybe_start_detail(snap, meta, &key, now_s);
            return false;
        }
        // while the index is built the picture is made again a few times a second, not on every step of the build
        let same_but_version = self.drawn.as_ref().is_some_and(|d| {
            d.key.view == key.view && d.key.px == key.px && d.key.plane == key.plane
        });
        if same_but_version && snap.phase == Phase::Building && now_s - self.last_render_s < 0.25 {
            return false;
        }
        let view = self.view.to_pyramid(px_time, px_freq, self.plane);
        let Some(mut guard) = self.shared.store_now() else {
            return false;
        };
        self.last_render_s = now_s;
        let Some(store) = guard.as_mut() else {
            return false;
        };
        let Ok(grid) = render(meta, store.as_mut(), &view) else {
            return false;
        };
        drop(guard);
        self.serial += 1;
        self.drawn = Some(Drawn {
            grid,
            key: key.clone(),
            serial: self.serial,
        });
        self.maybe_start_detail(snap, meta, &key, now_s);
        true
    }

    fn maybe_start_detail(
        &mut self,
        snap: &Snapshot,
        meta: &PyramidMeta,
        key: &GridKey,
        now_s: f64,
    ) -> bool {
        let wants = self.drawn.as_ref().is_some_and(|d| !d.grid.exact)
            && snap.phase == Phase::Done
            && self.view.span_t() <= LIVE_MAX_S
            && now_s - self.changed_at >= DETAIL_REST_S
            && self.detail.is_none();
        if !wants {
            return false;
        }
        let view = self.view.to_pyramid(key.px.0, key.px.1, self.plane);
        let Ok(mut live) = LiveDetail::new(meta, &view) else {
            return false;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(live.progress()));
        let result = Arc::new(Mutex::new(None));
        let (c, p, r, sh, m, path) = (
            cancel.clone(),
            progress.clone(),
            result.clone(),
            self.shared.clone(),
            meta.clone(),
            self.path.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("wf-detail".into())
            .spawn(move || {
                let Ok(mut reader) = cw_iq::iqfile::IqReader::open(&path) else {
                    return;
                };
                loop {
                    if c.load(Ordering::Relaxed) {
                        return;
                    }
                    let (done, total) = live.progress();
                    // the store is taken for the last step only (the levels of the rows come from it)
                    let last = done + DETAIL_ROWS_PER_STEP as u64 >= total;
                    let step = if last {
                        let Ok(mut g) = sh.store.lock() else { return };
                        let Some(store) = g.as_mut() else { return };
                        live.step(&mut reader, &m, store.as_mut(), DETAIL_ROWS_PER_STEP)
                    } else {
                        let mut none = MemStore::new();
                        live.step(&mut reader, &m, &mut none, DETAIL_ROWS_PER_STEP)
                    };
                    match step {
                        Ok(Some(grid)) => {
                            if let Ok(mut slot) = r.lock() {
                                *slot = Some(grid);
                            }
                            return;
                        }
                        Ok(None) => {
                            if let Ok(mut pr) = p.lock() {
                                *pr = live.progress();
                            }
                        }
                        Err(_) => return,
                    }
                }
            });
        if spawned.is_err() {
            return false;
        }
        self.detail = Some(Detail {
            key: key.clone(),
            cancel,
            progress,
            result,
        });
        true
    }

    /// Makes the grid of the map (the whole file × the whole band on `px_time × px_freq` pixels) when it is not the one there; a build
    /// in progress draws it a few times a second.
    pub fn refresh_map(
        &mut self,
        snap: &Snapshot,
        ext: &Extent,
        px_time: usize,
        px_freq: usize,
        now_s: f64,
    ) {
        let Some(meta) = snap.meta.as_ref() else {
            return;
        };
        let key = MapKey {
            px: (px_time, px_freq),
            plane: self.plane,
            version: snap.version,
            duration: ext.duration_s.to_bits(),
        };
        if let Some((k, _, _)) = &self.map {
            if *k == key {
                return;
            }
            let same_shape = k.px == key.px && k.plane == key.plane;
            if same_shape && snap.phase == Phase::Building && now_s - self.last_map_s < 0.5 {
                return;
            }
        }
        let view = WideView::whole(ext).to_pyramid(px_time, px_freq, self.plane);
        let Some(mut guard) = self.shared.store_now() else {
            return;
        };
        self.last_map_s = now_s;
        let Some(store) = guard.as_mut() else {
            return;
        };
        let Ok(grid) = render(meta, store.as_mut(), &view) else {
            return;
        };
        drop(guard);
        self.serial += 1;
        self.map = Some((key, grid, self.serial));
    }

    /// The grid of the map and its serial.
    pub fn map_grid(&self) -> Option<(&Grid, u64)> {
        self.map.as_ref().map(|(_, g, s)| (g, *s))
    }

    /// The grid on screen, when there is one.
    pub fn drawn(&self) -> Option<&Drawn> {
        self.drawn.as_ref()
    }

    /// While the detail of the view is wanted but waits for the view to rest: the seconds until it may start (a frame is due then;
    /// a key that moved the view leaves no other event to make one). `None` when no detail is wanted, or when it had its chance
    /// (a second after the change) and did not start.
    pub fn detail_wait(&self, snap: &Snapshot, now_s: f64) -> Option<f64> {
        let wanted = self.drawn.as_ref().is_some_and(|d| !d.grid.exact)
            && snap.phase == Phase::Done
            && self.view.span_t() <= LIVE_MAX_S
            && self.detail.is_none();
        let waited = now_s - self.changed_at;
        (wanted && waited < DETAIL_REST_S + 1.0).then(|| (DETAIL_REST_S - waited).max(0.0))
    }

    /// `true` when a picture could not be made in this frame, because the build has the store: a frame is wanted soon.
    pub fn waits_for_the_store(&self) -> bool {
        self.shared.wanted.load(Ordering::Relaxed)
    }

    /// `true` while a detail is being computed.
    pub fn detail_running(&self) -> bool {
        self.detail.is_some()
    }
}

/// The view rests this long before its detail is computed, seconds.
const DETAIL_REST_S: f64 = 0.3;

/// Following the marker (T43.8, a decoded file plays): on; a move or a zoom of the view stops it.
pub const FOLLOW_AVAILABLE: bool = true;

/// Rows of the spectrum the detail thread computes between two looks at its cancel flag.
const DETAIL_ROWS_PER_STEP: usize = 64;

impl Drop for WideWf {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel_detail();
        if let Some(h) = self.handle.take() {
            // the thread looks at the flag after every step of some milliseconds
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T44.42: the window does not stand still while the build has the store, and gets it between two steps.
    #[test]
    fn the_window_does_not_wait_for_the_store_and_the_build_lets_it_in() {
        let mut w = WideWf::building_forever(PathBuf::from("none.wav"));
        let sh = w.shared.clone();
        *sh.store.lock().unwrap() = Some(Box::new(MemStore::new()));
        let step = sh.store.lock().unwrap();
        let t0 = std::time::Instant::now();
        assert!(sh.store_now().is_none() && w.waits_for_the_store());
        assert!(t0.elapsed() < LET_IN);
        drop(step);
        // a window that comes ends the wait of the build, and one that does not come holds it for a moment only
        std::thread::scope(|s| {
            s.spawn(|| sh.let_the_window_in());
            assert!(sh.store_now().is_some());
        });
        assert!(!w.waits_for_the_store());
        sh.wanted.store(true, Ordering::Relaxed);
        let t0 = std::time::Instant::now();
        sh.let_the_window_in();
        assert!(t0.elapsed() >= LET_IN && !w.waits_for_the_store());
        w.cancel_detail();
    }
    use cw_iq::wideview::{MIN_SPAN_HZ, MIN_SPAN_S};

    fn ext() -> Extent {
        Extent {
            duration_s: 3600.0,
            fs_hz: 96_000.0,
            usable_hz: 46_080.0,
            center_hz: Some(14_025_000.0),
            start_unix: Some(1_796_000_000.0),
        }
    }

    #[test]
    fn the_whole_view_covers_the_file_and_the_band() {
        let v = WideView::whole(&ext());
        assert_eq!((v.t0, v.t1, v.f0, v.f1), (0.0, 3600.0, -48_000.0, 48_000.0));
    }

    #[test]
    fn panning_stops_at_the_edges_and_keeps_the_span() {
        let e = ext();
        let v = WideView {
            t0: 100.0,
            t1: 700.0,
            f0: -4000.0,
            f1: 4000.0,
        };
        let p = v.pan_time(0.1, &e);
        assert!((p.t0 - 160.0).abs() < 1e-9 && (p.span_t() - 600.0).abs() < 1e-9);
        let start = v.pan_time(-10.0, &e);
        assert_eq!((start.t0, start.t1), (0.0, 600.0));
        let end = v.pan_time(1e6, &e);
        assert_eq!((end.t0, end.t1), (3000.0, 3600.0));
        let hi = v.pan_freq(1e6, &e);
        assert_eq!((hi.f0, hi.f1), (40_000.0, 48_000.0));
    }

    #[test]
    fn zooming_keeps_the_anchor_and_the_limits() {
        let e = ext();
        let v = WideView {
            t0: 1000.0,
            t1: 2000.0,
            f0: -1000.0,
            f1: 1000.0,
        };
        let z = v.zoom_time(0.5, 0.25, &e);
        assert!((z.t0 - 1125.0).abs() < 1e-9 && (z.t1 - 1625.0).abs() < 1e-9);
        // the least view is 2 s × 200 Hz
        let tiny = v.zoom_time(1e-9, 0.5, &e).zoom_freq(1e-9, 0.5, &e);
        assert!((tiny.span_t() - MIN_SPAN_S).abs() < 1e-9);
        assert!((tiny.span_f() - MIN_SPAN_HZ).abs() < 1e-9);
        // and the largest the whole
        let big = v.zoom_time(1e9, 0.5, &e).zoom_freq(1e9, 0.5, &e);
        assert_eq!(big, WideView::whole(&e));
    }

    #[test]
    fn a_file_shorter_than_the_least_span_is_shown_whole() {
        let mut e = ext();
        e.duration_s = 1.5;
        let v = WideView::whole(&e).zoom_time(0.1, 0.5, &e);
        assert_eq!((v.t0, v.t1), (0.0, 1.5));
    }

    #[test]
    fn a_view_that_is_not_finite_becomes_the_whole() {
        let e = ext();
        let v = WideView {
            t0: f64::NAN,
            t1: 1.0,
            f0: 0.0,
            f1: 1.0,
        };
        assert_eq!(v.clamped(&e), WideView::whole(&e));
    }

    #[test]
    fn the_cursor_is_followed_by_page_and_the_keys_act() {
        let e = ext();
        let v = WideView {
            t0: 0.0,
            t1: 100.0,
            ..WideView::whole(&e)
        };
        assert_eq!(v.following(50.0, &e), v);
        // the cursor is pulled along at 80 % of the view, smoothly: not at the very edge, not in a page
        assert_eq!(v.following(79.0, &e), v);
        let f = v.following(150.0, &e);
        assert!((f.t0 - 70.0).abs() < 1e-9 && (f.t1 - 170.0).abs() < 1e-9);
        let step = v.following(85.0, &e);
        assert!((step.t0 - 5.0).abs() < 1e-9);
        // a jump back puts it at 20 %
        let back = f.following(10.0, &e);
        assert!((back.t0 - 0.0).abs() < 1e-9);
        let back2 = f.following(100.0 - 0.0, &e);
        assert_eq!(
            back2, f,
            "inside the view and ahead of its 5 %: nothing moves"
        );
        let c = v.act(ViewAct::ToCursor, 1000.0, &e);
        assert!((c.t0 - 950.0).abs() < 1e-9);
        assert_eq!(c.act(ViewAct::Start, 0.0, &e).t0, 0.0);
        assert_eq!(c.act(ViewAct::Whole, 0.0, &e), WideView::whole(&e));
        let z = v.act(ViewAct::ZoomTime(0.5), 0.0, &e);
        assert!((z.span_t() - 50.0).abs() < 1e-9);
    }

    #[test]
    fn the_frequency_step_is_the_smallest_whose_labels_fit() {
        let steps = freq_steps_hz();
        // 96 kHz over 800 px, a label of 6 characters (7 px each): 1 kHz ticks are 8.3 px apart, 10 kHz are 83 px
        let label = |s: f64| 7.0 * freq_label(14_025_000.0, None, s).len() as f32;
        let s = pick_step(&steps, 96_000.0, 800.0, label, 12.0);
        assert_eq!(s, 10_000.0);
        let narrow = pick_step(&steps, 3_000.0, 800.0, label, 12.0);
        assert_eq!(narrow, 500.0);
        assert_eq!(pick_step(&steps, 0.0, 800.0, label, 12.0), 5e7);
    }

    #[test]
    fn frequency_ticks_are_multiples_of_the_radio_frequency() {
        let t = freq_ticks(-48_000.0, 48_000.0, Some(14_025_000.0), 10_000.0);
        // 13977..14073 kHz: ticks at 13980, 13990, ..., 14070
        assert_eq!(t.len(), 10);
        assert!((t[0] - (13_980_000.0 - 14_025_000.0)).abs() < 1e-6);
        let off = freq_ticks(-48_000.0, 48_000.0, None, 20_000.0);
        assert_eq!(off, vec![-40_000.0, -20_000.0, 0.0, 20_000.0, 40_000.0]);
        assert!(freq_ticks(0.0, 1e9, None, 1.0).is_empty());
    }

    #[test]
    fn frequency_labels_have_the_decimals_of_the_step() {
        assert_eq!(freq_label(0.0, Some(14_025_000.0), 10_000.0), "14025");
        assert_eq!(freq_label(500.0, Some(14_025_000.0), 500.0), "14025.5");
        assert_eq!(freq_label(250.0, Some(14_025_000.0), 50.0), "14025.25");
        assert_eq!(freq_label(5.0, Some(14_025_000.0), 1.0), "14025.005");
        assert_eq!(freq_label(-12_500.0, None, 500.0), "\u{2212}12.5");
        assert_eq!(freq_label(-0.01, None, 1000.0), "0");
        assert_eq!(freq_label(12_500.0, None, 500.0), "12.5");
    }

    #[test]
    fn time_labels_are_utc_or_from_the_start() {
        // 1796000000 = 2026-11-30 00:53:20 UTC? (86400-aligned): the label follows the time of day
        let u = Some(1_796_000_000.0);
        let sod = 1_796_000_000i64.rem_euclid(86_400);
        let (h, m, s) = (sod / 3600, sod % 3600 / 60, sod % 60);
        assert_eq!(time_label(0.0, 1.0, u), format!("{h:02}:{m:02}:{s:02}"));
        // the label has seconds at every step (the plan, 4.2)
        assert_eq!(time_label(0.0, 60.0, u), format!("{h:02}:{m:02}:{s:02}"));
        assert_eq!(time_label(75.0, 1.0, None), "+01:15");
        assert_eq!(time_label(3725.0, 1.0, None), "+1:02:05");
        assert_eq!(clock_text(1.0, None), "+00:01");
        assert!(clock_text(0.0, u).ends_with(" UTC"));
        assert_eq!(length_text(920.0), "15:20");
        assert_eq!(length_text(3725.0), "1:02:05");
        // a tick falls on a whole minute of UTC
        let ticks = time_ticks(0.0, 600.0, u, 60.0);
        let first = 1_796_000_000.0 + ticks[0];
        assert!((first / 60.0 - (first / 60.0).round()).abs() < 1e-9);
        assert!(time_ticks(0.0, 3600.0 * 24.0 * 400.0, None, 1.0).is_empty());
    }

    #[test]
    fn the_time_step_grows_with_the_span() {
        let label = |_s: f64| 8.0 * 7.0;
        let hour = pick_step(&TIME_STEPS_S, 3600.0, 600.0, label, 16.0);
        assert_eq!(hour, 600.0);
        let half_min = pick_step(&TIME_STEPS_S, 30.0, 600.0, label, 16.0);
        assert_eq!(half_min, 5.0);
    }

    #[test]
    fn the_map_lights_busy_rows_and_leaves_gaps_as_ground() {
        let style = crate::waterfall_look::Style::of("classic", 0);
        let grid = Grid {
            w: 4,
            h: 3,
            codes: vec![100, 100, 100, 100, 0, 0, 0, 0, 20, 20, 20, 20],
            floor_db: vec![-60.0; 3],
            peak_db: vec![-50.0; 3],
            exact: true,
            level: cw_iq::pyramid::Choice::Live,
        };
        let (w, h, rgba) = map_rgba(&grid, -100.0, &style, false);
        assert_eq!((w, h), (1, 3));
        // row 0 (oldest) is at the bottom: quiet row 2 is on top, the gap is in the middle, the busy row is lit
        let px = |i: usize| &rgba[i * 4..i * 4 + 3];
        assert_ne!(px(2), &[style.bg[0], style.bg[1], style.bg[2]][..]);
        assert_eq!(px(1), &[style.bg[0], style.bg[1], style.bg[2]][..]);
        let (w, h, _) = map_rgba(&grid, -100.0, &style, true);
        assert_eq!((w, h), (3, 1));
        // U8: the busiest row stops at 0.57 of the palette (0.12 + 0.45 sqrt(1)), not at the top
        let busy = crate::waterfall::level_index(0.57);
        let c = style.lut[busy];
        assert_eq!(px(2), &[c[0], c[1], c[2]][..]);
        let q = style.lut[crate::waterfall::level_index(0.12)];
        assert_eq!(px(0), &[q[0], q[1], q[2]][..]);
        // an occupancy between the ends: a quarter of the cells busy lights 0.12 + 0.45 sqrt(0.25) = 0.345, palette index 88
        let quarter = Grid {
            h: 1,
            codes: vec![100, 20, 20, 20],
            floor_db: vec![-60.0],
            peak_db: vec![-50.0],
            ..grid.clone()
        };
        let occ = cw_iq::wideview::occupancy(&quarter.codes, 4, 1, &quarter.floor_db, -100.0);
        assert!((occ[0] - 0.25).abs() < 1e-6, "{occ:?}");
        assert_eq!(crate::waterfall::level_index(0.345), 88);
        let (_, _, rgba) = map_rgba(&quarter, -100.0, &style, false);
        let m = style.lut[88];
        assert_eq!(&rgba[0..3], &[m[0], m[1], m[2]][..]);
    }

    #[test]
    fn a_code_zero_has_no_level_and_the_scale_is_the_audio_scale() {
        assert_eq!(code_unit(-100.0, 0, -90.0, 40.0), None);
        // code 80 is -100 + 40 = -60 dB; the scale -90..-50: 0.75
        let u = code_unit(-100.0, 80, -90.0, 40.0).unwrap();
        assert!((u - 0.75).abs() < 1e-6);
        let (lo, span) = row_scale(-80.0, -40.0, 50.0, false);
        // the audio scale is -85 dB, 50 wide; the wide view lifts the dark end by 5 dB and keeps the bright end
        assert_eq!((lo, span), (-80.0, 45.0));
    }

    /// A short IQ file of noise, for the tests of the job.
    fn write_noise(path: &Path, seconds: usize) {
        let spec = cw_iq::iqfile::IqHeader {
            sample_rate: 96_000,
            format: cw_iq::iqfile::SampleFormat::F32,
            center_hz: Some(7_028_000.0),
            start_unix: Some(1_795_824_000.0),
        };
        let mut w = cw_iq::iqfile::IqWriter::create(path, &spec, std::collections::BTreeMap::new())
            .unwrap();
        let mut x = 7u32;
        let mut n = move || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (f64::from(x >> 8) / 16_777_216.0 - 0.5) as f32 * 0.01
        };
        for _ in 0..seconds {
            let block: Vec<(f32, f32)> = (0..96_000).map(|_| (n(), n())).collect();
            w.write(&block).unwrap();
        }
        w.finish().unwrap();
    }

    fn wait_done(w: &WideWf) -> Snapshot {
        let t0 = std::time::Instant::now();
        loop {
            let s = w.snapshot();
            if s.phase != Phase::Building {
                return s;
            }
            assert!(t0.elapsed().as_secs() < 60, "the build took too long");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn an_index_that_another_window_builds_is_kept_in_memory_and_says_so() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-busy-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        let iq = d.join("n.wav");
        write_noise(&iq, 3);
        let cache = d.join("wfcache");
        // another window holds the folder of this file: a store of its key that lives
        let key = CacheKey::of_file(&iq).unwrap();
        let other = DirStore::create(&cache, &key).unwrap();
        let w = WideWf::start(iq.clone(), cache.clone(), 1);
        let s = wait_done(&w);
        assert_eq!(s.phase, Phase::Done);
        assert_eq!(s.memory_why, Some(MemWhy::Busy));
        drop(other);
        // a cache folder that cannot be made (under a file): the other reason
        let blocker = d.join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        let w2 = WideWf::start(iq.clone(), blocker.join("sub"), 1);
        let s2 = wait_done(&w2);
        assert_eq!(s2.phase, Phase::Done);
        assert_eq!(s2.memory_why, Some(MemWhy::Folder));
        // a usable folder: on disk, no note
        let w3 = WideWf::start(iq, d.join("ok-cache"), 1);
        let s3 = wait_done(&w3);
        assert_eq!((s3.phase, s3.memory_why), (Phase::Done, None));
        drop((w, w2, w3));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_detail_of_a_short_view_waits_for_the_view_to_rest_and_a_frame_is_due_then() {
        let d = cw_testkit::temp_dir().join(format!("cw-app-wait-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        let iq = d.join("n.wav");
        write_noise(&iq, 40);
        let mut w = WideWf::start(iq, d.join("c"), 1);
        let snap = wait_done(&w);
        let e = Extent::of(&snap.meta.as_ref().unwrap().geometry, None);
        w.view = WideView {
            t0: 10.0,
            t1: 14.0,
            f0: -500.0,
            f1: 500.0,
        }
        .clamped(&e);
        w.view_changed(50.0);
        assert!(w.refresh(&snap, 300, 300, 50.0));
        assert!(
            !w.drawn().unwrap().grid.exact,
            "a short view is not exact before its detail"
        );
        // just after the change the detail is due in about 0.3 s; a frame is asked for then
        let wait = w.detail_wait(&snap, 50.1).expect("a detail is wanted");
        assert!((wait - 0.2).abs() < 1e-6, "{wait}");
        // when the view has rested the detail starts
        assert!(!w.detail_running());
        w.refresh(&snap, 300, 300, 50.4);
        assert!(w.detail_running());
        assert_eq!(w.detail_wait(&snap, 50.4), None);
        w.cancel_detail();
        // a view that did not get its detail a second after the change is not waited for for ever
        w.view_changed(50.0);
        assert_eq!(w.detail_wait(&snap, 52.0), None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_cache_is_in_the_folder_of_the_program_and_never_next_to_the_file() {
        let w = cache_root_from(
            Some(["C:", "u", "AppData", "Local"].join("\\").into()),
            None,
            None,
            true,
        );
        // on Windows only an absolute path is taken, so the test uses Unix paths for the other cases
        assert!(w.ends_with("wfcache"));
        // an absolute path of the host (a drive letter is part of it on Windows)
        let abs = |p: &str| -> PathBuf {
            if cfg!(windows) {
                PathBuf::from(format!("{}:\\{p}", 'C'))
            } else {
                PathBuf::from(format!("/{p}"))
            }
        };
        let x = cache_root_from(None, Some(abs("x").join("cache")), Some(abs("home")), false);
        assert_eq!(
            x,
            abs("x")
                .join("cache")
                .join("modern-cw-decoder")
                .join("wfcache")
        );
        let h = cache_root_from(None, None, Some(abs("home")), false);
        assert_eq!(
            h,
            abs("home")
                .join(".cache")
                .join("modern-cw-decoder")
                .join("wfcache")
        );
        let t = cache_root_from(None, Some("relative".into()), None, false);
        assert!(t.ends_with("wfcache") && t.is_absolute());
    }

    /// The vectors of `testdata/ui/wide-wf-vectors.json` (read by `tools/web/test-wide-wf.mjs` too): the levels of a grid of codes,
    /// the scale of a row, the steps, ticks and labels of the axes and the moves of the view. `WIDE_VECTORS_WRITE=1 cargo test -p
    /// cw-app wide_vectors` writes the file from this implementation; the tests read it.
    fn vector_file() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/ui/wide-wf-vectors.json")
    }

    fn r4(x: f64) -> f64 {
        (x * 1e4).round() / 1e4
    }

    fn vectors() -> serde_json::Value {
        use serde_json::json;
        let ext = ext();
        let levels: Vec<serde_json::Value> = [
            ("manual", -100.0f32, 45.0f32, false, -95.0f32, -60.0f32),
            ("auto", -100.0, 45.0, true, -95.0, -60.0),
            ("auto-wide-contrast", -100.0, 70.0, true, -95.0, -40.0),
            ("quiet", -120.0, 25.0, true, -118.0, -112.0),
        ]
        .into_iter()
        .map(|(name, offset, range, auto, floor, peak)| {
            let codes: Vec<u8> = vec![0, 1, 20, 40, 60, 80, 100, 120, 160, 255];
            let (lo, span) = row_scale(floor, peak, range, auto);
            let units: Vec<serde_json::Value> = codes
                .iter()
                .map(|&c| match code_unit(offset, c, lo, span) {
                    Some(u) => json!(r4(f64::from(u))),
                    None => serde_json::Value::Null,
                })
                .collect();
            json!({"name": name, "offset": offset, "range": range, "auto": auto, "floor": floor, "peak": peak,
                   "codes": codes, "lo": r4(f64::from(lo)), "span": r4(f64::from(span)), "units": units})
        })
        .collect();
        let pick: Vec<serde_json::Value> = [
            (96_000.0, 800.0, 40.0, 12.0, true),
            (3_000.0, 800.0, 40.0, 12.0, true),
            (96_000.0, 200.0, 70.0, 14.0, true),
            (3600.0, 600.0, 56.0, 14.0, false),
            (30.0, 600.0, 56.0, 14.0, false),
            (600.0, 400.0, 56.0, 14.0, false),
            (1e12, 400.0, 56.0, 14.0, false),
            (0.0, 400.0, 56.0, 14.0, false),
        ]
        .into_iter()
        .map(|(span, len, label, gap, freq)| {
            let steps = if freq {
                freq_steps_hz()
            } else {
                TIME_STEPS_S.to_vec()
            };
            let got = pick_step(&steps, span, len as f32, |_| label as f32, gap as f32);
            json!({"freq": freq, "span": span, "len": len, "label": label, "gap": gap, "step": got})
        })
        .collect();
        let ticks: Vec<serde_json::Value> = [
            (-48_000.0, 48_000.0, Some(14_025_000.0), 10_000.0),
            (-1500.0, 1500.0, Some(14_025_000.0), 500.0),
            (-48_000.0, 48_000.0, None, 20_000.0),
            (-250.0, 250.0, Some(7_028_000.0), 50.0),
            (-100.0, 100.0, Some(7_028_000.0), 1.0),
        ]
        .into_iter()
        .map(|(f0, f1, c, step)| {
            let t = freq_ticks(f0, f1, c, step);
            let labels: Vec<String> = t.iter().map(|&f| freq_label(f, c, step)).collect();
            json!({"f0": f0, "f1": f1, "center": c, "step": step, "ticks": t.iter().map(|v| r4(*v)).collect::<Vec<_>>(), "labels": labels})
        })
        .collect();
        let times: Vec<serde_json::Value> = [
            (0.0, 600.0, Some(1_796_000_000.5), 60.0),
            (0.0, 100.0, Some(1_796_000_000.0), 10.0),
            (30.0, 90.0, None, 15.0),
            (3000.0, 7300.0, None, 600.0),
            (86_000.0, 90_000.0, Some(1_795_999_000.0), 1800.0),
        ]
        .into_iter()
        .map(|(t0, t1, u, step)| {
            let t = time_ticks(t0, t1, u, step);
            let labels: Vec<String> = t.iter().map(|&x| time_label(x, step, u)).collect();
            json!({"t0": t0, "t1": t1, "start": u, "step": step, "ticks": t.iter().map(|v| r4(*v)).collect::<Vec<_>>(), "labels": labels})
        })
        .collect();
        let clocks: Vec<serde_json::Value> = [(0.0, Some(1_796_000_000.0)), (1234.4, Some(1_796_000_000.0)), (1234.9, Some(1_796_000_000.0)), (75.0, None), (75.9, None), (3725.0, None)]
            .into_iter()
            .map(|(t, u)| json!({"t": t, "start": u, "clock": clock_text(t, u), "length": length_text(t)}))
            .collect();
        let view = WideView {
            t0: 1000.0,
            t1: 2000.0,
            f0: -1000.0,
            f1: 1000.0,
        };
        let acts: Vec<(&str, ViewAct, f64)> = vec![
            ("pan_time +0.1", ViewAct::PanTime(0.1), 0.0),
            ("pan_time -100", ViewAct::PanTime(-100.0), 0.0),
            ("pan_time +page", ViewAct::PanTime(PAGE_STEP), 0.0),
            ("pan_freq +100", ViewAct::PanFreq(100.0), 0.0),
            ("zoom_time in", ViewAct::ZoomTime(1.0 / ZOOM_STEP), 0.0),
            ("zoom_time min", ViewAct::ZoomTime(1e-9), 0.0),
            ("zoom_freq in", ViewAct::ZoomFreq(1.0 / ZOOM_STEP), 0.0),
            ("zoom_freq min", ViewAct::ZoomFreq(1e-9), 0.0),
            ("zoom_time max", ViewAct::ZoomTime(1e9), 0.0),
            ("whole", ViewAct::Whole, 0.0),
            ("to_cursor", ViewAct::ToCursor, 3000.0),
            ("start", ViewAct::Start, 0.0),
        ];
        let nav: Vec<serde_json::Value> = acts
            .into_iter()
            .map(|(name, act, cursor)| {
                let v = view.act(act, cursor, &ext);
                let (kind, arg) = match act {
                    ViewAct::PanTime(a) => ("pan_time", a),
                    ViewAct::PanFreq(a) => ("pan_freq", a),
                    ViewAct::ZoomTime(a) => ("zoom_time", a),
                    ViewAct::ZoomFreq(a) => ("zoom_freq", a),
                    ViewAct::Whole => ("whole", 0.0),
                    ViewAct::ToCursor => ("to_cursor", 0.0),
                    ViewAct::Start => ("start", 0.0),
                };
                json!({"name": name, "kind": kind, "arg": arg, "cursor": cursor,
                       "expect": [r4(v.t0), r4(v.t1), r4(v.f0), r4(v.f1)]})
            })
            .collect();
        let anchors = [
            ("zoom_time anchor .25", view.zoom_time(0.5, 0.25, &ext)),
            ("zoom_freq anchor .75", view.zoom_freq(0.5, 0.75, &ext)),
            ("zoom_time out at the end", view.zoom_time(4.0, 1.0, &ext)),
        ]
        .into_iter()
        .map(|(n, v)| json!({"name": n, "expect": [r4(v.t0), r4(v.t1), r4(v.f0), r4(v.f1)]}))
        .collect::<Vec<_>>();
        let follow = [10.0, 1500.0, 2500.0, 500.0]
            .into_iter()
            .map(|c| {
                let v = view.following(c, &ext);
                json!({"cursor": c, "expect": [r4(v.t0), r4(v.t1), r4(v.f0), r4(v.f1)]})
            })
            .collect::<Vec<_>>();
        let widen_rows: Vec<Vec<Option<f32>>> = vec![
            vec![None, None, Some(1.0), None, None],
            vec![Some(0.5), None, None, Some(0.9), Some(0.2)],
        ];
        let widen = widen_rows
            .iter()
            .map(|r| json!({"row": r, "expect": cw_iq::wideview::widen_row(r)}))
            .collect::<Vec<_>>();
        let occ_codes: Vec<u8> = vec![
            100, 100, 100, 100, 0, 0, 0, 0, 20, 20, 20, 20, 100, 20, 20, 20,
        ];
        let occ_floor = vec![-60.0f32; 4];
        let occupancy = vec![json!({
            "codes": occ_codes, "w": 4, "h": 4, "floor": occ_floor, "offset": -100.0,
            "expect": cw_iq::wideview::occupancy(&occ_codes, 4, 4, &occ_floor, -100.0),
        })];
        json!({
            "note": "T43.3c vectors of the wide-band waterfall of an IQ file. Generator: crates/cw-app/src/wide_wf.rs (test wide_vectors, WIDE_VECTORS_WRITE=1); read by the program's tests and by tools/web/test-wide-wf.mjs.",
            "tolerance_unit": 0.0005,
            "tolerance_hz": 0.01,
            "extent": {"duration_s": ext.duration_s, "fs_hz": ext.fs_hz, "usable_hz": ext.usable_hz, "center_hz": ext.center_hz, "start_unix": ext.start_unix},
            "view": {"t0": view.t0, "t1": view.t1, "f0": view.f0, "f1": view.f1},
            "levels": levels, "widen": widen, "occupancy": occupancy, "pick": pick, "freq_ticks": ticks, "time_ticks": times, "clocks": clocks,
            "nav": nav, "anchors": anchors, "follow": follow,
        })
    }

    #[test]
    fn wide_vectors_are_what_this_implementation_gives() {
        let now = vectors();
        if std::env::var_os("WIDE_VECTORS_WRITE").is_some() {
            let mut text = serde_json::to_string_pretty(&now).unwrap();
            text.push('\n');
            std::fs::write(vector_file(), text).unwrap();
        }
        let on_disk: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(vector_file()).unwrap()).unwrap();
        assert_eq!(
            on_disk, now,
            "run WIDE_VECTORS_WRITE=1 cargo test -p cw-app wide_vectors to write them"
        );
    }

    #[test]
    fn the_vectors_hold_the_numbers_that_matter() {
        let v = vectors();
        let lv = &v["levels"][0];
        // manual scale: 5 dB under the floor, the span is the setting; code 80 is -60 dB: (-60 + 100)/45
        // lifted by 5 dB (T43.3e): the dark end is 5 dB higher, the bright end stays
        assert_eq!(lv["lo"].as_f64().unwrap(), -95.0);
        assert!(lv["units"][0].is_null(), "code 0 has no level");
        // the pick of the steps for 96 kHz over 800 px and a 40 px label is 10 kHz
        assert_eq!(v["pick"][0]["step"].as_f64().unwrap(), 10_000.0);
    }
}
