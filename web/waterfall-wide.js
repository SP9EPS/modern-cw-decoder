// The wide-band view of an IQ file (T43.3d, M43): a canvas that draws the part of the recording that the view shows, with the axes in
// kHz of the radio frequency and in UTC, the map of the whole file, the cursor, the keys and the mouse. The rules of the view (the
// extent, zoom, pan, the steps and the labels of the axes) are the program's (`cw_iq::wideview`): the page asks the wasm for them
// (`wide_call`, through the decoder worker) and has no copy of them. The index of the file is in the worker (`WebWideIndex`); here
// are the drawing, the layout and the arithmetic of the pointer, which the tests of the page check against
// `testdata/ui/wide-wf-vectors.json`. Plan: docs/results/t433-plan-piramida-i-t434-7.md (section 4).
import { scaleOf, unitOf, paletteInto } from './waterfall-levels.js';
import { DEFAULT_STYLE } from './waterfall-looks.js';
import { amberRgba, crtOverlay } from './waterfall.js';

/** Following the marker (T43.8, a decoded file plays): on; a move or a zoom of the view stops it (as `FOLLOW_AVAILABLE` of the program). */
export const FOLLOW_AVAILABLE = true;

/** The step (of the ascending `steps`) whose ticks are far enough apart for their labels (`cw_iq::wideview::pick_step`). */
export function pickStep(steps, span, lenPx, labelPx, gap) {
  const last = steps[steps.length - 1];
  if (!(Number.isFinite(span) && span > 0)) return last;
  const f = Math.fround;
  for (const s of steps) if (f(f(s / span) * lenPx) >= f(labelPx(s) + gap)) return s;
  return last;
}

/** The level `0..1` of a code (null for code 0: no power) on the scale `{lo, span}`; `offset` is the offset of the index, dB. */
export function codeUnit(offset, code, lo, span) {
  return code === 0 ? null : unitOf(offset + code * 0.5, lo, span);
}

/** The scale `{lo, span}` of a row of the wide view: the one of the audio waterfall with the dark end lifted (`cw_iq::wideview::lifted_scale`; `c` are the constants of `wide_call`). */
export function wideScale(floorDb, peakDb, range, auto, c) {
  const { lo, span } = scaleOf(floorDb, peakDb, range, auto);
  const f = Math.fround;
  const newSpan = Math.max(f(span - c.lift_db), Math.min(c.min_lifted_span_db, span));
  return { lo: f(lo + f(span - newSpan)), span: newSpan };
}

/** Widens the thin tracks of a row of levels (null = no power) by a pixel (`cw_iq::wideview::widen_row`). */
export function widenRow(row, weight) {
  const at = (i) => (i < 0 || i >= row.length || row[i] === null ? 0 : row[i]);
  return row.map((u, i) => {
    const side = Math.fround(weight * Math.max(at(i - 1), at(i + 1)));
    return u === null ? (side > 0 ? side : null) : Math.max(u, side);
  });
}

/**
 * The picture of a grid as RGBA (`cw-app`'s `grid_rgba`): `w` columns of frequency, `h` rows of time (row 0 the oldest). Vertical:
 * frequency across, the later time on top. Horizontal: the later time to the right, the lowest frequency on top. A cell without power
 * is the ground `bg`. `widen` lightens the neighbours of a thin track. Returns `{width, height, rgba}`.
 */
export function gridRgba(grid, offset, range, auto, style, horizontal, widen, c) {
  const { w, h, codes, floor, peak } = grid;
  const [iw, ih] = horizontal ? [h, w] : [w, h];
  const rgba = new Uint8ClampedArray(iw * ih * 4);
  const bg = style.bg || [0, 0, 0];
  for (let i = 0; i < iw * ih; i++) {
    rgba[i * 4] = bg[0];
    rgba[i * 4 + 1] = bg[1];
    rgba[i * 4 + 2] = bg[2];
    rgba[i * 4 + 3] = 255;
  }
  for (let y = 0; y < h; y++) {
    const { lo, span } = wideScale(floor[y] ?? -200, peak[y] ?? -200, range, auto, c);
    let row = [];
    for (let x = 0; x < w; x++) row.push(codeUnit(offset, codes[y * w + x], lo, span));
    if (widen) row = widenRow(row, c.widen_weight);
    for (let x = 0; x < w; x++) {
      if (row[x] === null) continue;
      const [px, py] = horizontal ? [y, x] : [x, h - 1 - y];
      paletteInto(row[x], rgba, (py * iw + px) * 4, style.lut);
    }
  }
  return { width: iw, height: ih, rgba };
}

/** The picture of the map (`cw-app`'s `map_rgba`): a strip of time, one pixel across, every row lit by how busy it is (`occ`, -1 for a gap: the ground). */
export function mapRgba(occ, style, horizontal) {
  const n = Math.max(1, occ.length);
  const [iw, ih] = horizontal ? [n, 1] : [1, n];
  const rgba = new Uint8ClampedArray(iw * ih * 4);
  const bg = style.bg || [0, 0, 0];
  for (let i = 0; i < n; i++) {
    rgba[i * 4] = bg[0];
    rgba[i * 4 + 1] = bg[1];
    rgba[i * 4 + 2] = bg[2];
    rgba[i * 4 + 3] = 255;
  }
  occ.forEach((o, y) => {
    if (o < 0) return;
    const u = 0.12 + 0.45 * Math.sqrt(o); // as the program's `map_rgba`: the map stops at about 0.57 of the palette (U8)
    paletteInto(u, rgba, (horizontal ? y : n - 1 - y) * 4, style.lut);
  });
  return { width: iw, height: ih, rgba };
}

const WARN = '#e8a33d'; // the colour of the notes about the recording (gaps)
const TIME_STRIP = 62; // width of the time strip of the vertical view, CSS px
const FREQ_STRIP = 62; // width of the frequency strip of the horizontal view
const AXIS = 18; // height of the strip of the other axis
const MAP = 24; // thickness of the map
const GAP = 4;
const TRACK_HIT_PX = 6; // the distance from a track's line that still hits it (as the program)
const TRACK_HIT_TOUCH_PX = 16; // the same for a finger (as the program): 6 px is narrower than a fingertip
const SEL_MIN_PX = 4; // a Shift-drag shorter than this chooses nothing
const REST_MS = 1500; // the pointer rests this long over the picture: its help shows (as the program)

/** The rectangles of the view in a canvas of `w`×`h` CSS pixels: `{pic, map, horizontal}` as `{x, y, w, h}` (the axes are in the strips beside `pic`). */
export function layout(w, h, horizontal) {
  if (horizontal) {
    const pic = { x: FREQ_STRIP, y: 0, w: Math.max(1, w - FREQ_STRIP), h: Math.max(1, h - MAP - GAP - AXIS) };
    return { pic, map: { x: pic.x, y: h - MAP, w: pic.w, h: MAP }, horizontal }; // the map under the picture and its time axis, as in the program
  }
  const pic = { x: TIME_STRIP, y: 0, w: Math.max(1, w - TIME_STRIP - MAP - GAP), h: Math.max(1, h - AXIS) };
  return { pic, map: { x: pic.x + pic.w + GAP, y: 0, w: MAP, h: pic.h }, horizontal };
}

