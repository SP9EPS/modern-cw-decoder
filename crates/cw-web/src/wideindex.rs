//! The wide-band view of an IQ file for the page (T43.3d, M43): the index (pyramid) of the fragment of the file that the page
//! holds, in memory, built step by step, and the views drawn from it. The rules of the view and of its axes are those of the
//! program ([`cw_iq::wideview`]); [`wide_call`] gives them to JavaScript as one function (JSON in, JSON out) so that the page
//! has no copy of them. No file system, no thread: the page hands over the bytes and calls [`WideIndex::step`] until it is done.

use cw_iq::iqfile::IqReader;
use cw_iq::pyramid::{
    choose_level, render, Choice, Grid, LiveDetail, MemStore, Plane, PyramidBuild, PyramidMeta,
    Step, View, LIVE_MAX_S,
};
use cw_iq::wideview::{
    clock_text, freq_label, freq_steps_hz, freq_ticks, length_text, time_label, time_ticks, Extent,
    ViewAct, WideView, KEY_STEP, MIN_SPAN_HZ, MIN_SPAN_S, PAGE_STEP, TIME_STEPS_S, ZOOM_STEP,
};
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::Arc;

/// The bytes of the fragment, shared by the index and by a decoding job (one copy in the memory of the page).
#[derive(Clone)]
pub struct SharedVec(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedVec {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// A reader over the shared bytes.
pub type SharedReader = Cursor<SharedVec>;

/// Frames a call of [`WideIndex::step`] reads at most (the page asks for less to keep its worker responsive).
pub const MAX_STEP_FRAMES: u64 = 1 << 22;

enum Build {
    Running(Box<PyramidBuild<SharedReader>>),
    Done(Box<IqReader<SharedReader>>),
    Failed,
}

/// The index of a fragment of an IQ file in memory, and the last grid that was drawn.
pub struct WideIndex {
    bytes: SharedVec,
    name: String,
    xattr: Option<String>,
    build: Build,
    store: MemStore,
    meta: PyramidMeta,
    center_hz: Option<f64>,
    grid: Option<Grid>,
    detail: Option<(LiveDetail, View)>,
    error: String,
}

impl WideIndex {
    /// Starts the index of `bytes` (the file or its first 256 MiB), named `name`, with the text of its `.xattr` dump if there is
    /// one and the centre frequency typed for a file that has none (`None`: unknown). Reads the header only; the rows come from
    /// [`WideIndex::step`]. An error is the text of the reader.
    pub fn new(
        bytes: Vec<u8>,
        name: &str,
        xattr: Option<&str>,
        typed_center_hz: Option<f64>,
    ) -> Result<Self, String> {
        let len = bytes.len() as u64;
        let bytes = SharedVec(Arc::new(bytes));
        let reader = IqReader::from_reader(Cursor::new(bytes.clone()), len, name, xattr)
            .map_err(|e| e.to_string())?;
        let center = reader.meta().center_hz.or(typed_center_hz);
        let build = PyramidBuild::new(reader, 1).map_err(|e| e.to_string())?;
        let meta = build.snapshot();
        Ok(WideIndex {
            bytes,
            name: name.to_string(),
            xattr: xattr.map(str::to_string),
            build: Build::Running(Box::new(build)),
            store: MemStore::new(),
            meta,
            center_hz: center.filter(|c| c.is_finite()),
            grid: None,
            detail: None,
            error: String::new(),
        })
    }

    /// Reads up to `max_frames` more frames (at most [`MAX_STEP_FRAMES`]); `true` when the whole fragment is read and the index is
    /// complete. Once failed it stays failed ([`WideIndex::error`]).
    pub fn step(&mut self, max_frames: u64) -> bool {
        let build = std::mem::replace(&mut self.build, Build::Failed);
        match build {
            Build::Running(mut b) => {
                match b.step(&mut self.store, max_frames.clamp(1, MAX_STEP_FRAMES)) {
                    Ok(Step::More(_)) => {
                        self.meta = b.snapshot();
                        self.build = Build::Running(b);
                        false
                    }
                    Ok(Step::Done) => match b.finish(&mut self.store) {
                        Ok((meta, _, reader)) => {
                            self.meta = meta;
                            self.build = Build::Done(Box::new(reader));
                            true
                        }
                        Err(e) => {
                            self.error = e.to_string();
                            false
                        }
                    },
                    Err(e) => {
                        self.error = e.to_string();
                        false
                    }
                }
            }
            Build::Done(r) => {
                self.build = Build::Done(r);
                true
            }
            Build::Failed => false,
        }
    }

    /// A reader over the same bytes and the statistics of the file, for a decoding job (T43.5): the index must be complete. The bytes are
    /// shared, not copied.
    pub fn job_inputs(&self) -> Result<(IqReader<SharedReader>, cw_iq::stats::FileStats), String> {
        if !self.done() || !self.meta.complete {
            return Err("the index of the file is not complete".into());
        }
        let len = self.bytes.as_ref().len() as u64;
        let reader = IqReader::from_reader(
            Cursor::new(self.bytes.clone()),
            len,
            &self.name,
            self.xattr.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        Ok((reader, self.meta.stats.clone()))
    }

    /// The centre frequency the index uses (the file's or the typed one), Hz.
    pub fn center_hz(&self) -> Option<f64> {
        self.center_hz
    }

    /// The reason the index failed, empty when it did not.
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Whether the index is complete.
    pub fn done(&self) -> bool {
        matches!(self.build, Build::Done(_))
    }

    /// The share `0..=1` of the fragment that is read.
    pub fn progress(&self) -> f64 {
        match &self.build {
            Build::Running(b) => b.frames_read() as f64 / self.meta.geometry.frames.max(1) as f64,
            Build::Done(_) => 1.0,
            Build::Failed => 0.0,
        }
    }

    /// The extent of the fragment (JSON of [`Extent`] and the offset, the seconds ready and the statistics that the page shows).
    pub fn extent_json(&self) -> String {
        let e = Extent::of(&self.meta.geometry, self.center_hz);
        // gaps and the zeros at the edges of the recording, `[from_s, to_s, is_padding]` (at most 500)
        let fs = f64::from(self.meta.geometry.sample_rate);
        let st = &self.meta.stats;
        let mut zones: Vec<(f64, f64, bool)> = Vec::new();
        if st.lead_pad_frames > 0 {
            zones.push((0.0, st.lead_pad_frames as f64 / fs, true));
        }
        zones.extend(
            st.gaps
                .iter()
                .take(500)
                .map(|g| (g.t_s, g.t_s + g.frames as f64 / fs, false)),
        );
        if st.trail_pad_frames > 0 {
            zones.push((
                e.duration_s - st.trail_pad_frames as f64 / fs,
                e.duration_s,
                true,
            ));
        }
        json!({
            "zones": zones,
            "duration_s": e.duration_s, "fs_hz": e.fs_hz, "usable_hz": e.usable_hz,
            "center_hz": e.center_hz, "start_unix": e.start_unix,
            "offset_db": self.meta.offset_db, "ready_s": self.meta.rows_ready_s(),
            "complete": self.meta.complete, "progress": self.progress(),
        })
        .to_string()
    }

    fn view_of(t0: f64, t1: f64, f0: f64, f1: f64, px_time: u32, px_freq: u32, plane: u8) -> View {
        WideView { t0, t1, f0, f1 }.to_pyramid(
            px_time as usize,
            px_freq as usize,
            if plane == 1 { Plane::Peak } else { Plane::Mean },
        )
    }

    /// Draws a view from what is stored (`plane` 0 mean, 1 peak); the grid is kept for the accessors. `false` for a view that is not
    /// valid. [`WideIndex::grid_exact`] says whether it is as fine as the pixels ask; when it is not and the view is short enough,
    /// [`WideIndex::detail_begin`] can compute the detail.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        t0: f64,
        t1: f64,
        f0: f64,
        f1: f64,
        px_time: u32,
        px_freq: u32,
        plane: u8,
    ) -> bool {
        self.detail = None;
        let view = Self::view_of(t0, t1, f0, f1, px_time, px_freq, plane);
        match render(&self.meta, &mut self.store, &view) {
            Ok(g) => {
                self.grid = Some(g);
                true
            }
            Err(_) => {
                self.grid = None;
                false
            }
        }
    }

    /// Whether the last view wants the detail computed from the file: the index is complete, the grid is not exact and the view is
    /// at most [`LIVE_MAX_S`]. Prepares it (a new [`WideIndex::render`] drops it).
    #[allow(clippy::too_many_arguments)]
    pub fn detail_begin(
        &mut self,
        t0: f64,
        t1: f64,
        f0: f64,
        f1: f64,
        px_time: u32,
        px_freq: u32,
        plane: u8,
    ) -> bool {
        let view = Self::view_of(t0, t1, f0, f1, px_time, px_freq, plane);
        if !self.done()
            || view.check().is_err()
            || !matches!(choose_level(&self.meta, &view), Choice::Live)
            || t1 - t0 > LIVE_MAX_S
        {
            return false;
        }
        match LiveDetail::new(&self.meta, &view) {
            Ok(d) => {
                self.detail = Some((d, view));
                true
            }
            Err(_) => false,
        }
    }

    /// Computes up to `max_rows` more rows of the detail; `true` when the grid is complete (then it is the grid of the accessors).
    pub fn detail_step(&mut self, max_rows: u32) -> bool {
        let Build::Done(reader) = &mut self.build else {
            return false;
        };
        let Some((d, _)) = &mut self.detail else {
            return false;
        };
        match d.step(reader, &self.meta, &mut self.store, max_rows as usize) {
            Ok(Some(g)) => {
                self.grid = Some(g);
                self.detail = None;
                true
            }
            Ok(None) => false,
            Err(e) => {
                self.error = e.to_string();
                self.detail = None;
                false
            }
        }
    }

    /// Rows of the detail that are done and rows to do (0, 0 without a detail).
    pub fn detail_progress(&self) -> (u64, u64) {
        self.detail.as_ref().map_or((0, 0), |(d, _)| d.progress())
    }

    /// Drops the detail that is being computed.
    pub fn detail_cancel(&mut self) {
        self.detail = None;
    }

    /// Pixels in frequency of the last grid (0 without one).
    pub fn grid_w(&self) -> u32 {
        self.grid.as_ref().map_or(0, |g| g.w as u32)
    }

    /// Pixels in time of the last grid.
    pub fn grid_h(&self) -> u32 {
        self.grid.as_ref().map_or(0, |g| g.h as u32)
    }

    /// Whether the last grid is as fine as the pixels ask.
    pub fn grid_exact(&self) -> bool {
        self.grid.as_ref().is_some_and(|g| g.exact)
    }

    /// The codes of the last grid, `h` rows of `w` (row 0 is the oldest).
    pub fn grid_codes(&self) -> Vec<u8> {
        self.grid
            .as_ref()
            .map(|g| g.codes.clone())
            .unwrap_or_default()
    }

    /// How busy every row of the last grid is (`-1` for a gap), for the map ([`cw_iq::wideview::occupancy`]).
    pub fn grid_occupancy(&self) -> Vec<f32> {
        self.grid.as_ref().map_or_else(Vec::new, |g| {
            cw_iq::wideview::occupancy(&g.codes, g.w, g.h, &g.floor_db, self.meta.offset_db)
        })
    }

    /// The noise level of every row of the last grid, dB.
    pub fn grid_floor(&self) -> Vec<f32> {
        self.grid
            .as_ref()
            .map(|g| g.floor_db.clone())
            .unwrap_or_default()
    }

    /// The peak level of every row of the last grid, dB.
    pub fn grid_peak(&self) -> Vec<f32> {
        self.grid
            .as_ref()
            .map(|g| g.peak_db.clone())
            .unwrap_or_default()
    }
}

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(f64::NAN)
}

fn extent_of(v: &Value) -> Extent {
    Extent {
        duration_s: num(v, "duration_s"),
        fs_hz: num(v, "fs_hz"),
        usable_hz: num(v, "usable_hz"),
        center_hz: v.get("center_hz").and_then(Value::as_f64),
        start_unix: v.get("start_unix").and_then(Value::as_f64),
    }
}

fn view_json(v: &WideView) -> Value {
    json!({"t0": v.t0, "t1": v.t1, "f0": v.f0, "f1": v.f1})
}

/// The rules of the view for JavaScript. `request` is JSON `{"op": ..., ...}`; the answer is JSON. `ext` (an extent as
/// [`WideIndex::extent_json`] gives it) and `view` (`t0 t1 f0 f1`) are in the request where the operation needs them.
/// Operations: `constants`; `whole`, `clamped`, `following` (`cursor`), `centred_on` (`t`), `pan_time`/`pan_freq` (`arg`),
/// `zoom_time`/`zoom_freq` (`arg` factor, `anchor` 0..1), `act` (`kind`: pan_time, pan_freq, zoom_time, zoom_freq, whole, to_cursor,
/// start; `arg`; `cursor`) give a view; `freq_axis` (`f0 f1 center step`) and `time_axis` (`t0 t1 start step`) give `{ticks, labels}`;
/// `freq_steps`; `clock` (`t`, `start`) and `length` (`t`). A request that is not understood gives `{"error": ...}`.
pub fn wide_call(request: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(request) else {
        return json!({"error": "not json"}).to_string();
    };
    let op = v.get("op").and_then(Value::as_str).unwrap_or("");
    let ext = extent_of(v.get("ext").unwrap_or(&Value::Null));
    let view = WideView {
        t0: num(&v, "t0"),
        t1: num(&v, "t1"),
        f0: num(&v, "f0"),
        f1: num(&v, "f1"),
    };
    let (arg, anchor, cursor) = (num(&v, "arg"), num(&v, "anchor"), num(&v, "cursor"));
    let center = v.get("center").and_then(Value::as_f64);
    let start = v.get("start").and_then(Value::as_f64);
    let step = num(&v, "step");
    let out = match op {
        "constants" => json!({
            "min_span_s": MIN_SPAN_S, "min_span_hz": MIN_SPAN_HZ, "key_step": KEY_STEP, "page_step": PAGE_STEP,
            "zoom_step": ZOOM_STEP, "time_steps": TIME_STEPS_S, "live_max_s": LIVE_MAX_S,
            "lift_db": cw_iq::wideview::LIFT_DB, "min_lifted_span_db": cw_iq::wideview::MIN_LIFTED_SPAN_DB,
            "widen_above_hz_per_px": cw_iq::wideview::WIDEN_ABOVE_HZ_PER_PX, "widen_weight": cw_iq::wideview::WIDEN_WEIGHT,
            "hatch_min_px": cw_iq::wideview::HATCH_MIN_PX,
        }),
        "whole" => view_json(&WideView::whole(&ext)),
        "clamped" => view_json(&view.clamped(&ext)),
        "following" => view_json(&view.following(cursor, &ext)),
        "centred_on" => view_json(&view.centred_on(num(&v, "t"), &ext)),
        "pan_time" => view_json(&view.pan_time(arg, &ext)),
        "pan_freq" => view_json(&view.pan_freq(arg, &ext)),
        "zoom_time" => view_json(&view.zoom_time(arg, anchor, &ext)),
        "zoom_freq" => view_json(&view.zoom_freq(arg, anchor, &ext)),
        "act" => {
            let act = match v.get("kind").and_then(Value::as_str).unwrap_or("") {
                "pan_time" => ViewAct::PanTime(arg),
                "pan_freq" => ViewAct::PanFreq(arg),
                "zoom_time" => ViewAct::ZoomTime(arg),
                "zoom_freq" => ViewAct::ZoomFreq(arg),
                "whole" => ViewAct::Whole,
                "to_cursor" => ViewAct::ToCursor,
                "start" => ViewAct::Start,
                _ => return json!({"error": "unknown act"}).to_string(),
            };
            view_json(&view.act(act, cursor, &ext))
        }
        "freq_axis" => {
            let ticks = freq_ticks(view.f0, view.f1, center, step);
            let labels: Vec<String> = ticks.iter().map(|&f| freq_label(f, center, step)).collect();
            json!({"ticks": ticks, "labels": labels})
        }
        "time_axis" => {
            let ticks = time_ticks(view.t0, view.t1, start, step);
            let labels: Vec<String> = ticks.iter().map(|&t| time_label(t, step, start)).collect();
            json!({"ticks": ticks, "labels": labels})
        }
        "freq_steps" => json!(freq_steps_hz()),
        "clock" => json!(clock_text(num(&v, "t"), start)),
        "length" => json!(length_text(num(&v, "t"))),
        _ => json!({"error": "unknown op"}),
    };
    out.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};

    fn file(frames: usize) -> Vec<u8> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = cw_testkit::temp_dir().join(format!("cw-web-wide-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("20261128T120000Z_14025000_linear.wav");
        let head = IqHeader {
            sample_rate: 96_000,
            format: SampleFormat::F32,
            center_hz: Some(14_025_000.0),
            start_unix: Some(1_795_867_200.0),
        };
        let mut w = IqWriter::create(&path, &head, Default::default()).unwrap();
        let tone: Vec<(f32, f32)> = (0..frames)
            .map(|i| {
                let ph = 2.0 * std::f64::consts::PI * 10_000.0 * i as f64 / 96_000.0;
                ((0.3 * ph.cos()) as f32, (0.3 * ph.sin()) as f32)
            })
            .collect();
        w.write(&tone).unwrap();
        w.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        bytes
    }

    fn built(frames: usize) -> WideIndex {
        let mut w = WideIndex::new(
            file(frames),
            "20261128T120000Z_14025000_linear.wav",
            None,
            None,
        )
        .unwrap();
        while !w.step(1 << 16) {
            assert!(w.error().is_empty(), "{}", w.error());
        }
        w
    }

    #[test]
    fn the_index_of_a_tone_shows_its_column() {
        let mut w = built(96_000 * 20);
        assert!(w.done() && (w.progress() - 1.0).abs() < 1e-9);
        let e: Value = serde_json::from_str(&w.extent_json()).unwrap();
        assert!((e["duration_s"].as_f64().unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(e["center_hz"].as_f64(), Some(14_025_000.0));
        assert!(w.render(0.0, 20.0, -48_000.0, 48_000.0, 100, 200, 0));
        let (gw, gh) = (w.grid_w() as usize, w.grid_h() as usize);
        let codes = w.grid_codes();
        assert_eq!(codes.len(), gw * gh);
        let row = &codes[(gh / 2) * gw..(gh / 2 + 1) * gw];
        let best = (0..gw).max_by_key(|&i| row[i]).unwrap();
        let hz = -48_000.0 + (best as f64 + 0.5) * 96_000.0 / gw as f64;
        assert!((hz - 10_000.0).abs() < 1_000.0, "tone at {hz} Hz");
        assert_eq!(w.grid_floor().len(), gh);
        assert_eq!(w.grid_occupancy().len(), gh);
        assert!(e["zones"].is_array());
        assert_eq!(w.grid_peak().len(), gh);
    }

    #[test]
    fn a_short_view_gets_its_detail_step_by_step() {
        let mut w = built(96_000 * 20);
        assert!(w.render(5.0, 7.0, 9_000.0, 11_000.0, 100, 400, 1));
        if w.detail_begin(5.0, 7.0, 9_000.0, 11_000.0, 100, 400, 1) {
            let (_, total) = w.detail_progress();
            assert!(total > 0);
            let mut n = 0;
            while !w.detail_step(8) {
                n += 1;
                assert!(n < 100_000 && w.error().is_empty());
            }
            assert!(w.grid_exact());
        }
        // a view that is long is never computed from the file
        assert!(!w.detail_begin(0.0, 20.0, -48_000.0, 48_000.0, 100, 200, 0) || LIVE_MAX_S >= 20.0);
    }

    #[test]
    fn a_file_that_is_not_iq_is_refused_with_the_text() {
        assert!(WideIndex::new(vec![0u8; 100], "x.wav", None, None).is_err());
    }

    #[test]
    fn the_rules_are_those_of_the_program() {
        let ext = json!({"duration_s": 3600.0, "fs_hz": 96000.0, "usable_hz": 46080.0, "center_hz": 14025000.0, "start_unix": 1796000000.0});
        let r =
            |req: Value| -> Value { serde_json::from_str(&wide_call(&req.to_string())).unwrap() };
        let whole = r(json!({"op": "whole", "ext": ext}));
        assert_eq!(whole["t1"].as_f64(), Some(3600.0));
        let z = r(
            json!({"op": "zoom_time", "ext": ext, "t0": 1000.0, "t1": 2000.0, "f0": -1000.0, "f1": 1000.0, "arg": 0.5, "anchor": 0.25}),
        );
        assert!((z["t0"].as_f64().unwrap() - 1125.0).abs() < 1e-9);
        let ax = r(
            json!({"op": "freq_axis", "f0": -48000.0, "f1": 48000.0, "center": 14025000.0, "step": 10000.0}),
        );
        assert_eq!(ax["labels"][0], "13980");
        assert!(r(json!({"op": "nope"}))["error"].is_string());
        assert!(serde_json::from_str::<Value>(&wide_call("{")).unwrap()["error"].is_string());
        assert_eq!(r(json!({"op": "length", "t": 3723.0})), json!("1:02:03"));
        assert!(r(json!({"op": "constants"}))["time_steps"].is_array());
        assert!(r(json!({"op": "freq_steps"})).is_array());
        assert!(r(json!({"op": "clock", "t": 0.0, "start": 1796000000.0})).is_string());
        assert!(r(json!({"op": "act", "kind": "whole", "ext": ext, "t0": 1.0, "t1": 2.0, "f0": 0.0, "f1": 1.0}))["t1"].is_number());
        assert!(r(
            json!({"op": "time_axis", "t0": 0.0, "t1": 600.0, "start": 1796000000.5, "step": 60.0})
        )["ticks"]
            .is_array());
    }

    #[test]
    fn a_request_without_an_extent_does_not_panic() {
        let r =
            |req: Value| -> Value { serde_json::from_str(&wide_call(&req.to_string())).unwrap() };
        // no `ext` at all (the numbers read as NaN), or lengths that are not lengths: the view is left as it is
        for ext in [
            json!({}),
            json!({"duration_s": -1.0, "fs_hz": 96000.0, "usable_hz": 1.0}),
        ] {
            for op in [
                "clamped",
                "zoom_time",
                "zoom_freq",
                "pan_time",
                "centred_on",
            ] {
                let a = r(
                    json!({"op": op, "ext": ext, "t0": 1.0, "t1": 5.0, "f0": -10.0, "f1": 10.0, "arg": 0.5, "anchor": 0.5, "t": 3.0}),
                );
                assert!(!a["t0"].is_null() || a["error"].is_string(), "{op}: {a}");
            }
        }
    }

    #[test]
    fn a_gap_does_not_change_the_levels_of_the_rows_around_it() {
        // 40 s of a tone with 12 s of zeros inside: the levels of the rows next to the gap are those of the rest
        let mut bytes = file(96_000 * 40);
        // the samples are f32 pairs after the header; the zeros are written into the data of the file
        let head = bytes.len() - 96_000 * 40 * 8;
        for b in &mut bytes[head + 96_000 * 8 * 14..head + 96_000 * 8 * 26] {
            *b = 0;
        }
        let mut w =
            WideIndex::new(bytes, "20261128T120000Z_14025000_linear.wav", None, None).unwrap();
        while !w.step(1 << 16) {
            assert!(w.error().is_empty(), "{}", w.error());
        }
        assert!(w.render(0.0, 40.0, -48_000.0, 48_000.0, 80, 200, 0));
        let floor = w.grid_floor();
        // pixel rows of half a second: the rows at 12 s (24) and 28 s (56) are 2 s from the gap, the middle of it is 20 s (40)
        let base = floor[8];
        assert!(base > -150.0, "{base}");
        for y in [22usize, 24, 54, 56, 70] {
            assert!(
                floor[y] > -150.0 && (floor[y] - base).abs() < 5.0,
                "row {y}: {} vs {base}",
                floor[y]
            );
        }
    }
}
