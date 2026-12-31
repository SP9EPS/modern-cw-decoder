// The picture of a zoomed waterfall and the gestures that move it (FUNC8, SPEC §36). The finer spectrum is made in the decoder's worker (`WebZoom`); here
// its columns are kept beside those of `LevelHistory` and coloured. The program has the same in crates/cw-app/src/wf_zoom.rs.
import { ROWS, scaleOf, unitOf } from './waterfall-levels.js';
import { PAN_PART, ZOOM_STEP, isFine, panView, pieceEdges, pieceOf, pieceServes, pieceStep, viewAround, wheelTimes, zoomView } from './zoom.js';

/** The noise in the window of the finer spectrum, twice as long as today's, lies so much lower, dB: the dark end of the scale goes down by it. */
const QUIETER_DB = 3.01;
/** The distance of two columns of today's picture, Hz. */
const COARSE_HZ = 7.8125;

const mod = (n) => n % ROWS;

/** The value at `hz` of levels `n` long from `at` of `db`, whose first stands at `first` Hz and which are `step` apart, stretched; NaN outside. */
function between(db, at, n, first, step, hz) {
  const p = (hz - first) / step;
  if (p < -0.5 || p > n - 0.5) return NaN;
  const q = Math.min(n - 1, Math.max(0, p));
  const i = Math.floor(q);
  const a = db[at + i];
  return a + (q - i) * (db[at + Math.min(i + 1, n - 1)] - a);
}

/** The columns of the finer picture; a column stands at its number modulo `ROWS`, as in the history. */
export class FinePicture {
  /** `send({id, piece, columns})` tells the worker what to make. */
  constructor(history, send) {
    this.history = history;
    this.send = send;
    this.id = 0;
    this.piece = null;
    this.db = null;
    this.seq = 0; // the number of the newest column, from 1
    this.cols = Array.from({ length: ROWS }, () => ({ seq: 0, no: 0, rows: 0, done: false }));
    this.ask = false; // columns are missing that the worker was not asked for
    this.live = null; // the column being made of the finer rows that come with the spectrum: {no, rows, db}
    this.canvas = document.createElement('canvas');
    this.dirty = false;
    // FUNC8.5: while a stopped picture is seen, the columns of the live one wait here ({history, cols, seq, db}); the fields above are those that are seen
    this.stash = null;
  }

  /** Runs `act` on the columns of the live picture, whichever picture is seen. */
  onLive(act) {
    if (!this.stash) return act();
    const seen = this.swap(this.stash);
    this.stash = null;
    try {
      return act();
    } finally {
      this.stash = this.swap(seen);
    }
  }

  /** Puts `set` in the place of the columns that are seen and gives those back. */
  swap(set) {
    const was = { history: this.history, cols: this.cols, seq: this.seq, db: this.db };
    Object.assign(this, set);
    return was;
  }

  /**
   * The picture that is seen: a stopped one, `{history, columns: [{seq, no, rows}]}` whose newest column is `columns.at(-1)`, or the live one (null). The
   * columns that the other picture already has are copied; those that miss are asked for.
   */
  see(past) {
    if (!past && !this.stash) return;
    const live = this.stash ?? this.swap({});
    const before = this.stash ? this.swap({}) : null;
    this.stash = null;
    if (!past) {
      this.swap(live);
      if (this.piece && !this.db) this.restore([before]);
    } else {
      const cols = Array.from({ length: ROWS }, () => ({ seq: 0, no: 0, rows: 0, done: false }));
      for (const c of past.columns) cols[mod(c.seq)] = { seq: c.seq, no: c.no, rows: c.rows, done: false };
      this.swap({ history: past.history, cols, seq: past.columns.at(-1)?.seq ?? 0, db: null });
      if (this.piece) this.restore([before, live]);
      // the finer columns of the live picture are not kept while it is not seen (they are made again from the sound): the memory of one picture, not two
      this.stash = { ...live, db: null };
      for (const c of live.cols) c.done = false;
    }
    if (this.piece) this.tell();
    this.dirty = true;
  }