/** The seconds at a point of the canvas (vertical: later on top; horizontal: later to the right), for the view `v` `{t0,t1,f0,f1}`. */
export function timeAt(lay, v, x, y) {
  const { pic } = lay;
  return lay.horizontal ? v.t0 + ((x - pic.x) / pic.w) * (v.t1 - v.t0) : v.t1 - ((y - pic.y) / pic.h) * (v.t1 - v.t0);
}

/** The baseband Hz at a point of the canvas (vertical: low on the left; horizontal: low on top). */
export function freqAt(lay, v, x, y) {
  const { pic } = lay;
  return lay.horizontal ? v.f0 + ((y - pic.y) / pic.h) * (v.f1 - v.f0) : v.f0 + ((x - pic.x) / pic.w) * (v.f1 - v.f0);
}

/** The canvas position along the time axis of the seconds `t` (the pixel on the axis the time runs on). */
export function timePos(lay, v, t) {
  const { pic } = lay;
  const frac = (t - v.t0) / (v.t1 - v.t0);
  return lay.horizontal ? pic.x + frac * pic.w : pic.y + (1 - frac) * pic.h;
}

/** The canvas position along the frequency axis of the baseband Hz `f`. */
export function freqPos(lay, v, f) {
  const { pic } = lay;
  const frac = (f - v.f0) / (v.f1 - v.f0);
  return lay.horizontal ? pic.y + frac * pic.h : pic.x + frac * pic.w;
}

/**
 * What a key does to the view (the table 4.3 of the plan; the arrows follow the screen): `{kind, arg}` for `wide_call` `act`, or null.
 * `e` is `{key, shiftKey, ctrlKey, metaKey, altKey}`.
 */
export function keyAct(e, horizontal, c) {
  if (e.ctrlKey || e.metaKey || e.altKey) return null;
  const later = horizontal ? 'ArrowRight' : 'ArrowUp';
  const earlier = horizontal ? 'ArrowLeft' : 'ArrowDown';
  const higher = horizontal ? 'ArrowDown' : 'ArrowRight';
  const lower = horizontal ? 'ArrowUp' : 'ArrowLeft';
  const k = e.key;
  if (k === later) return { kind: 'pan_time', arg: c.key_step };
  if (k === earlier) return { kind: 'pan_time', arg: -c.key_step };
  if (k === higher) return { kind: 'pan_freq', arg: c.key_step };
  if (k === lower) return { kind: 'pan_freq', arg: -c.key_step };
  if (k === 'PageUp') return { kind: 'pan_time', arg: c.page_step };
  if (k === 'PageDown') return { kind: 'pan_time', arg: -c.page_step };
  // + and - are the time on every layout (on some a plus needs Shift, on others not); the band has its own keys, [ and ]
  if (k === '+' || k === '=') return { kind: 'zoom_time', arg: 1 / c.zoom_step };
  if (k === '-' || k === '_') return { kind: 'zoom_time', arg: c.zoom_step };
  if (k === ']' || k === '}') return { kind: 'zoom_freq', arg: 1 / c.zoom_step };
  if (k === '[' || k === '{') return { kind: 'zoom_freq', arg: c.zoom_step };
  if (k === '0') return { kind: 'whole' };
  if (k === 'Home') return { kind: 'start' };
  if (k === 'End') return { kind: 'to_cursor' };
  return null;
}

/**
 * The wide-band view in the page. `deps`: `{post(msg, transfer), t(key, ...args), loc(text), colors(), style(), range(), auto(), horizontal()}`.
 * The answers of the worker come to [`WidePanel.onMessage`].
 */
export class WidePanel {
  constructor(canvas, deps) {
    this.canvas = canvas;
    this.d = deps;
    this.ctx = canvas.getContext('2d');
    this.ext = null;
    this.view = null;
    this.plane = 0;
    this.cursor = 0;
    this.follow = FOLLOW_AVAILABLE;
    this.playing = false; // the playback of a run goes (set by the page): a zoom of the time then follows the marker
    this.epoch = 0; // the number of the file that is open: the answers of the worker about another one are dropped
    this.beforeClick = null;
    this.lastClickAt = 0;
    this.lastMove = 0;
    this.state = 'closed'; // closed | building | ready | failed | cancelled
    this.message = '';
    this.detailPct = null;
    this.grid = null;
    this.mapGrid = null;
    this.consts = null;
    this.centerHz = null;
    this.seq = 0;
    this.calls = new Map();
    this.drag = null;
    this.viewSeq = 0;
    this.raf = 0;
    this.mapAt = 0;
    this.labels = new Map();
    this.picCache = null;
    this.listenId = null; // the track that is listened to (T43.8), drawn thicker
    this.tracks = []; // the tracks of a decoding run (cw_iq::scan::TrackLine): {id, t_first, t_last, bb_hz, rf_hz, snr_db_mean}
    this.sel = null; // the stretch and band chosen with Shift-drag: {t0, t1, f0, f1} (seconds, baseband Hz)
    canvas.addEventListener('pointerdown', (e) => this.pointerDown(e));
    canvas.addEventListener('pointermove', (e) => this.pointerMove(e));
    canvas.addEventListener('pointerup', (e) => this.pointerUp(e));
    canvas.addEventListener('pointercancel', () => (this.drag = null));
    canvas.addEventListener('pointerleave', () => {
      this.hover = null;
      this.requestDraw();
    });
    canvas.addEventListener('dblclick', () => {
      // one thing: the whole file in the view (the chosen stretch is removed with the cross of the row of the decoding, as in the program)
      // the first click of the double click put the marker there: it goes back
      if (this.beforeClick !== null) this.cursor = this.beforeClick;
      this.beforeClick = null;
      void this.act({ kind: 'whole' });
    });
    canvas.addEventListener('wheel', (e) => this.wheel(e), { passive: false });
    new ResizeObserver(() => this.requestView()).observe(canvas);
  }

  /** Asks the wasm (through the worker) for the rules of the view: JSON in, the parsed answer out. */
  call(request) {
    return new Promise((resolve) => {
      const id = ++this.seq;
      this.calls.set(id, resolve);
      this.d.post({ type: 'widecall', id, request: JSON.stringify(request) });
    });
  }

  /** Opens the recording: `bytes` (an ArrayBuffer of the file or its start) go to the worker, which builds the index. */
  open(bytes, name, xattr, centerHz) {
    this.close();
    this.epoch += 1;
    this.state = 'building';
    this.message = '';
    this.centerHz = centerHz;
    this.cursor = 0;
    this.follow = FOLLOW_AVAILABLE;
    this.d.post({ type: 'wideopen', bytes, name, xattr, epoch: this.epoch }, xattr ? [bytes, xattr] : [bytes]);
    this.requestDraw();
  }

  /** Closes the recording; the worker frees the index. */
  close() {
    if (this.state !== 'closed') this.d.post({ type: 'wideclose' });
    this.state = 'closed';
    this.epoch += 1; // what the worker still sends about the file that closed is not for the next one
    this.ext = null;
    this.view = null;
    this.grid = null;
    this.mapGrid = null;
    this.picCache = null;
    this.detailPct = null;
    this.labels.clear(); // the labels of the axes and of the readout are of the file that closed
    this.hover = null;
    this.beforeClick = null;
    this.tracks = [];
    this.sel = null;
  }

  /** The track that is listened to (an identifier) or null. */
  setListen(id) {
    this.listenId = id;
    this.requestDraw();
  }

  /** The tracks of the decoding run (an empty list clears them). */
  setTracks(list) {
    this.tracks = Array.isArray(list) ? list : [];
    this.requestDraw();
  }

  /** The chosen stretch and band, or null; `onSelect` of the deps hears of a new choice. */
  setSelection(sel) {
    this.sel = sel;
    this.requestDraw();
  }

  /** The marker follows the playback of a run; when the following is on, the view follows the marker (as the program: smoothly, the marker stays inside). */
  setPlayPos(t) {
    if (!Number.isFinite(t) || !this.ext) return;
    this.cursor = Math.min(this.ext.duration_s, Math.max(0, t));
    this.requestDraw();
    if (this.follow && !this.drag && this.view && !this.followBusy) void this.followMarker();
  }

  /** The view comes where the marker needs it (the rule is the one of the program, `WideView::following`, asked of the wasm). */
  async followMarker() {
    const v = this.view;
    if (!v || !this.ext) return;
    this.followBusy = true;
    try {
      const nv = await this.call({ op: 'following', cursor: this.cursor, ext: this.extRequest(), t0: v.t0, t1: v.t1, f0: v.f0, f1: v.f1 });
      // the view was moved by hand meanwhile (or the following was turned off): what came is of the old view
      if (nv.error || !this.follow || this.view !== v) return;
      if (nv.t0 !== v.t0 || nv.t1 !== v.t1 || nv.f0 !== v.f0 || nv.f1 !== v.f1) {
        this.view = nv;
        this.requestView();
      }
    } finally {
      this.followBusy = false;
    }
  }

  /** The track under the point `p` of the canvas (within `TRACK_HIT_PX`), or null. */
  trackAt(lay, p) {
    const v = this.view;
    if (!v) return null;
    let best = null;
    let bestD = this.touch ? TRACK_HIT_TOUCH_PX : TRACK_HIT_PX;
    for (const tr of this.tracks) {
      const a = timePos(lay, v, tr.t_first);
      const b = timePos(lay, v, tr.t_last);
      const f = freqPos(lay, v, tr.bb_hz);
      const [lo, hi] = a < b ? [a, b] : [b, a];
      const [along, across] = lay.horizontal ? [p.x, p.y] : [p.y, p.x];
      if (along < lo - TRACK_HIT_PX || along > hi + TRACK_HIT_PX) continue;
      const d = Math.abs(across - f);
      if (d <= bestD) {
        bestD = d;
        best = tr;
      }
    }
    return best;
  }

  /** The centre frequency typed for a file that has none (Hz, or null): only the labels of the axis change. */
  setCenter(hz) {
    this.centerHz = hz;
    if (this.ext) this.ext = { ...this.ext, center_hz: this.ext.center_hz_file ?? hz };
    this.labels.clear();
    this.requestDraw();
  }

  /** Stops the build; the picture keeps what is ready. */
  cancelBuild() {
    if (this.state !== 'building') return;
    this.d.post({ type: 'widecancel' });
    this.state = 'cancelled';
    this.requestDraw();
  }

  /** The answers of the worker. */
  async onMessage(m) {
    // an answer about another file than the open one (a late one of the file that closed) is dropped; the rules (`widecalled`) are
    // the same for every file
    if (m.type !== 'widecalled' && m.epoch !== undefined && m.epoch !== this.epoch) return;
    if (m.type === 'widecalled') {
      const r = this.calls.get(m.id);
      this.calls.delete(m.id);
      if (r) r(JSON.parse(m.answer));
    } else if (m.type === 'wideerror') {
      this.state = 'failed';
      this.message = m.message;
      this.requestDraw();
    } else if (m.type === 'wideprogress') {
      if (this.state === 'closed') return;
      await this.gotExtent(JSON.parse(m.extent));
      if (m.epoch !== undefined && m.epoch !== this.epoch) return; // the file changed while the rules were asked
      if (m.done && this.state === 'building') this.state = 'ready';
      this.requestView();
    } else if (m.type === 'widegrid') {
      if (m.tag === 'map') {
        this.mapGrid = m.ok ? m : null; // with `occ`: how busy every row is
      } else if (m.id === this.viewSeq) {
        this.grid = m.ok ? m : null;
        this.picCache = null;
        this.detailPct = m.detail ? null : this.detailPct;
      }
      this.requestDraw();
    } else if (m.type === 'widedetail') {
      if (m.id === this.viewSeq) {
        this.detailPct = m.total > 0 ? Math.floor((100 * m.done) / m.total) : null;
        this.requestDraw();
      }
    }
  }

  async gotExtent(e) {
    if (!this.consts) this.consts = await this.call({ op: 'constants' });
    const first = !this.ext;
    const withCenter = { ...e, center_hz_file: e.center_hz, center_hz: e.center_hz ?? this.centerHz };
    this.ext = withCenter;
    if (first) this.view = await this.call({ op: 'whole', ext: this.extRequest() });
  }

  extRequest() {
    const e = this.ext;
    return { duration_s: e.duration_s, fs_hz: e.fs_hz, usable_hz: e.usable_hz, center_hz: e.center_hz, start_unix: e.start_unix };
  }

  /** The size of the canvas in CSS pixels. */
  size() {
    const r = this.canvas.getBoundingClientRect();
    return { w: Math.max(1, Math.floor(r.width)), h: Math.max(1, Math.floor(r.height)) };
  }

  /** Asks the worker for the picture of the present view (and the map), once per frame. */
  requestView() {
    this.wantView = true; // a frame that was asked for only to draw (the pointer moved) must send the view too
    if (this.raf) return;
    this.raf = requestAnimationFrame(() => {
      this.raf = 0;
      if (this.wantView) this.sendView();
      this.wantView = false;
      this.draw();
    });
  }

  requestDraw() {
    if (this.raf || !this.ext) {
      if (!this.raf) this.draw();
      return;
    }
    this.raf = requestAnimationFrame(() => {
      this.raf = 0;
      if (this.wantView) this.sendView();
      this.wantView = false;
      this.draw();
    });
  }