  /** New finer levels for the columns that are seen: copied from a set that has them (`others`), else something stands in until they come. */
  restore(others) {
    const n = this.piece.cols;
    this.db = new Float32Array(ROWS * n);
    for (const c of this.cols) {
      if (c.seq === 0) continue;
      c.done = false;
      const from = others.map((s) => s && { db: s.db, c: s.cols[mod(c.seq)] }).find((s) => s?.db?.length === ROWS * n && s.c.seq === c.seq && s.c.done);
      if (from) {
        this.db.set(from.db.subarray(mod(c.seq) * n, (mod(c.seq) + 1) * n), mod(c.seq) * n);
        c.done = true;
      } else this.standIn(c, null);
    }
  }

  /** The levels of these columns of the stopped picture have come: what stands in for the finer ones is made of them. */
  arrived(seqs) {
    if (!this.piece) return;
    for (const s of seqs) {
      const c = this.cols[mod(s)];
      if (c.seq === s && !c.done) this.standIn(c, null);
    }
  }

  /** The piece for `view`, or none (null: nobody is zoomed in). What was there stays until the columns of the new piece come. */
  show(view) {
    const wanted = view && isFine(view) ? view : null;
    if (!wanted) {
      if (!this.piece) return;
      this.piece = this.db = this.live = null;
      this.tell();
      return;
    }
    if (this.piece && pieceServes(this.piece, wanted)) return;
    const old = this.piece && { piece: this.piece, db: this.db };
    this.piece = pieceOf(wanted);
    this.db = new Float32Array(ROWS * this.piece.cols);
    this.live = null;
    for (const c of this.cols) if (c.seq > 0) this.standIn(c, old);
    this.tell();
  }

  /** Tells the worker the piece and the columns that are missing, the newest first. */
  tell() {
    this.id += 1;
    this.dirty = true;
    this.askNow();
  }

  askNow() {
    this.ask = false;
    const columns = [];
    if (this.piece) {
      for (let s = this.seq; s > Math.max(0, this.seq - ROWS); s--) {
        const c = this.cols[mod(s)];
        if (c.seq === s && !c.done && c.no > 0) columns.push(c.no, c.rows);
      }
    }
    this.send({ id: this.id, piece: this.piece, columns });
  }

  /** A new worker has no sound of the columns that are there, and was told nothing. */
  newWorker() {
    for (const c of this.cols) c.no = 0;
    this.live = null;
    if (this.piece) this.tell();
  }

  /** The finer row (dB) of the decoder row `no`, which came with the next one. */
  row(no, db, at) {
    const n = this.piece.cols;
    if (!this.live || this.live.no !== no - 1) this.live = { no, rows: 0, db: new Float32Array(n).fill(-Infinity) };
    const l = this.live;
    for (let i = 0; i < n; i++) if (db[at + i] > l.db[i]) l.db[i] = db[at + i];
    l.no = no;
    l.rows += 1;
  }

  /** The history of the live picture has a new column of `rows` decoder rows up to the row `no` (0: it has no sound). */
  column(no, rows) {
    const { ask, dirty } = this;
    const stopped = this.stash !== null;
    this.onLive(() => this.addColumn(no, rows));
    // the picture that is seen stands: nothing of it is drawn or asked for anew
    if (stopped) Object.assign(this, { ask, dirty });
  }

  addColumn(no, rows) {
    this.seq += 1;
    const c = this.cols[mod(this.seq)];
    Object.assign(c, { seq: this.seq, no, rows, done: false });
    const live = this.live;
    this.live = null;
    if (!this.piece || !this.db) return; // (the live picture behind a stopped one has no finer levels)
    if (live && live.no === no && live.rows === rows) {
      this.put(c, live.db, 0);
      return;
    }
    this.standIn(c, null);
    if (no > 0) this.ask = true;
  }

  /** The answer of the worker: `columns` as in the question, `db` the levels one after the other. */
  made({ id, columns, db }) {
    if (id !== this.id || !this.piece) return;
    const n = this.piece.cols;
    const all = new Float32Array(db);
    for (let i = 0; i * n < all.length; i++) {
      const c = this.cols.find((x) => x.seq > 0 && x.no === columns[2 * i] && x.rows === columns[2 * i + 1]);
      if (c) this.put(c, all, i * n);
    }
  }

  put(c, from, at) {
    const n = this.piece.cols;
    this.db.set(from.subarray(at, at + n), mod(c.seq) * n);
    c.done = true;
    this.dirty = true;
  }

  /** The place in the history of the column `c`. */
  placeOf(c) {
    return (this.history.head + 2 * ROWS - 1 - (this.seq - c.seq)) % ROWS;
  }