  sendView() {
    if (!this.ext || !this.view || this.state === 'closed' || this.state === 'failed') return;
    if (this.canvas.getBoundingClientRect().width < 2) return; // hidden (a source runs over the file): the picture is asked for when it is shown again
    const { w, h } = this.size();
    const lay = layout(w, h, this.d.horizontal());
    const dpr = window.devicePixelRatio || 1;
    const along = Math.min(4096, Math.round((lay.horizontal ? lay.pic.w : lay.pic.h) * dpr));
    const v = this.view;
    // a pixel of the grid that is wider than the threshold of the thin tracks (in CSS px: the same on a screen of any density) is a
    // CSS pixel, so that the widened track is three CSS pixels wide (U6); a finer picture keeps the pixels of the screen
    const acrossCss = lay.horizontal ? lay.pic.h : lay.pic.w;
    const thin = this.consts && (v.f1 - v.f0) / Math.max(1, acrossCss) > this.consts.widen_above_hz_per_px;
    const across = Math.min(4096, Math.round(acrossCss * (thin ? 1 : dpr)));
    this.viewSeq += 1;
    this.d.post({ type: 'widerender', id: this.viewSeq, t0: v.t0, t1: v.t1, f0: v.f0, f1: v.f1, pxT: lay.horizontal ? along : along, pxF: across, plane: this.plane });
    const now = performance.now();
    if (now - this.mapAt > 400 || this.state === 'ready') {
      this.mapAt = now;
      const e = this.ext;
      const len = Math.min(4096, Math.round((lay.horizontal ? lay.map.w : lay.map.h) * dpr));
      this.d.post({ type: 'widerender', tag: 'map', id: 0, t0: 0, t1: e.duration_s, f0: -e.fs_hz / 2, f1: e.fs_hz / 2, pxT: len, pxF: 512, plane: this.plane }); // the map shows how busy a moment is: a fine grid in frequency
    }
  }

  /** Applies an action of the keys and the buttons about the middle of the view. */
  async act(a) {
    if (!this.view || !this.ext) return;
    const v = this.view;
    // a zoom of the time while the playback runs and the view follows the marker is made about the marker (it stays where it is on the
    // screen) and keeps the following; any other move stops the following, "to the marker" starts it (as the program)
    const followingZoom = a.kind === 'zoom_time' && this.follow && this.playing;
    const base = { ext: this.extRequest(), t0: v.t0, t1: v.t1, f0: v.f0, f1: v.f1 };
    const nv = followingZoom
      ? await this.call({ op: 'zoom_time', arg: a.arg, anchor: Math.min(1, Math.max(0, (this.cursor - v.t0) / (v.t1 - v.t0))), ...base })
      : await this.call({ op: 'act', kind: a.kind, arg: a.arg, cursor: this.cursor, ...base });
    if (nv.error) return;
    this.view = nv;
    this.follow = FOLLOW_AVAILABLE && (a.kind === 'to_cursor' || followingZoom);
    this.requestView();
    if (this.follow) void this.followMarker();
  }

  /** A key of the view; true when it was one (the caller stops the event). */
  async key(e) {
    if (!this.consts || this.state === 'closed' || this.state === 'failed') return false;
    if (e.key === 'Escape') {
      if (this.state === 'building') {
        this.cancelBuild();
        return true;
      }
      if (this.listenId !== null && this.d.onPickTrack) {
        this.d.onPickTrack(null);
        return true;
      }
      return false;
    }
    const a = keyAct(e, this.d.horizontal(), this.consts);
    if (!a) return false;
    void this.act(a);
    return true;
  }

  setPlane(plane) {
    if (this.plane === plane) return;
    this.plane = plane;
    this.grid = null;
    this.requestView();
  }

  local(e) {
    const r = this.canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  inRect(r, p) {
    return p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h;
  }

  pointerDown(e) {
    this.touch = e.pointerType === 'touch' || e.pointerType === 'pen';
    if (!this.view || e.button !== 0) return;
    const p = this.local(e);
    const lay = this.lay();
    // while a run goes on the choice is not changed (the frame and the fields describe that run): Shift-drag does nothing then
    if (e.shiftKey && this.d.selectLocked && this.d.selectLocked() && this.inRect(lay.pic, p)) return;
    if (e.shiftKey && this.inRect(lay.pic, p) && this.d.onSelect) {
      const t = timeAt(lay, this.view, p.x, p.y);
      const f = freqAt(lay, this.view, p.x, p.y);
      this.drag = { sel: true, x: p.x, y: p.y, t, f, moved: false };
    } else if (this.inRect(lay.map, p)) {
      this.drag = { map: true };
      this.mapMove(lay, p);
    } else if (this.inRect(lay.pic, p)) {
      this.drag = { x: p.x, y: p.y, moved: false, view: { ...this.view }, epoch: this.epoch };
    } else return;
    this.canvas.setPointerCapture(e.pointerId);
  }

  lay() {
    const { w, h } = this.size();
    return layout(w, h, this.d.horizontal());
  }

  async mapMove(lay, p) {
    // the view comes to the point of the map (its time; the band stays)
    const e = this.ext;
    const whole = { t0: 0, t1: e.duration_s, f0: -e.fs_hz / 2, f1: e.fs_hz / 2 };
    const t = Math.min(e.duration_s, Math.max(0, timeAt({ pic: lay.map, horizontal: lay.horizontal }, whole, p.x, p.y)));
    const v = this.view;
    const nv = await this.call({ op: 'centred_on', t, ext: this.extRequest(), t0: v.t0, t1: v.t1, f0: v.f0, f1: v.f1 });
    if (nv.error) return;
    this.view = nv;
    this.follow = false;
    this.requestView();
  }

  async pointerMove(e) {
    const p = this.local(e);
    this.hover = p;
    this.lastMove = performance.now();
    // the help of the picture shows when the pointer rests: a frame is due then
    clearTimeout(this.restTimer);
    this.restTimer = setTimeout(() => this.requestDraw(), REST_MS + 50);
    // the hint of the map (a native tooltip: the map is a strip of the canvas)
    const onMap = this.view && this.inRect(this.lay().map, p);
    const want = onMap ? this.d.t('wide_map_tip') : '';
    if (this.canvas.title !== want) this.canvas.title = want;
    if (this.drag && this.drag.sel) {
      const d = this.drag;
      if (!d.moved && Math.hypot(p.x - d.x, p.y - d.y) < SEL_MIN_PX) return undefined;
      d.moved = true;
      const lay = this.lay();
      const q = { x: Math.min(lay.pic.x + lay.pic.w, Math.max(lay.pic.x, p.x)), y: Math.min(lay.pic.y + lay.pic.h, Math.max(lay.pic.y, p.y)) };
      const t = timeAt(lay, this.view, q.x, q.y);
      const f = freqAt(lay, this.view, q.x, q.y);
      const dur = this.ext.duration_s;
      this.sel = { t0: Math.max(0, Math.min(d.t, t)), t1: Math.min(dur, Math.max(d.t, t)), f0: Math.min(d.f, f), f1: Math.max(d.f, f) };
      this.requestDraw();
      return undefined;
    }
    if (this.drag && this.drag.map) return this.mapMove(this.lay(), p);
    if (this.drag && this.view) {
      const lay = this.lay();
      const d = this.drag;
      const dx = p.x - d.x;
      const dy = p.y - d.y;
      if (!d.moved && Math.hypot(dx, dy) < 3) return;
      d.moved = true;
      const v0 = d.view;
      const st = v0.t1 - v0.t0;
      const sf = v0.f1 - v0.f0;
      const [dt, df] = lay.horizontal ? [(-dx * st) / lay.pic.w, (-dy * sf) / lay.pic.h] : [(dy * st) / lay.pic.h, (-dx * sf) / lay.pic.w];
      const nv = await this.call({ op: 'clamped', ext: this.extRequest(), t0: v0.t0 + dt, t1: v0.t1 + dt, f0: v0.f0 + df, f1: v0.f1 + df });
      // an answer that comes after the button was let go counts too: a quick drag ends where the pointer ended, as in the program. The worker
      // answers in the order it is asked, so a key or a click made later still wins. Only what is for a file that closed, or for the drag
      // before the present one, is dropped.
      if (nv.error || d.epoch !== this.epoch || (this.drag && this.drag !== d)) return;
      this.view = nv;
      this.follow = false;
      this.requestView();
      return;
    }
    this.requestDraw();
  }

  pointerUp(e) {
    const d = this.drag;
    this.drag = null;
    if (d && d.sel) {
      if (!d.moved) this.sel = null;
      if (this.d.onSelect) this.d.onSelect(this.sel);
      this.requestDraw();
      return;
    }
    if (d && !d.map && !d.moved && this.view) {
      const p = this.local(e);
      const lay = this.lay();
      if (this.inRect(lay.pic, p)) {
        // the marker before this click is kept, for the double click that follows a first click: it shows the whole file and leaves
        // the marker where it was
        const now = performance.now();
        const secondOfTwo = now - this.lastClickAt <= 500;
        if (!secondOfTwo) this.beforeClick = this.cursor;
        this.lastClickAt = now;
        this.touch = e.pointerType === 'touch' || e.pointerType === 'pen';
        this.cursor = Math.min(this.ext.duration_s, Math.max(0, timeAt(lay, this.view, p.x, p.y)));
        // the same click picks the track to listen to (T43.8)
        // (the second click of a double click shows the whole file: it does not toggle what the first one picked, as in the program)
        const picked = this.trackAt(lay, p);
        if (picked && this.d.onPickTrack && !secondOfTwo) this.d.onPickTrack(picked);
        this.requestDraw();
      }
    }
  }

  async wheel(e) {
    if (!this.view || !this.ext) return;
    e.preventDefault();
    const lay = this.lay();
    const p = this.local(e);
    const v = this.view;
    const d = e.deltaY !== 0 ? e.deltaY : e.deltaX;
    if (d === 0) return;
    const base = { ext: this.extRequest(), t0: v.t0, t1: v.t1, f0: v.f0, f1: v.f1 };
    let req;
    if (e.ctrlKey || e.metaKey) {
      const k = Math.pow(1.0015, d); // the factor of one wheel step (a pinch gesture sends ctrlKey too)
      const [ta, fa] = lay.horizontal
        ? [(p.x - lay.pic.x) / lay.pic.w, (p.y - lay.pic.y) / lay.pic.h]
        : [(lay.pic.y + lay.pic.h - p.y) / lay.pic.h, (p.x - lay.pic.x) / lay.pic.w];
      req = e.shiftKey ? { op: 'zoom_freq', arg: k, anchor: fa, ...base } : { op: 'zoom_time', arg: k, anchor: ta, ...base };
    } else if (e.shiftKey) {
      req = { op: 'pan_freq', arg: -d * 0.002, ...base };
    } else {
      req = { op: 'pan_time', arg: -d * 0.002, ...base };
    }
    const nv = await this.call(req);
    if (nv.error) return;
    this.view = nv;
    this.follow = false;
    this.requestView();
  }

  /** The text of a label asked of the wasm once (the axes are drawn from a cache so that a frame does not wait). */
  axis(op, key, req) {
    const hit = this.labels.get(key);
    if (hit) return hit;
    this.labels.set(key, { ticks: [], labels: [] });
    if (this.labels.size > 400) this.labels.clear();
    this.call({ op, ...req }).then((a) => {
      this.labels.set(key, a);
      this.requestDraw();
    });
    return this.labels.get(key);
  }

  /** Paints the canvas. */
  draw() {
    const c = this.canvas;
    const dpr = window.devicePixelRatio || 1;
    const { w, h } = this.size();
    if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
      c.width = Math.round(w * dpr);
      c.height = Math.round(h * dpr);
    }
    const ctx = this.ctx;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const colors = this.d.colors();
    const style = this.d.style() || DEFAULT_STYLE;
    const bg = style.bg || [0, 0, 0];
    ctx.fillStyle = colors.panel || '#111';
    ctx.fillRect(0, 0, w, h);
    const horizontal = this.d.horizontal();
    const lay = layout(w, h, horizontal);
    ctx.font = '12px system-ui, sans-serif';
    ctx.textBaseline = 'middle';
    ctx.fillStyle = `rgb(${bg[0]},${bg[1]},${bg[2]})`;
    ctx.fillRect(lay.pic.x, lay.pic.y, lay.pic.w, lay.pic.h);
    ctx.fillRect(lay.map.x, lay.map.y, lay.map.w, lay.map.h);
    if (!this.ext || !this.view) {
      this.note(ctx, lay, colors, this.state === 'failed' ? this.d.t('wide_failed', this.message) : this.d.t('wide_building', 0));
      return;
    }
    ctx.imageSmoothingEnabled = true;
    if (this.grid) this.blit(this.grid, lay.pic, style, horizontal, false, colors);
    if (this.mapGrid) this.blit(this.mapGrid, lay.map, style, horizontal, true, colors);
    // the brightness of the setting dims the picture only; the scanlines and the vignette of the CRT looks are over it (as the program)
    const dim = this.d.brightness ? this.d.brightness() : 1;
    if (dim < 1) {
      ctx.fillStyle = `rgba(0,0,0,${1 - dim})`;
      ctx.fillRect(lay.pic.x, lay.pic.y, lay.pic.w, lay.pic.h);
    }
    if (style.crt) crtOverlay(ctx, lay.pic, dpr);
    this.axes(ctx, lay, colors);
    this.overlay(ctx, lay, colors);
  }

  blit(grid, rect, style, horizontal, isMap, colors) {
    const span = this.view.f1 - this.view.f0;
    const widen = !isMap && this.consts && span / Math.max(1, grid.w) > this.consts.widen_above_hz_per_px;
    // what the picture was made from: the look (by its id), the contrast and Auto, the direction, the night (the picture in amber)
    const night = !!(colors && colors.night);
    const key = `${this.d.range()}|${this.d.auto()}|${horizontal}|${style.id || ''}|${widen}|${night}`;
    if (!grid.cache || grid.cacheKey !== key) {
      const made = isMap ? mapRgba(grid.occ || new Float32Array(0), style, horizontal) : gridRgba(grid, this.ext.offset_db, this.d.range(), this.d.auto(), style, horizontal, widen, this.consts);
      const img = night ? { ...made, rgba: amberRgba(made.rgba) } : made;
      const off = document.createElement('canvas');
      off.width = img.width;
      off.height = img.height;
      off.getContext('2d').putImageData(new ImageData(img.rgba, img.width, img.height), 0, 0);
      grid.cache = off;
      grid.cacheKey = key;
    }
    this.ctx.imageSmoothingEnabled = !widen; // a thin track is not smeared
    this.ctx.drawImage(grid.cache, rect.x, rect.y, rect.w, rect.h);
    this.ctx.imageSmoothingEnabled = true;
  }