  /** Until a column is made: that of the piece before (`old`), else today's levels where they have the same colour on the finer scale. */
  standIn(c, old) {
    const { cols, first } = this.piece;
    const step = pieceStep(this.piece);
    const h = this.history;
    const src = this.placeOf(c);
    const scale = h.scaleAt(src, this.range, this.auto);
    for (let i = 0; i < cols; i++) {
      const hz = (first + i) * step;
      let v = old ? between(old.db, mod(c.seq) * old.piece.cols, old.piece.cols, old.piece.first * pieceStep(old.piece), pieceStep(old.piece), hz) : NaN;
      if (Number.isNaN(v)) {
        const db = between(h.db, src * h.cols, h.cols, 26 * COARSE_HZ, COARSE_HZ, hz);
        v = scale.lo - QUIETER_DB + (((Number.isNaN(db) ? h.db[src * h.cols] : db) - scale.lo) / scale.span) * (scale.span + QUIETER_DB);
      }
      this.db[mod(c.seq) * cols + i] = v;
    }
    c.done = false;
    this.dirty = true;
  }

  /** The columns in the picture, the newest first, with their scale. */
  *columns(range, auto) {
    for (let age = 0; age < this.history.rows; age++) {
      const c = this.cols[mod(this.seq - age + ROWS)];
      if (c.seq !== this.seq - age || c.seq === 0) return;
      if (!c.done && this.history.blank?.[this.placeOf(c)]) continue;
      const { lo, span } = this.history.scaleAt(this.placeOf(c), range, auto);
      yield { age, at: mod(c.seq) * this.piece.cols, lo: lo - QUIETER_DB, span: span + QUIETER_DB };
    }
  }

  /** Draws the picture on its canvas in the colours of `style`, turned when `horizontal`; `tint(rgba)` changes the colours (the night). */
  paint(range, auto, style, horizontal, tint) {
    const n = this.piece.cols;
    const [w, h] = horizontal ? [ROWS, n] : [n, ROWS];
    if (this.canvas.width !== w || this.canvas.height !== h) Object.assign(this.canvas, { width: w, height: h });
    const image = new ImageData(w, h);
    const cells = new Uint32Array(image.data.buffer);
    const lut = new Uint8ClampedArray(256 * 4);
    const colours = (fade) => {
      for (let i = 0; i < 256; i++) {
        for (let k = 0; k < 3; k++) lut[4 * i + k] = Math.round(style.lut[3 * i + k] + (style.bg[k] - style.lut[3 * i + k]) * fade);
        lut[4 * i + 3] = 255;
      }
      return new Uint32Array((tint ? tint(lut) : lut).buffer);
    };
    let row = null;
    cells.fill(colours(1)[0]); // the ground
    for (const { age, at, lo, span } of this.columns(range, auto)) {
      if (!row || style.fade > 0) row = colours((age / ROWS) * style.fade);
      const [from, by] = horizontal ? [ROWS - 1 - age, ROWS] : [age * n, 1];
      const k = 255 / span;
      for (let i = 0; i < n; i++) {
        const u = (this.db[at + i] - lo) * k + 0.5;
        cells[from + i * by] = row[u > 0 ? Math.min(255, u) | 0 : 0];
      }
    }
    this.canvas.getContext('2d').putImageData(image, 0, 0);
    this.dirty = false;
  }

  /** The part of the picture that `view` is, as fractions. */
  part(view) {
    const [a, b] = pieceEdges(this.piece);
    return [(view[0] - a) / (b - a), (view[1] - a) / (b - a)];
  }

  /** `LevelHistory.unitsRow` of the finer picture; a point is the loudest level up to the next one, so that no thin trace falls between two. */
  unitsRow(age, range, auto, n, from, to) {
    const out = new Float64Array(n);
    let col = null;
    for (const c of this.columns(range, auto)) {
      if (c.age === age) {
        col = c;
        break;
      }
    }
    if (!col || n < 2) return out;
    const { cols } = this.piece;
    const half = (0.5 * (to - from)) / (n - 1);
    const cell = (f) => Math.min(cols - 1, Math.floor(Math.min(1, Math.max(0, f)) * cols));
    for (let i = 0; i < n; i++) {
      const mid = from + ((to - from) * i) / (n - 1);
      let top = -Infinity;
      for (let k = cell(mid - half); k <= cell(mid + half); k++) top = Math.max(top, this.db[col.at + k]);
      out[i] = unitOf(top, col.lo, col.span);
    }
    return out;
  }
}