  axes(ctx, lay, colors) {
    const v = this.view;
    const e = this.ext;
    const dim = colors.text || '#ddd';
    const horizontal = lay.horizontal;
    const { pic } = lay;
    ctx.fillStyle = dim;
    ctx.strokeStyle = dim;
    ctx.lineWidth = 1;
    const meas = (s) => ctx.measureText(s).width;
    // frequency
    const flen = horizontal ? pic.h : pic.w;
    // the width of a label is measured from the text it will have (the digits of the top of the band at the decimals of the step, and
    // the unit that the last label carries), as the program does; the decimals follow the step as `cw_iq::wideview::freq_label`
    const topKhz = ((e.center_hz ?? 0) + Math.min(v.f1, e.fs_hz / 2)) / 1000;
    const sample = (s) => `${topKhz.toFixed(s >= 1000 ? 0 : s >= 100 ? 1 : s >= 10 ? 2 : 3)} kHz`;
    const fstep = pickStep(this.fsteps(), v.f1 - v.f0, flen, (s) => (horizontal ? 14 : meas(this.d.loc(sample(s)))), 14);
    const fa = this.axis('freq_axis', `f|${v.f0}|${v.f1}|${e.center_hz}|${fstep}`, { f0: v.f0, f1: v.f1, center: e.center_hz, step: fstep });
    fa.ticks.forEach((f, i) => {
      const p = freqPos(lay, v, f);
      // a faint line over the picture: the eye goes from a track to its number
      ctx.save();
      ctx.globalAlpha = 0.14;
      ctx.beginPath();
      if (horizontal) {
        ctx.moveTo(pic.x, p);
        ctx.lineTo(pic.x + pic.w, p);
      } else {
        ctx.moveTo(p, pic.y);
        ctx.lineTo(p, pic.y + pic.h);
      }
      ctx.stroke();
      ctx.restore();
      let text = fa.labels[i];
      if (i + 1 === fa.ticks.length && e.center_hz != null) text += ' kHz';
      if (horizontal) {
        ctx.beginPath();
        ctx.moveTo(pic.x - 4, p);
        ctx.lineTo(pic.x, p);
        ctx.stroke();
        const hh = 7;
        ctx.textAlign = 'right';
        ctx.fillText(this.d.loc(text), pic.x - 6, Math.min(pic.y + pic.h - hh, Math.max(pic.y + hh, p)));
      } else {
        ctx.beginPath();
        ctx.moveTo(p, pic.y + pic.h);
        ctx.lineTo(p, pic.y + pic.h + 4);
        ctx.stroke();
        const wdt = meas(text);
        ctx.textAlign = p + wdt / 2 > pic.x + pic.w ? 'right' : p - wdt / 2 < pic.x ? 'left' : 'center';
        ctx.fillText(this.d.loc(text), p, pic.y + pic.h + 11);
      }
    });
    // the kHz between the labels, when they are at least 8 px apart
    if (fstep >= 2000 && (1000 / (v.f1 - v.f0)) * flen >= 8) {
      const minor = this.axis('freq_axis', `m|${v.f0}|${v.f1}|${e.center_hz}`, { f0: v.f0, f1: v.f1, center: e.center_hz, step: 1000 });
      ctx.save();
      ctx.globalAlpha = 0.6;
      for (const f of minor.ticks) {
        const p = freqPos(lay, v, f);
        ctx.beginPath();
        if (horizontal) {
          ctx.moveTo(pic.x - 3, p);
          ctx.lineTo(pic.x, p);
        } else {
          ctx.moveTo(p, pic.y + pic.h);
          ctx.lineTo(p, pic.y + pic.h + 3);
        }
        ctx.stroke();
      }
      ctx.restore();
    }
    // time
    const tlen = horizontal ? pic.w : pic.h;
    const tstep = pickStep(this.tsteps(), v.t1 - v.t0, tlen, () => (horizontal ? meas('00:00:00') : 14), 14);
    const ta = this.axis('time_axis', `t|${v.t0}|${v.t1}|${e.start_unix}|${tstep}`, { t0: v.t0, t1: v.t1, start: e.start_unix, step: tstep });
    ta.ticks.forEach((t, i) => {
      if (t < 0 || t > e.duration_s) return;
      const p = timePos(lay, v, t);
      if (horizontal) {
        ctx.beginPath();
        ctx.moveTo(p, pic.y + pic.h);
        ctx.lineTo(p, pic.y + pic.h + 4);
        ctx.stroke();
        // the first and the last label keep inside the strip
        const wdt = meas(ta.labels[i]);
        ctx.textAlign = p + wdt / 2 > pic.x + pic.w ? 'right' : p - wdt / 2 < pic.x ? 'left' : 'center';
        ctx.fillText(ta.labels[i], p, pic.y + pic.h + 11);
      } else {
        ctx.beginPath();
        ctx.moveTo(pic.x - 4, p);
        ctx.lineTo(pic.x, p);
        ctx.stroke();
        ctx.textAlign = 'right';
        ctx.fillText(ta.labels[i], pic.x - 6, Math.min(pic.y + pic.h - 7, Math.max(pic.y + 7, p)));
      }
    });
  }

  fsteps() {
    if (!this._fsteps) {
      this._fsteps = [];
      this.call({ op: 'freq_steps' }).then((s) => {
        this._fsteps = s;
        this.requestDraw();
      });
    }
    return this._fsteps.length ? this._fsteps : [1e4];
  }

  tsteps() {
    return this.consts ? this.consts.time_steps : [60];
  }

  /** The rectangle `{x, y, w, h}` of the picture that the seconds `a..b` cover, across its whole width. */
  timeBand(lay, v, a, b) {
    const { pic, horizontal } = lay;
    const p1 = timePos(lay, v, a);
    const p2 = timePos(lay, v, b);
    const lo = Math.max(Math.min(p1, p2), horizontal ? pic.x : pic.y);
    const hi = Math.min(Math.max(p1, p2), horizontal ? pic.x + pic.w : pic.y + pic.h);
    return horizontal ? { x: lo, y: pic.y, w: Math.max(0, hi - lo), h: pic.h } : { x: pic.x, y: lo, w: pic.w, h: Math.max(0, hi - lo) };
  }

  /** A gap: a line in the colour of warnings when it is thin (a hatch of a thin strip is a dotted line like a grid line), else hatched. */
  paintZone(ctx, r, horizontal, minPx) {
    const thick = horizontal ? r.w : r.h;
    if (thick <= 0) return;
    if (thick < minPx) {
      ctx.save();
      ctx.strokeStyle = WARN;
      ctx.lineWidth = 1;
      ctx.setLineDash([4, 3]); // dashed and thin: a continuous orange line is the cursor's
      ctx.beginPath();
      if (horizontal) {
        ctx.moveTo(r.x + r.w / 2, r.y);
        ctx.lineTo(r.x + r.w / 2, r.y + r.h);
      } else {
        ctx.moveTo(r.x, r.y + r.h / 2);
        ctx.lineTo(r.x + r.w, r.y + r.h / 2);
      }
      ctx.stroke();
      ctx.restore();
      return;
    }
    ctx.save();
    ctx.beginPath();
    ctx.rect(r.x, r.y, r.w, r.h);
    ctx.clip();
    ctx.fillStyle = 'rgba(0,0,0,0.35)';
    ctx.fillRect(r.x, r.y, r.w, r.h);
    ctx.strokeStyle = 'rgba(255,255,255,0.4)';
    ctx.lineWidth = 1;
    ctx.beginPath();
    for (let x = r.x - r.h; x < r.x + r.w; x += 6) {
      ctx.moveTo(x, r.y + r.h);
      ctx.lineTo(x + r.h, r.y);
    }
    ctx.stroke();
    ctx.restore();
  }