/** The gestures on the picture `wf` (`Waterfall`): Ctrl and the wheel or two fingers zoom, a drag or two fingers sideways move. */
export function addGestures(wf) {
  const { canvas } = wf;
  const MOUSE_PX = 4;
  const FINGER_PX = 10;
  const TIME_PX = 12; // a drag of the mouse along time begins this far from the press; a shorter one is a click where it was pressed
  /** Where the point is along the frequency, a part of the picture. */
  const along = ({ x, y }) => {
    const b = wf.picBox;
    return wf.horizontal ? (y - b.t) / (b.b - b.t) : (x - b.l) / (b.r - b.l);
  };
  const hzAt = (view, p) => view[0] + along(p) * (view[1] - view[0]);
  let grab = null; // the mouse: {hz, x, y, moved, time}
  /** How far a pointer has gone towards the past, in pictures: up in the vertical view, to the right in the horizontal one. */
  const older = (dx, dy) => (wf.horizontal ? dx / (wf.picBox.r - wf.picBox.l) : -dy / wf.picBox.deep);
  /** Whether a movement goes along time more than along frequency. */
  const alongTime = (dx, dy) => (wf.horizontal ? Math.abs(dx) > Math.abs(dy) : Math.abs(dy) > Math.abs(dx));
  canvas.addEventListener('pointerdown', (e) => {
    grab = null;
    if (e.pointerType === 'touch' || e.button !== 0 || wf.selectMode || !wf.picBox) return;
    wf.pressedAt = null;
    grab = { at: wf.pointOf(e), hz: hzAt(wf.shownView(), wf.pointOf(e)), x: e.clientX, y: e.clientY, moved: false, waits: false };
  });
  canvas.addEventListener('pointermove', (e) => {
    if (!grab) return;
    if (!grab.moved && Math.hypot(e.clientX - grab.x, e.clientY - grab.y) < MOUSE_PX) return;
    if (!grab.moved) {
      // the direction of a drag is decided once: along the frequency at once, along time only further from the press (FUNC8.5)
      grab.time = alongTime(e.clientX - grab.x, e.clientY - grab.y);
      grab.waits = grab.time && Math.hypot(e.clientX - grab.x, e.clientY - grab.y) < TIME_PX;
      if (grab.waits) return;
      grab.moved = true;
      canvas.setPointerCapture?.(e.pointerId);
      canvas.classList.add('panning');
      if (grab.time) wf.backDrag(true, 0);
    }
    if (grab.time) {
      wf.backDrag(false, older(e.clientX - grab.x, e.clientY - grab.y));
      return;
    }
    const view = wf.shownView();
    wf.moveTo(panView(view, grab.hz - hzAt(view, wf.pointOf(e))));
  });
  const end = () => {
    // the click that ends a drag tunes nothing
    if (grab?.moved) wf.noClick = true;
    else if (grab?.waits) wf.pressedAt = grab.at;
    grab = null;
    canvas.classList.remove('panning');
  };
  canvas.addEventListener('pointerup', end);
  canvas.addEventListener('pointercancel', end);

  // what is held on the picture, so that the view does not go away with a station (`Follower`): the pointers with a button down and the fingers, which are no
  // pointers any more once the page scrolls
  const down = new Set();
  let fingers = 0;
  let last = null;
  const pointer = (moved) => wf.follower.pointer(performance.now() / 1000, down.size > 0 || fingers > 0, moved);
  canvas.addEventListener('pointerdown', (e) => {
    down.add(e.pointerId);
    pointer(false);
  });
  canvas.addEventListener('pointermove', (e) => {
    // (a pointer whose button was let go where nobody said so)
    if (e.buttons === 0) down.delete(e.pointerId);
    // (some browsers tell of a move when only the page under the pointer has changed)
    const moved = last === null || last[0] !== e.clientX || last[1] !== e.clientY;
    last = [e.clientX, e.clientY];
    pointer(moved);
  });
  for (const name of ['pointerup', 'pointercancel']) {
    // (the tests draw the picture without a window)
    globalThis.addEventListener?.(name, (e) => {
      if (down.delete(e.pointerId)) pointer(false);
    });
  }
  canvas.addEventListener('wheel', () => pointer(true), { passive: true });
  for (const name of ['touchstart', 'touchmove', 'touchend', 'touchcancel']) {
    canvas.addEventListener(name, (e) => {
      fingers = e.targetTouches.length;
      pointer(name === 'touchmove');
    }, { passive: true });
  }

  let touch = null; // one finger: {one, view, moved}; two: {hz, dist, width}
  const spots = (e) => Array.from(e.touches, (t) => wf.pointOf(t));
  const middle = ([a, b]) => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 });
  const apart = ([a, b]) => Math.max(20, Math.hypot(a.x - b.x, a.y - b.y));
  canvas.addEventListener('touchstart', (e) => {
    touch = null;
    if (!wf.picBox) return;
    const at = spots(e);
    const view = wf.shownView();
    if (at.length === 2) {
      if (e.cancelable) e.preventDefault(); // the page must not zoom
      touch = { hz: hzAt(view, middle(at)), dist: apart(at), width: view[1] - view[0] };
    } else if (at.length === 1 && !wf.selectMode) touch = { one: at[0], hz: hzAt(view, at[0]), moved: false, time: false };
  }, { passive: false });
  canvas.addEventListener('touchmove', (e) => {
    if (!touch) return;
    const at = spots(e);
    if (touch.dist && at.length === 2) {
      if (e.cancelable) e.preventDefault();
      // the frequency that was between the fingers stays between them: one movement zooms and moves
      const view = zoomView(wf.shownView(), touch.hz, (touch.width * touch.dist) / apart(at) / (wf.shownView()[1] - wf.shownView()[0]));
      wf.moveTo(panView(view, touch.hz - hzAt(view, middle(at))));
      wf.noClick = true;
      return;
    }
    // one finger: in a stopped picture it also moves along time; in a live one it scrolls the page as before (in the horizontal picture always)
    if (!touch.one || at.length !== 1 || (wf.horizontal && !wf.stopped)) return;
    const [dx, dy] = [at[0].x - touch.one.x, at[0].y - touch.one.y];
    if (!touch.moved) {
      if (Math.max(Math.abs(dx), Math.abs(dy)) < FINGER_PX) return;
      touch.time = wf.stopped && alongTime(dx, dy);
      if (!touch.time && (wf.horizontal || Math.abs(dy) > Math.abs(dx))) {
        touch = null; // the page scrolls
        return;
      }
      touch.moved = true;
      if (touch.time) wf.backDrag(true, 0);
    }
    if (e.cancelable) e.preventDefault();
    wf.noClick = true;
    if (touch.time) {
      wf.backDrag(false, older(dx, dy));
      return;
    }
    const view = wf.shownView();
    wf.moveTo(panView(view, touch.hz - hzAt(view, at[0])));
  }, { passive: false });
  for (const name of ['touchend', 'touchcancel']) canvas.addEventListener(name, () => (touch = null));
}