  overlay(ctx, lay, colors) {
    const v = this.view;
    const e = this.ext;
    const { pic, map, horizontal } = lay;
    const label = colors.label || '#fff';
    const minPx = this.consts ? this.consts.hatch_min_px : 6;
    // outside the usable band: dimmed (the hint is under the pointer)
    const dimBand = (f0, f1) => {
      const a = freqPos(lay, v, f0);
      const b = freqPos(lay, v, f1);
      const lo = Math.max(Math.min(a, b), horizontal ? pic.y : pic.x);
      const hi = Math.min(Math.max(a, b), horizontal ? pic.y + pic.h : pic.x + pic.w);
      if (hi - lo < 0.5) return null;
      const r = horizontal ? { x: pic.x, y: lo, w: pic.w, h: hi - lo } : { x: lo, y: pic.y, w: hi - lo, h: pic.h };
      ctx.fillStyle = 'rgba(0,0,0,0.43)';
      ctx.fillRect(r.x, r.y, r.w, r.h);
      return r;
    };
    const bands = [dimBand(-e.fs_hz, -e.usable_hz), dimBand(e.usable_hz, e.fs_hz)].filter(Boolean);
    let tip = null;
    const hv = this.hover;
    const inside = (r, p) => p && p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h;
    for (const r of bands) if (inside(r, hv)) tip = this.d.t('wide_unusable_tip');
    // gaps and the zeros at the edges of the recording
    for (const [a, b, pad] of e.zones || []) {
      if (b < v.t0 || a > v.t1) continue;
      const r = this.timeBand(lay, v, a, b);
      this.paintZone(ctx, r, horizontal, minPx);
      const grown = { x: r.x - 2, y: r.y - 2, w: r.w + 4, h: r.h + 4 };
      if (inside(grown, hv)) {
        const secs = this.d.loc(String(Math.round((b - a) * (b - a < 10 ? 10 : 1)) / (b - a < 10 ? 10 : 1)));
        tip = this.d.t(pad ? 'wide_pad_tip' : 'wide_gap_tip', secs);
      }
    }
    // the tracks of a decoding run, and the stretch that Shift-drag chose
    this.drawTracks(ctx, lay, colors);
    // the cursor: a dark halo under the line, and a marker on the time axis
    if (this.cursor >= v.t0 && this.cursor <= v.t1) {
      const p = timePos(lay, v, this.cursor);
      const line = (width, style) => {
        ctx.strokeStyle = style;
        ctx.lineWidth = width;
        ctx.beginPath();
        if (horizontal) {
          ctx.moveTo(p, pic.y);
          ctx.lineTo(p, pic.y + pic.h);
        } else {
          ctx.moveTo(pic.x, p);
          ctx.lineTo(pic.x + pic.w, p);
        }
        ctx.stroke();
      };
      line(3.5, 'rgba(0,0,0,0.5)');
      line(1.5, label);
      ctx.fillStyle = label;
      ctx.beginPath();
      if (horizontal) {
        ctx.moveTo(p - 4, pic.y + pic.h);
        ctx.lineTo(p + 4, pic.y + pic.h);
        ctx.lineTo(p, pic.y + pic.h + 6);
      } else {
        ctx.moveTo(pic.x, p - 4);
        ctx.lineTo(pic.x, p + 4);
        ctx.lineTo(pic.x - 6, p);
      }
      ctx.fill();
    }
    // the map is a strip of time: gaps as lines, the view as a filled frame, the cursor
    const whole = { t0: 0, t1: e.duration_s, f0: -e.fs_hz / 2, f1: e.fs_hz / 2 };
    const ml = { pic: map, horizontal };
    ctx.strokeStyle = WARN;
    ctx.lineWidth = 1.5;
    for (const [a, b, pad] of e.zones || []) {
      if (pad) continue;
      const p = (timePos(ml, whole, a) + timePos(ml, whole, b)) / 2;
      ctx.beginPath();
      if (horizontal) {
        ctx.moveTo(p, map.y);
        ctx.lineTo(p, map.y + map.h);
      } else {
        ctx.moveTo(map.x, p);
        ctx.lineTo(map.x + map.w, p);
      }
      ctx.stroke();
    }
    const a = timePos(ml, whole, v.t0);
    const b = timePos(ml, whole, v.t1);
    const [x0, y0, ww, hh] = horizontal ? [Math.min(a, b), map.y, Math.abs(b - a), map.h] : [map.x, Math.min(a, b), map.w, Math.abs(b - a)];
    ctx.fillStyle = 'rgba(255,255,255,0.18)';
    ctx.fillRect(x0, y0, ww, hh);
    ctx.strokeStyle = label;
    ctx.lineWidth = 1.5;
    ctx.strokeRect(x0 + 0.5, y0 + 0.5, Math.max(0, ww - 1), Math.max(0, hh - 1));
    const cp = timePos(ml, whole, this.cursor);
    for (const [width, style] of [[3, 'rgba(0,0,0,0.5)'], [1.5, label]]) {
      ctx.strokeStyle = style;
      ctx.lineWidth = width;
      ctx.beginPath();
      if (horizontal) {
        ctx.moveTo(cp, map.y);
        ctx.lineTo(cp, map.y + map.h);
      } else {
        ctx.moveTo(map.x, cp);
        ctx.lineTo(map.x + map.w, cp);
      }
      ctx.stroke();
    }
    // what is under the pointer: the frequency and the time (with the hint of a gap or of the edge of the band)
    if (hv && inside(pic, hv)) {
      const f = freqAt(lay, v, hv.x, hv.y);
      const t = Math.min(e.duration_s, Math.max(0, timeAt(lay, v, hv.x, hv.y)));
      const tk = this.labels.get(`k|${Math.floor(t)}|${e.start_unix}`);
      if (tk === undefined) {
        this.labels.set(`k|${Math.floor(t)}|${e.start_unix}`, '');
        this.call({ op: 'clock', t: Math.floor(t), start: e.start_unix }).then((c) => {
          this.labels.set(`k|${Math.floor(t)}|${e.start_unix}`, c);
          this.requestDraw();
        });
      }
      // kHz with three decimals (the hertz), as the program's readout
      const khz = this.d.loc((((e.center_hz ?? 0) + f) / 1000).toFixed(3).replace('-', '\u2212'));
      let text = `${khz} kHz · ${tk || ''}`;
      const under = this.trackAt(lay, hv);
      if (under) text += ` · ${this.d.loc((((e.center_hz ?? 0) + under.bb_hz) / 1000).toFixed(3).replace('-', '\u2212'))} kHz · SNR ${this.d.loc(under.snr_db_mean.toFixed(0))} dB · ${this.d.t('iq_listen_hover')}`;
      if (tip) text += ` · ${tip}`;
      this.lastReadout = text; // what the pointer reads (the tests look at it)
      ctx.textAlign = 'left';
      const wd = ctx.measureText(text).width + 8;
      let x = hv.x + 14;
      if (x + wd > pic.x + pic.w) x = hv.x - 14 - wd;
      const y = Math.min(pic.y + pic.h - 18, Math.max(pic.y + 2, hv.y - 22));
      ctx.fillStyle = 'rgba(0,0,0,0.65)';
      ctx.fillRect(x, y, wd, 16);
      ctx.fillStyle = colors.label || '#fff';
      ctx.fillText(text, x + 4, y + 8);
    }
    // the clock of the cursor is in the bar (it covered the tracks in the corner); here only the notes
    const key = `c|${Math.round(this.cursor * 10)}|${e.start_unix}`;
    let clock = this.labels.get(key);
    if (clock === undefined) {
      this.labels.set(key, '');
      Promise.all([this.call({ op: 'clock', t: this.cursor, start: e.start_unix }), this.call({ op: 'length', t: this.cursor }), this.call({ op: 'length', t: e.duration_s })]).then(([c, l, d]) => {
        this.labels.set(key, `${c} · ${l} / ${d}`);
        this.requestDraw();
      });
      clock = '';
    }
    if (this.d.readout) this.d.readout(clock);
    const lines = [];
    if (e.center_hz == null) lines.push(this.d.t('wide_center_unknown'));
    if (this.state === 'building') lines.push(this.d.t('wide_building', Math.floor(100 * e.progress)));
    else if (this.state === 'cancelled') lines.push(this.d.t('wide_cancelled', Math.floor(100 * e.progress)));
    else if (this.detailPct !== null && this.detailPct < 100) lines.push(this.d.t('wide_detail', this.detailPct));
    // the file is a piece of a large one: said here too, because the data of the file may be put away
    if (this.d.fragmentNote) {
      const note = this.d.fragmentNote();
      if (note) lines.push(note);
    }
    lines.forEach((text, i) => this.tag(ctx, pic.x + 6, pic.y + 6 + i * 18, text, colors));
    // the help of the picture: when the pointer rests, at the top right (a tooltip at the pointer would cover the axes)
    if (hv && inside(pic, hv) && !this.drag && performance.now() - this.lastMove >= REST_MS) this.helpTip(ctx, pic, this.tracks.length ? `${this.d.t('wide_view_tip')} ${this.d.t('wide_view_tip_track')}` : this.d.t('wide_view_tip'));
  }