/** What a wheel event does to the view: with Ctrl it zooms about the pointer, two fingers sideways move the vertical picture; null: the wheel tunes. */
export function wheelView(wf, e) {
  if (!wf.picBox) return null;
  const unit = e.deltaMode === 0 ? 1 : 33;
  const view = wf.shownView();
  if (e.ctrlKey || e.metaKey) {
    const p = wf.pointOf(e);
    const b = wf.picBox;
    const f = wf.horizontal ? (p.y - b.t) / (b.b - b.t) : (p.x - b.l) / (b.r - b.l);
    const hz = view[0] + Math.min(1, Math.max(0, f)) * (view[1] - view[0]);
    return zoomView(view, hz, wheelTimes((e.deltaY || e.deltaX) * unit));
  }
  if (!wf.horizontal && !e.shiftKey && Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
    return panView(view, ((e.deltaX * unit) / (wf.picBox.r - wf.picBox.l)) * (view[1] - view[0]));
  }
  return null;
}

/** The view after one step closer (`1`) or out (`-1`): about `tone` when it is in the picture, else about the middle. */
export function stepView(view, tone, closer) {
  const about = tone !== null && tone >= view[0] && tone <= view[1] ? tone : (view[0] + view[1]) / 2;
  return zoomView(view, about, closer > 0 ? 1 / ZOOM_STEP : ZOOM_STEP);
}

/** The view one step down (`-1`) or up (`1`) the band. */
export const stepAside = (view, up) => panView(view, up * PAN_PART * (view[1] - view[0]));

/** The view as wide as it is with `tone` in the middle. */
export const viewOnTone = (view, tone) => viewAround(tone, view[1] - view[0]);