  /** The lines of the tracks (a line from the first to the last time of each, at its frequency) and the chosen rectangle. */
  drawTracks(ctx, lay, colors) {
    const v = this.view;
    const { pic, horizontal } = lay;
    ctx.save();
    ctx.beginPath();
    ctx.rect(pic.x, pic.y, pic.w, pic.h);
    ctx.clip();
    const hit = this.hover ? this.trackAt(lay, this.hover) : null;
    const sel = this.sel;
    // a line beside its signal (not over it), cut to the chosen stretch; the tracks outside the choice are grey
    const side = 4;
    for (const tr of this.tracks) {
      const inside = !sel || (tr.bb_hz >= sel.f0 && tr.bb_hz <= sel.f1 && tr.t_last >= sel.t0 && tr.t_first <= sel.t1);
      const t0 = sel && inside ? Math.max(tr.t_first, sel.t0) : tr.t_first;
      const t1 = sel && inside ? Math.min(tr.t_last, sel.t1) : tr.t_last;
      const a = timePos(lay, v, t0);
      const b = timePos(lay, v, t1);
      const f = freqPos(lay, v, tr.bb_hz) + side;
      const line = (width, style) => {
        ctx.strokeStyle = style;
        ctx.lineWidth = width;
        ctx.beginPath();
        if (horizontal) {
          ctx.moveTo(a, f);
          ctx.lineTo(b, f);
        } else {
          ctx.moveTo(f, a);
          ctx.lineTo(f, b);
        }
        ctx.stroke();
      };
      const hovered = tr === hit;
      const heard = tr.id === this.listenId;
      line(heard ? 6 : hovered ? 3.5 : 2.5, 'rgba(0,0,0,0.32)');
      line(heard ? 4 : hovered ? 2 : 1, heard ? '#ffd24a' : inside ? (colors.night ? 'rgba(224,168,114,0.8)' : 'rgba(79,209,197,0.8)') : 'rgba(170,170,170,0.65)');
    }
    const s = this.sel;
    if (s) {
      const ta = timePos(lay, v, s.t0);
      const tb = timePos(lay, v, s.t1);
      const fa = freqPos(lay, v, s.f0);
      const fb = freqPos(lay, v, s.f1);
      const [x0, x1, y0, y1] = horizontal ? [Math.min(ta, tb), Math.max(ta, tb), Math.min(fa, fb), Math.max(fa, fb)] : [Math.min(fa, fb), Math.max(fa, fb), Math.min(ta, tb), Math.max(ta, tb)];
      ctx.fillStyle = 'rgba(255,255,255,0.12)';
      ctx.fillRect(x0, y0, x1 - x0, y1 - y0);
      ctx.setLineDash([5, 3]);
      ctx.strokeStyle = colors.label || '#fff';
      ctx.lineWidth = 1.5;
      ctx.strokeRect(x0 + 0.5, y0 + 0.5, Math.max(0, x1 - x0 - 1), Math.max(0, y1 - y0 - 1));
    }
    ctx.restore();
  }

  /** A box of wrapped text at the bottom right corner of the picture. */
  helpTip(ctx, pic, text) {
    const maxW = Math.min(440, pic.w * 0.6);
    const rows = [];
    let line = '';
    for (const word of text.split(' ')) {
      const trial = line ? `${line} ${word}` : word;
      if (line && ctx.measureText(trial).width > maxW) {
        rows.push(line);
        line = word;
      } else line = trial;
    }
    if (line) rows.push(line);
    const w = Math.max(...rows.map((r) => ctx.measureText(r).width)) + 12;
    const h = rows.length * 16 + 6;
    const x = pic.x + pic.w - w - 8;
    const y = pic.y + pic.h - h - 8; // at the bottom: the top of the picture stays uncovered
    ctx.fillStyle = 'rgba(0,0,0,0.7)';
    ctx.fillRect(x, y, w, h);
    ctx.fillStyle = '#fff';
    ctx.textAlign = 'left';
    rows.forEach((r, i) => ctx.fillText(r, x + 6, y + 11 + i * 16));
  }

  tag(ctx, x, y, text, colors) {
    ctx.textAlign = 'left';
    const w = ctx.measureText(text).width + 8;
    ctx.fillStyle = 'rgba(0,0,0,0.6)';
    ctx.fillRect(x, y, w, 16);
    ctx.fillStyle = colors.label || '#fff'; // the backing is dark in every theme, so the text is light (as the program's notes)
    ctx.fillText(text, x + 4, y + 8);
  }

  note(ctx, lay, colors, text) {
    this.tag(ctx, lay.pic.x + 6, lay.pic.y + 6, text, colors);
  }
}
