// The waterfall: draws RGBA rows made by the decoder (cw-web, the palette of the desktop window),
// the frequency axis, the channel markers and the tuning band. It computes nothing about
// frequencies itself except the linear map of the geometry the decoder supplied; the rounding of
// a click and the wheel steps come from the decoder (see app.js).
import { ageFrac, timeAt } from './magnify.js';
import { LevelHistory, ROWS, timeTicks, timeStepS, speedGroup, columnSeconds, SPEED_MIN, SPEED_MAX, flashColours, FLASH_V_TOP } from './waterfall-levels.js';
import { DEFAULT_STYLE } from './waterfall-looks.js';

const AXIS_H = 18;
// a station of the queue "Next Best Station" (M50, T50.4) has its line in this colour (not the red of the channels, not the alarm colour)
// and its place before the label: [1], [2], [3], [P]
const QUEUE_COLOR = '#3fb950';
function queueMark(tag) {
  return `[${tag}]`;
}
function tagged(m, text) {
  return m.tag ? `${queueMark(m.tag)} ${text}` : text;
}

// distance of the label of a marker from its line, CSS pixels (as LABEL_GAP of the program)
const LABEL_GAP = 5;
// The display spans of the picture (the same as cw_engine::waterfall::SPAN_NAMES): the whole band,
// a wide CW view and a narrow one; only the picture is cropped. [from Hz, to Hz, tick step Hz]
/**
 * The note for a tuning that lies outside the visible part (T39.61): an arrow towards it and the frequency (`→ 2500 Hz`; in the
 * horizontal view, where frequency runs down, `↓`). `view` is the position of the tone in the visible part (outside 0..1 when it
 * is not visible); null when it is inside. The program's `off_view_text`.
 */
export function offViewText(view, hz, horizontal) {
  if (!(view < 0 || view > 1)) return null;
  const arrow = horizontal ? (view > 1 ? '↓' : '↑') : view > 1 ? '→' : '←';
  return `${arrow} ${Math.round(hz)} Hz`;
}

/**
 * U18: which labels of the frequency axis are drawn. `items` are the ticks left to right as `{hz, left, right}` (the box of the
 * label, canvas pixels); the first and the last are always drawn, then the thousands, then the halves and the rest, each only when
 * its box keeps `gap` from the boxes already chosen, so that on a phone "3000" is not the one that goes missing for "3500 Hz".
 * Returns one boolean per item.
 */
export function pickAxisLabels(items, gap) {
  const chosen = items.map(() => false);
  const fits = (i) => items.every((o, j) => !chosen[j] || o.right + gap <= items[i].left || items[i].right + gap <= o.left);
  const rank = (i) => (i === 0 || i === items.length - 1 ? 0 : Math.round(items[i].hz) % 1000 === 0 ? 1 : 2);
  const order = items.map((_, i) => i).sort((x, y) => rank(x) - rank(y) || x - y);
  for (const i of order) {
    if (rank(i) === 0 || fits(i)) chosen[i] = true;
  }
  return chosen;
}
export const SPANS = { full: null, wide: [200, 2000, 200], cw: [300, 1200, 100] };
// the margin kept between an RTTY tone and the edge of the span, Hz (as cw_engine::waterfall)
const TONE_MARGIN_HZ = 30;
// the width of the label strip of the horizontal view, characters (T39.39, as LABEL_CHARS of the program)
const HLABEL_CHARS = 14;
// the horizontal view (T39.2): the width of the axis strip at the left and the distance between two callsign labels, CSS pixels
const HAXIS_W = 52;
const HLABEL_ROW_H = 17;
// the smallest distance between two labels of the time scale, CSS pixels (UX38-3; as TIME_LABEL_GAP of the program)
const TIME_LABEL_GAP = 16;
// the edge flash (UX38-2): the block at the top (vertical view) or the right edge (horizontal view), CSS pixels, and the level
// from which it shows (T39.22; as FLASH_V, FLASH_H and FLASH_LEVEL of the program)
const FLASH_V = [16, 6];
const FLASH_H = [6, 16];
const FLASH_LEVEL = 0.3;
// the short tone mark at each edge of the horizontal picture, CSS pixels: the keying across the middle stays visible (T39.12)
const TONE_MARK = 10;
// the dash and the gap of the dashed line of the RTTY space tone in the horizontal view, CSS pixels
const DASH = 4;
// The night draws the picture itself in amber: the brightness of each pixel scales this colour (as `Theme::night().wf_amber`
// of the program, `amber_rgba`); the lines and labels are drawn after it, in their own colours.
export const NIGHT_AMBER = [0xd0, 0x8c, 0x50];

/**
 * The width of the label strip at the right edge of the horizontal view (T39.39, as `label_strip_width` of the program): fixed
 * while the labels are on, so the picture keeps its width when a label appears or goes; `charW` is the width of the
 * `HLABEL_CHARS` characters, `gap` the label distance; at most 40% of the picture; none while the labels are off.
 */
/**
 * S-1: places the labels of the vertical view along the top edge. `items` are `{full: [l, r], short: [l, r] | null}` (pixels) in the
 * order given; a label takes its full text where it stays `gap` clear of the labels placed before it, else its short form, else it
 * is left out (`hidden`). The same rule as the program's `place_top_labels`.
 */
export function placeTopLabels(items, gap) {
  const placed = [];
  const clear = (a) => placed.every((p) => a[0] >= p[1] + gap || p[0] >= a[1] + gap);
  return items.map(({ full, short }) => {
    if (clear(full)) {
      placed.push(full);
      return 'full';
    }
    if (short && clear(short)) {
      placed.push(short);
      return 'short';
    }
    return 'hidden';
  });
}

export function labelStripWidth(labelsOn, charW, whole, gap) {
  return labelsOn ? Math.min(charW + 2 * gap, whole * 0.4) : 0;
}

/** The brightness of a grey level in the night picture (T39.17, as `night_lift` in waterfall.rs): a power curve, exponent 0.7. */
export function nightLift(level) {
  return Math.round(Math.pow(Math.min(255, level) / 255, 0.7) * 255);
}

/** The RGBA bytes in amber: black stays black, white becomes `amber` (the weights 299, 587, 114 of the grey conversion; as `amber_rgba`). */
export function amberRgba(rgba, amber = NIGHT_AMBER) {
  const out = new Uint8ClampedArray(rgba.length);
  for (let i = 0; i < rgba.length; i += 4) {
    const l = nightLift(Math.floor((rgba[i] * 299 + rgba[i + 1] * 587 + rgba[i + 2] * 114) / 1000));
    out[i] = Math.floor((l * amber[0]) / 255);
    out[i + 1] = Math.floor((l * amber[1]) / 255);
    out[i + 2] = Math.floor((l * amber[2]) / 255);
    out[i + 3] = rgba[i + 3];
  }
  return out;
}

/** The scanlines and the vignette of the CRT looks over the rectangle `dst` (canvas pixels) of a picture; the wide-band view of an IQ file draws them too. */
export function crtOverlay(ctx, dst, dpr) {
  ctx.save();
  ctx.fillStyle = 'rgba(0,0,0,0.2)';
  for (let y = dst.y; y < dst.y + dst.h; y += 3 * dpr) ctx.fillRect(dst.x, Math.round(y), dst.w, Math.max(1, Math.round(dpr)));
  const cx = dst.x + dst.w / 2;
  const cy = dst.y + dst.h / 2;
  const g = ctx.createRadialGradient(cx, cy, dst.h * 0.35, cx, cy, dst.w * 0.62);
  g.addColorStop(0, 'rgba(0,0,0,0)');
  g.addColorStop(1, 'rgba(0,0,0,0.55)');
  ctx.fillStyle = g;
  ctx.fillRect(dst.x, dst.y, dst.w, dst.h);
  ctx.restore();
}

/**
 * The span that is drawn: the chosen one, or, for RTTY (`tones` = [mark, space] in Hz), the next wider one
 * that holds both tones with a margin, the whole band at the latest (as cw_engine::waterfall::span_for_tones).
 */
export function spanForTones(name, tones) {
  if (!tones) return name;
  const lo = Math.min(...tones) - TONE_MARGIN_HZ;
  const hi = Math.max(...tones) + TONE_MARGIN_HZ;
  const order = ['cw', 'wide', 'full'];
  for (const n of order.slice(Math.max(0, order.indexOf(name) === -1 ? 2 : order.indexOf(name)))) {
    const s = SPANS[n];
    if (!s || (lo >= s[0] && hi <= s[1])) return n;
  }
  return 'full';
}

export class Waterfall {
  /**
   * @param canvas the visible canvas (its CSS size decides the pixel size)
   * @param geometry the object of `waterfall_geometry()`
   * @param colors function returning {panel, text, dim, error, alarm, label, night} (`label`: the colour of the labels, white or amber at night)
   */
  constructor(canvas, geometry, colors) {
    this.canvas = canvas;
    this.g = geometry;
    this.colors = colors;
    this.rowsKept = 256;
    this.off = document.createElement('canvas');
    this.off.width = geometry.cols;
    this.off.height = this.rowsKept;
    this.offCtx = this.off.getContext('2d');
    this.offCtx.fillStyle = '#000';
    this.offCtx.fillRect(0, 0, this.off.width, this.off.height);
    // the dB rows of the decoder and the colours made from them (T39.3); the picture is drawn again when they change
    this.history = new LevelHistory(geometry.cols);
    this.auto = true; // the automatic level (Auto); the contrast is then an offset
    this.range = 45; // the contrast setting, dB
    this.picDirty = false;
    // the horizontal view (T39.2): the picture turned, its own canvases (ROWS columns of time, cols rows of frequency)
    this.horizontal = false;
    this.offH = document.createElement('canvas');
    this.offH.width = ROWS;
    this.offH.height = geometry.cols;
    this.amberH = document.createElement('canvas');
    this.amberH.width = ROWS;
    this.amberH.height = geometry.cols;
    this.amber = document.createElement('canvas'); // the picture in amber, for the night
    this.amber.width = geometry.cols;
    this.amber.height = this.rowsKept;
    this.amberCtx = this.amber.getContext('2d');
    this.amberDirty = true;
    this.preview = null; // RTTY: (hz) => { tones: [mark, space], ok, label }, the pair a click at hz would set
    this.markers = []; // {hz, label, alarm}
    this.band = null; // {from, to} in Hz
    this.span = 'full';
    this.brightness = 1; // 0.2 to 1: dims the picture only
    this.tones = null; // RTTY: the two tones, which a span must not hide
    this.hoverX = null; // the pointer as a fraction of the visible picture
    this.dirty = true;
    this.rowsAdded = 0;
    // the speed of the horizontal picture (T38.16): columns per second, 0 when every decoder row is a column; the decoder
    // rows of one column are merged by their loudest value per bin (as the program), so no tone is lost at a slow speed
    this.rowsPerS = 0;
    this.engineRows = 0;
    this.pending = null; // the column being made: {g, v, count}
    this.noteUntil = 0; // time (ms) until which the note of the speed stays on the picture (after a key)
    this.dimRange = false; // CW: the part of the picture outside the tuning range is dimmed (not in RTTY; T39.61)
    this.hoverNote = () => ''; // the tip "station at X Hz, out of reach" under the cursor (T39.67; set by the page: it has the capture range and the texts)
    this.outOfRange = () => ''; // the tip "out of range" under the cursor there (set by the page: it has the texts)
    this.tuneHz = null; // the tuning of the field outside the many-signals mode: its arrow at the edge when it lies outside the picture (T39.61), or null
    this.flashHz = null; // the tuned station of the single mode, which flashes at its edge too (T38.18), or null
    this.note = '';
    // the look and the animation options (T39.22); the defaults: the look classic (T39.27), no fade, the old animation
    this.style = DEFAULT_STYLE;
    this.anim = { smoothScroll: false, smoothImage: true, bloom: false, edge: false, labels: true };
    this.glow = document.createElement('canvas'); // the glow of the picture, made from the picture when it changes
    this.glowDirty = true;
    this.rowAt = 0; // time (ms) of the newest row, and the time between two rows (smooth scrolling)
    this.rowGap = 0;
    this.onClick = null; // (frac) => void
    this.onWheel = null; // (dy, shift) => void
    this.onContext = null; // (frac, clientX, clientY) => void, the right button
    this.rfLabel = null; // (hz) => text | null: the axis in the radio's kHz (M40), null = the audio labels
    // "Magic selection" (T50.7): the rectangle of time and frequency, anchored in stream time; `headS()` is the stream time of the newest row
    this.select = null; // {t0, t1, fLo, fHi} or null
    this.headS = null; // () => seconds, or null
    this.selectMode = false; // a drag makes a rectangle (instead of nothing)
    this.onSelect = null; // (sel, done) => void while a rectangle is dragged
    this.picBox = null; // the picture in CSS pixels, {l, t, r, b}: set by every draw
    this.drag = null; // {t, hz, x, y, moved}
    this.noClick = false; // the click that ends a drag is not a tuning
    canvas.addEventListener('pointerdown', (e) => {
      this.noClick = false;
      if (!this.selectMode || e.button !== 0 || !this.picBox || !this.headS) return;
      const p = this.tfAt(e.clientX, e.clientY);
      if (!p) return;
      this.drag = { ...p, x: e.clientX, y: e.clientY, moved: false };
      canvas.setPointerCapture?.(e.pointerId);
    });
    canvas.addEventListener('pointermove', (e) => {
      this.hoverX = this.viewFracOf(e);
      this.dirty = true;
      const d = this.drag;
      if (!d) return;
      if (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 4) return;
      d.moved = true;
      const p = this.tfAt(e.clientX, e.clientY, true);
      if (p && this.onSelect) this.onSelect({ t0: Math.min(d.t, p.t), t1: Math.max(d.t, p.t), fLo: Math.min(d.hz, p.hz), fHi: Math.max(d.hz, p.hz) }, false);
    });
    canvas.addEventListener('pointerup', (e) => {
      const d = this.drag;
      this.drag = null;
      if (!d || !d.moved) return;
      this.noClick = true;
      const p = this.tfAt(e.clientX, e.clientY, true);
      if (p && this.onSelect) this.onSelect({ t0: Math.min(d.t, p.t), t1: Math.max(d.t, p.t), fLo: Math.min(d.hz, p.hz), fHi: Math.max(d.hz, p.hz) }, true);
    });
    canvas.addEventListener('pointerleave', () => {
      this.hoverX = null;
      this.dirty = true;
    });
    canvas.addEventListener('click', (e) => {
      if (this.noClick) {
        this.noClick = false;
        return;
      }
      if (this.onClick) this.onClick(this.fracOf(e));
    });
    canvas.addEventListener('contextmenu', (e) => {
      if (!this.onContext) return;
      e.preventDefault();
      this.onContext(this.fracOf(e), e.clientX, e.clientY);
    });
    canvas.addEventListener(
      'wheel',
      (e) => {
        if (!this.onWheel) return;
        e.preventDefault();
        const d = e.deltaY !== 0 ? e.deltaY : e.deltaX;
        if (d !== 0) this.onWheel(-Math.sign(d), e.shiftKey); // wheel up = higher frequency
      },
      { passive: false },
    );
  }

  /** The time and the frequency under a point of the page (`clamp`: a point outside the picture is taken at its edge); null outside the picture or without a clock. */
  tfAt(clientX, clientY, clamp = false) {
    const b = this.picBox;
    const head = this.headS ? this.headS() : null;
    if (!b || !Number.isFinite(head)) return null;
    const r = this.canvas.getBoundingClientRect();
    let x = clientX - r.left;
    let y = clientY - r.top;
    if (!clamp && (x < b.l || x > b.r || y < b.t || y > b.b)) return null;
    x = Math.min(b.r, Math.max(b.l, x));
    y = Math.min(b.b, Math.max(b.t, y));
    const spanS = ROWS * this.columnS();
    const along = this.horizontal ? (y - b.t) / (b.b - b.t) : (x - b.l) / (b.r - b.l);
    const age = this.horizontal ? (b.r - x) / (b.r - b.l) : (y - b.t) / (b.b - b.t);
    return { t: timeAt(head, age, spanS), hz: this.g.hz_at_left + this.toImageFrac(along) * this.g.hz_span };
  }

  /** The point of the picture (CSS pixels, from the canvas corner) of a time and a frequency; null without a clock. */
  posOf(t, hz) {
    const b = this.picBox;
    const head = this.headS ? this.headS() : null;
    if (!b || !Number.isFinite(head)) return null;
    const age = ageFrac(head, t, ROWS * this.columnS());
    const f = this.viewFracOfHz(hz);
    return this.horizontal ? { x: b.r - age * (b.r - b.l), y: b.t + f * (b.b - b.t) } : { x: b.l + f * (b.r - b.l), y: b.t + age * (b.b - b.t) };
  }

  /** Draws the rectangle of the selection over the picture. */
  paintSelection(ctx, dpr, col) {
    const s = this.select;
    if (!s || !this.picBox) return;
    const a = this.posOf(s.t0, s.fLo);
    const c = this.posOf(s.t1, s.fHi);
    if (!a || !c) return;
    const b = this.picBox;
    const x0 = Math.max(b.l, Math.min(a.x, c.x));
    const x1 = Math.min(b.r, Math.max(a.x, c.x));
    const y0 = Math.max(b.t, Math.min(a.y, c.y));
    const y1 = Math.min(b.b, Math.max(a.y, c.y));
    if (x1 <= x0 || y1 <= y0) return;
    ctx.save();
    ctx.fillStyle = 'rgba(80,200,120,0.18)';
    ctx.fillRect(x0 * dpr, y0 * dpr, (x1 - x0) * dpr, (y1 - y0) * dpr);
    ctx.strokeStyle = col.ok || '#50c878';
    ctx.lineWidth = 2 * dpr;
    ctx.strokeRect(x0 * dpr + dpr, y0 * dpr + dpr, (x1 - x0) * dpr - 2 * dpr, (y1 - y0) * dpr - 2 * dpr);
    ctx.restore();
  }

  /** The rectangle of the selection (or null), and whether a drag makes one: set by the page. */
  setSelection(sel, selectMode = this.selectMode) {
    this.select = sel;
    this.selectMode = selectMode;
    this.dirty = true;
  }

  /** Changes the display span (`full`, `wide`, `cw`). */
  setSpan(name) {
    this.span = name in SPANS ? name : 'full';
    this.dirty = true;
  }

  /** The direction of the picture: `true` for the horizontal view (time to the right, frequency down; T39.2). */
  setOrientation(horizontal) {
    this.horizontal = Boolean(horizontal);
    this.picDirty = true;
    this.dirty = true;
  }

  /** The look of the picture: a style of `styleOf` (waterfall-looks.js); the rows are drawn again (T39.22). */
  setLook(style) {
    this.style = style || DEFAULT_STYLE;
    this.picDirty = true;
    this.dirty = true;
  }

  /** The animation options: smooth or stepped scrolling, smooth or sharp picture, the glow, the edge flash, the labels (T39.22). */
  setAnimation(anim) {
    this.anim = { ...this.anim, ...anim };
    this.picDirty = true;
    this.dirty = true;
  }

  /** The fraction of the way to the next row, `0..1` (smooth scrolling only; the rows are then drawn at this offset). */
  slideFrac() {
    if (!this.anim.smoothScroll || !this.rowAt) return 0;
    return Math.min(1, Math.max(0, (performance.now() - this.rowAt) / Math.max(10, this.rowGap)));
  }

  /** Dims the picture (the night): 0.2 to 1; the markers and the axis stay as they are. */
  setBrightness(b) {
    this.brightness = Math.min(1, Math.max(0.2, Number(b) || 1));
    this.dirty = true;
  }

  /** The RTTY tones `[mark, space]` that the picture must show, or null for CW. */
  setTones(tones) {
    this.tones = tones;
    this.dirty = true;
  }

  /** The span that is drawn now (the chosen one, widened when RTTY tones would be hidden). */
  shownSpan() {
    return spanForTones(this.span, this.tones);
  }

  /** The edges of the visible part as fractions of the whole picture `[left, right]`. */
  edges() {
    const s = SPANS[this.shownSpan()];
    return s ? [this.fracOfHz(s[0]), this.fracOfHz(s[1])] : [0, 1];
  }

  /** The position inside the visible part (0..1) as a fraction of the whole picture. */
  toImageFrac(view) {
    const [a, b] = this.edges();
    return a + view * (b - a);
  }

  /** Position of a pointer event as a fraction of the visible width. */
  viewFracOf(e) {
    const r = this.canvas.getBoundingClientRect();
    const along = this.horizontal ? (e.clientY - r.top) / r.height : (e.clientX - r.left) / r.width;
    return Math.min(1, Math.max(0, along));
  }

  /** Position of a pointer event as a fraction of the whole picture (what the tuning arithmetic takes). */
  fracOf(e) {
    return this.toImageFrac(this.viewFracOf(e));
  }

  /** Sets the radio axis (M40): `fn(hz)` gives the label of a tick in radio kHz, or null for the audio label; `null` removes it. */
  setRfLabel(fn) {
    this.rfLabel = fn;
    this.dirty = true;
  }

  /** Where a frequency is in the visible part, as a fraction of its width (outside 0..1 when not visible). */
  viewFracOfHz(hz) {
    const [a, b] = this.edges();
    return (this.fracOfHz(hz) - a) / (b - a);
  }

  /** The ticks of the axis for the visible part: `{hz, label}`; the first and last come first and last. */
  ticks() {
    const s = SPANS[this.shownSpan()];
    let out;
    if (!s) out = this.g.axis.map((t) => ({ hz: t.hz, label: t.label }));
    else {
      out = [];
      for (let hz = s[0]; hz <= s[1] + 1e-9; hz += s[2]) out.push({ hz, label: String(hz) });
      out[out.length - 1].label += ' Hz';
    }
    // the radio's kHz in place of the audio Hz (M40): `rfLabel(hz)` gives the text, or null for "keep the audio label"
    if (this.rfLabel) for (const t of out) t.label = this.rfLabel(t.hz) ?? t.label;
    return out;
  }

  /** Fraction of the width of a frequency (linear map from the geometry). */
  fracOfHz(hz) {
    return this.g.frac_at_zero + hz * this.g.frac_per_hz;
  }

  /** Sets the level: `auto` (the automatic range; the contrast is an offset to it) and the contrast `rangeDb` (dB). */
  setLevels(auto, rangeDb) {
    this.auto = Boolean(auto);
    this.range = Number(rangeDb) || 45;
    this.picDirty = true;
    this.dirty = true;
  }



  /**
   * Adds dB rows (`cols` little-endian float32 per row, oldest first) from the decoder; the newest row is drawn at the top.
   * At a speed of `rowsPerS` columns per second (T38.16) the decoder rows are merged into columns: a column is drawn when the
   * next one starts, so the newest column can lag by one column.
   */
  addDb(bytes) {
    const cols = this.g.cols;
    const copy = new Uint8Array(bytes); // an aligned copy for the float view
    const f = new Float32Array(copy.buffer);
    const n = Math.floor(f.length / cols);
    let added = 0;
    for (let i = 0; i < n; i++) added += this.addRow(f.subarray(i * cols, (i + 1) * cols));
    if (n === 0) return;
    // a row merged into the column being made changes no column, but the edge flash reads the newest row: it is drawn again
    // at once, so that it follows the keying with stepped scrolling too (UX38b-5)
    // the picture is drawn again only when a flash lights or goes out (CR38b-7), not at every merged row
    if (added === 0) {
      if (this.anim.edge) {
        const sig = this.litSignature();
        if (sig !== this.litSig) {
          this.litSig = sig;
          this.dirty = true;
        }
      }
      return;
    }
    if (this.anim.edge) this.litSig = this.litSignature();
    this.rowsAdded += added;
    // the time between two columns (smooth scrolling follows the measured rate, as the program does)
    const now = performance.now();
    if (this.rowAt) {
      const gap = Math.min(1000, Math.max(10, now - this.rowAt));
      this.rowGap = this.rowGap > 0 ? this.rowGap + 0.2 * (gap - this.rowGap) : gap;
    }
    this.rowAt = now;
    this.picDirty = true;
    this.dirty = true;
  }

  /** Forgets the newest decoder row: a clear or the end of a session or file takes the edge flash away (CR38-6). */
  clearNow() {
    this.history.clearNow();
    this.picDirty = true;
  }

  /** One decoder row (T38.16): a column of the history, or merged into the column being made. Returns 1 when a column was added. */
  addRow(row) {
    const n = this.engineRows++;
    this.history.setNow(row); // the edge flash reads the newest decoder row, whatever the speed (UX38-2, D-1)
    if (this.rowsPerS === 0) {
      this.history.push(row);
      return 1;
    }
    const g = speedGroup(n, this.rowsPerS);
    if (this.pending && this.pending.g === g) {
      const v = this.pending.v;
      for (let k = 0; k < v.length; k++) if (row[k] > v[k]) v[k] = row[k];
      this.pending.count += 1;
      return 0;
    }
    let added = 0;
    if (this.pending) {
      this.history.push(this.pending.v, this.pending.count);
      added = 1;
    }
    this.pending = { g, v: Float32Array.from(row), count: 1 };
    return added;
  }

  /**
   * The speed of the horizontal picture in columns per second (T38.16; the setting, 1 to 31; 0 for every decoder row). A change
   * writes the column being made and starts a new one, so the columns of the two speeds are not mixed.
   */
  setSpeed(rowsPerS) {
    const r = rowsPerS === 0 ? 0 : Math.min(SPEED_MAX, Math.max(SPEED_MIN, Math.round(Number(rowsPerS)) || SPEED_MIN));
    if (r === this.rowsPerS) return;
    if (this.pending) {
      this.history.push(this.pending.v, this.pending.count);
      this.pending = null;
      this.rowsAdded += 1;
    }
    this.rowsPerS = r;
    this.picDirty = true;
    this.dirty = true;
  }

  /** Whether the part outside the tuning range of the CW tone field is dimmed (CW yes, RTTY no; T39.61). */
  setRangeDim(on) {
    if (Boolean(on) === this.dimRange) return;
    this.dimRange = Boolean(on);
    this.dirty = true;
  }

  /** The position of a frequency outside the tuning range in the hover and click rules: true when a click there tunes nothing. */
  /** The words under the cursor at `hz`: the frequency, with the tip of the dimmed part or of a station out of reach (T39.67). */
  hoverLabel(hz) {
    const f = `${Math.round(hz)} Hz`;
    if (this.outsideRange(hz)) return `${f} - ${this.outOfRange()}`;
    const note = this.hoverNote(hz);
    return note ? `${f} - ${note}` : f;
  }

  outsideRange(hz) {
    const r = Math.round(hz / 5) * 5;
    return this.dimRange && (r < this.g.tune_min_hz || r > this.g.tune_max_hz);
  }

  /**
   * Dims the part outside the tuning range and, when the tuned station lies outside the visible part, writes the note of its
   * side (T39.61). `part` is `dim` (right after the picture) or `note` (after the marks); `box` is the picture, `horizontal` its direction.
   */
  paintRange(ctx, box, horizontal, dpr, labelColor, part) {
    if (part === 'dim') {
      if (!this.dimRange) return;
      const along = horizontal ? box.h : box.w;
      const lo = Math.min(1, Math.max(0, this.viewFracOfHz(this.g.tune_min_hz))) * along;
      const hi = Math.min(1, Math.max(0, this.viewFracOfHz(this.g.tune_max_hz))) * along;
      ctx.fillStyle = 'rgba(0,0,0,0.43)';
      if (horizontal) {
        ctx.fillRect(box.x, box.y, box.w, lo);
        ctx.fillRect(box.x, box.y + hi, box.w, box.h - hi);
      } else {
        ctx.fillRect(box.x, box.y, lo, box.h);
        ctx.fillRect(box.x + hi, box.y, box.w - hi, box.h);
      }
      return;
    }
    if (this.tuneHz === null) return;
    const view = this.viewFracOfHz(this.tuneHz);
    const text = offViewText(view, this.tuneHz, horizontal);
    if (!text) return;
    ctx.font = `${Math.round(12 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'middle';
    const tw = ctx.measureText(text).width;
    const beyondEnd = view > 1;
    let x;
    let y;
    if (horizontal) {
      // away from the axis labels (not "1000 → 2500") and above the time scale at the bottom (as the program)
      x = box.x + 30 * dpr;
      y = beyondEnd ? box.y + box.h - 32 * dpr : box.y + 11 * dpr;
    } else {
      x = beyondEnd ? box.x + box.w - 3 * dpr - tw : box.x + 3 * dpr;
      y = box.y + box.h / 2;
    }
    ctx.fillStyle = 'rgba(0,0,0,0.6)';
    ctx.fillRect(x - 2 * dpr, y - 8 * dpr, tw + 4 * dpr, 16 * dpr);
    ctx.fillStyle = labelColor;
    ctx.textAlign = 'left';
    ctx.fillText(text, x, y);
    ctx.textBaseline = 'top';
  }

  /** The tuning of the field, for the arrow at the edge when it lies outside the visible part (T39.61): in Hz, or null (RTTY, many signals). */
  setTuneHz(hz) {
    const v = hz === null || hz === undefined ? null : Number(hz);
    if (v === this.tuneHz) return;
    this.tuneHz = Number.isFinite(v) ? v : null;
    this.dirty = true;
  }

  /** The tuned station that flashes at the edge (T38.18): its frequency in Hz, or null when none (RTTY, multi). */
  setFlashHz(hz) {
    const v = hz === null || hz === undefined ? null : Number(hz);
    if (v === this.flashHz) return;
    this.flashHz = Number.isFinite(v) ? v : null;
    this.dirty = true;
  }

  /** Seconds of one column of the horizontal picture at the speed (the time scale follows the speed). */
  columnS() {
    return columnSeconds(this.rowsPerS);
  }

  /** The text on the picture for a short time after a key changed the speed (T38.16): shown for `ms` milliseconds. */
  showNote(text, ms = 1500) {
    this.note = text;
    this.noteUntil = performance.now() + ms;
    this.dirty = true;
  }

  /** Draws the note of the speed at the top left of the picture, while it is shown (T38.16). */
  paintNote(ctx, dpr) {
    if (!this.noteUntil) return;
    if (performance.now() >= this.noteUntil) {
      this.noteUntil = 0;
      return;
    }
    this.dirty = true; // drawn again until the note goes away
    const col = this.colors();
    ctx.save();
    ctx.font = `${Math.round(13 * dpr)}px system-ui, sans-serif`;
    ctx.textBaseline = 'top';
    ctx.textAlign = 'left';
    const pad = 5 * dpr;
    const width = ctx.measureText(this.note).width + 2 * pad;
    const h = 20 * dpr;
    ctx.fillStyle = 'rgba(0,0,0,0.55)';
    ctx.fillRect(6 * dpr, 6 * dpr, width, h);
    ctx.fillStyle = col.label || '#fff';
    ctx.fillText(this.note, 6 * dpr + pad, 6 * dpr + 3 * dpr);
    ctx.restore();
  }

  setMarkers(markers, band) {
    this.markers = markers;
    this.band = band;
    this.dirty = true;
  }

  /**
   * The horizontal view (T39.2): time runs to the right, the newest at the right edge; frequency runs down. The axis is at
   * the left, every marker is a line across the picture at its tone, and its text (the callsign, `CQ` when it runs; the
   * RTTY mark and space) stands at the right edge, on a dark backing, at that height.
   */
  drawHorizontal(ctx, w, h, dpr, col) {
    const axisW = HAXIS_W * dpr;
    const gap = LABEL_GAP * dpr;
    const labelColor = col.label || '#fff';
    ctx.font = `${Math.round(12 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'middle';
    // the text of a marker: its callsign (`call`, null when unknown) or, for the RTTY tones, its label
    // a channel without a known callsign is labelled with its frequency, as the program does (T39.32)
    const textOf = (m) => {
      if (!this.showLabel(m)) return null;
      let text;
      if (m.call !== undefined) text = m.call ?? (m.channel !== undefined ? `${Math.round(m.hz)} Hz` : null);
      else text = m.label || null;
      return text && m.tag ? `${queueMark(m.tag)} ${text}` : text;
    };
    // the strip of the labels has a fixed width while the labels are on (T39.39, as the program)
    const labelsOn = this.anim.labels || this.markers.some((m) => Boolean(m.rtty));
    const labelW = labelStripWidth(labelsOn, ctx.measureText('0'.repeat(HLABEL_CHARS)).width, w, gap);
    const pl = axisW;
    const pr = w - labelW;
    this.picBox = { l: pl / dpr, t: 0, r: pr / dpr, b: h / dpr };
    const yOf = (hz) => this.viewFracOfHz(hz) * h;
    // the picture: the visible part of the turned image (night: in amber, as the vertical view)
    let source = this.offH;
    if (col.night) {
      if (this.amberDirty) {
        const img = this.offH.getContext('2d').getImageData(0, 0, this.offH.width, this.offH.height);
        this.amberH.getContext('2d').putImageData(new ImageData(amberRgba(img.data), img.width, img.height), 0, 0);
        this.amberDirty = false;
      }
      source = this.amberH;
    } else {
      this.amberDirty = true;
    }
    const [edgeA, edgeB] = this.edges();
    this.paintPicture(ctx, { x: pl, y: 0, w: pr - pl, h }, { x: 0, y: edgeA * this.offH.height, w: this.offH.width, h: (edgeB - edgeA) * this.offH.height }, source, true, col, dpr);
    if (this.brightness < 1) {
      ctx.fillStyle = `rgba(0,0,0,${1 - this.brightness})`;
      ctx.fillRect(pl, 0, pr - pl, h);
    }
    this.paintRange(ctx, { x: pl, y: 0, w: pr - pl, h }, true, dpr, labelColor, 'dim');
    if (this.band) {
      ctx.fillStyle = 'rgba(255,255,255,0.12)';
      const y1 = yOf(this.band.from);
      ctx.fillRect(pl, y1, pr - pl, yOf(this.band.to) - y1);
    }
    // the marks first, then the texts on their backing (no line crosses a text): a short mark at each edge of the picture,
    // the RTTY space tone a thin dashed line across (T39.12; the same as the program)
    const labels = [];
    for (const m of this.markers) {
      const py = Math.round(yOf(m.hz)) + 0.5;
      ctx.strokeStyle = m.plain ? labelColor : m.tag ? QUEUE_COLOR : m.alarm ? col.alarm : col.error;
      ctx.beginPath();
      if (m.plain) {
        ctx.lineWidth = dpr;
        ctx.setLineDash([DASH * dpr, DASH * dpr]);
        ctx.moveTo(pl, py);
        ctx.lineTo(pr, py);
        ctx.stroke();
        ctx.setLineDash([]);
      } else {
        ctx.lineWidth = 2 * dpr;
        ctx.moveTo(pl, py);
        ctx.lineTo(pl + TONE_MARK * dpr, py);
        ctx.moveTo(pr - TONE_MARK * dpr, py);
        ctx.lineTo(pr, py);
        ctx.stroke();
      }
      const t = textOf(m);
      // the callsigns (and the RTTY tones) are placed first; a frequency label only where it fits at its own tone (T39.32)
      if (t) labels.push({ y: py, text: t, prio: m.call != null || Boolean(m.rtty) });
    }
    // the same rule as the program (`place_labels`): a label moves down within half a row of its tone, else it is left out
    const tol = HLABEL_ROW_H * dpr;
    const shown = [];
    let last = -Infinity;
    for (const l of labels.filter((x) => x.prio).sort((a, b) => a.y - b.y)) {
      const y = Math.max(l.y, last + tol);
      if (y - l.y <= tol / 2 + 1e-3) {
        l.y = y;
        shown.push(l);
        last = y;
      }
    }
    const freeAt = (y) => shown.every((s) => Math.abs(s.y - y) >= tol - 1e-3);
    for (const l of labels.filter((x) => !x.prio).sort((a, b) => a.y - b.y)) {
      if (freeAt(l.y)) shown.push(l);
    }
    const leftOut = labels.length - shown.length;
    for (const l of shown) {
      const tw = ctx.measureText(l.text).width;
      ctx.fillStyle = 'rgba(0,0,0,0.6)';
      ctx.fillRect(pr + gap - 2 * dpr, l.y - 8 * dpr, tw + 4 * dpr, 16 * dpr);
      ctx.fillStyle = labelColor;
      ctx.textAlign = 'left';
      ctx.fillText(l.text, pr + gap, l.y);
    }
    if (leftOut > 0) {
      // the counter goes to the lowest row that no label takes
      let at = null;
      for (let y = h - tol / 2; y >= 0; y -= tol) {
        if (freeAt(y)) {
          at = y;
          break;
        }
      }
      if (at !== null) {
        const text = `+${leftOut}`;
        const tw = ctx.measureText(text).width;
        ctx.fillStyle = 'rgba(0,0,0,0.6)';
        ctx.fillRect(pr + gap - 2 * dpr, at - 8 * dpr, tw + 4 * dpr, 16 * dpr);
        ctx.fillStyle = labelColor;
        ctx.textAlign = 'left';
        ctx.fillText(text, pr + gap, at);
      }
    }
    this.paintTimeScale(ctx, pl, pr, h, dpr, labelColor);
    // the flash after the marks and their labels, so that nothing covers it (UX38-2)
    this.paintEdges(ctx, { x: pl, y: 0, w: pr - pl, h }, true, dpr, labelColor);
    this.paintRange(ctx, { x: pl, y: 0, w: pr - pl, h }, true, dpr, labelColor, 'note');
    // the cursor: a thin line across the picture and its frequency inside it
    if (this.hoverX !== null) {
      const py = this.hoverX * h;
      const hz = this.g.hz_at_left + this.toImageFrac(this.hoverX) * this.g.hz_span;
      ctx.strokeStyle = 'rgba(255,255,255,0.5)';
      ctx.lineWidth = dpr;
      ctx.beginPath();
      ctx.moveTo(pl, py + 0.5);
      ctx.lineTo(pr, py + 0.5);
      ctx.stroke();
      ctx.fillStyle = labelColor;
      ctx.textAlign = 'left';
      ctx.textBaseline = 'bottom';
      // above the time scale at the bottom edge, not on its labels
      ctx.fillText(this.hoverLabel(hz), pl + 4 * dpr, Math.min(py - 3 * dpr, h - 24 * dpr));
    }
    // the frequency axis at the left: a tick, and a label where there is room for it
    ctx.fillStyle = col.dim;
    ctx.strokeStyle = col.dim;
    ctx.lineWidth = dpr;
    ctx.font = `${Math.round(11 * dpr)}px system-ui, sans-serif`;
    ctx.textAlign = 'right';
    ctx.textBaseline = 'middle';
    let lastY = -Infinity;
    for (const tick of this.ticks()) {
      const y = yOf(tick.hz);
      ctx.beginPath();
      ctx.moveTo(pl - 4 * dpr, Math.round(y) + 0.5);
      ctx.lineTo(pl, Math.round(y) + 0.5);
      ctx.stroke();
      if (y - lastY < 11 * dpr) continue;
      lastY = y;
      ctx.fillText(tick.label, pl - 6 * dpr, y);
    }
    ctx.textBaseline = 'top';
  }

  /**
   * The time scale of the horizontal view (T39.16, as the program): a tick at the bottom edge every step seconds back from the
   * newest column (UX38-3), with its number of seconds; a tick whose text would run past the left edge of the picture is left out.
   */
  paintTimeScale(ctx, pl, pr, h, dpr, labelColor) {
    ctx.font = `${Math.round(11 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'bottom';
    ctx.textAlign = 'left';
    const pad = 4 * dpr;
    // the step: the finest that keeps the labels apart (UX38-3)
    const step = timeStepS(ROWS, this.columnS(), pr - pl, (secs) => ctx.measureText(`-${secs} s`).width, TIME_LABEL_GAP * dpr);
    for (const { secs, frac } of timeTicks(ROWS, this.columnS(), step)) {
      const x = Math.round(pr - frac * (pr - pl)) + 0.5;
      const text = `-${secs} s`;
      const tw = ctx.measureText(text).width;
      const left = x - pad - tw;
      if (left < pl) continue;
      ctx.strokeStyle = labelColor;
      ctx.lineWidth = dpr;
      ctx.beginPath();
      ctx.moveTo(x, h - 6 * dpr);
      ctx.lineTo(x, h);
      ctx.stroke();
      ctx.fillStyle = 'rgba(0,0,0,0.6)';
      ctx.fillRect(left - 2 * dpr, h - 6 * dpr - 14 * dpr, tw + 4 * dpr, 14 * dpr);
      ctx.fillStyle = labelColor;
      ctx.fillText(text, left, h - 6 * dpr);
    }
    ctx.textBaseline = 'top';
  }

  /** Whether the text of a marker is shown: the RTTY marks always, the others when the labels setting is on (T39.22). */
  showLabel(m) {
    return this.anim.labels || Boolean(m.rtty);
  }

  /**
   * The picture in its place: the rows of the look (or the ridge lines), slid by the smooth scrolling, the glow over it when it
   * is on (T39.22). `dst` and `src` are `{x, y, w, h}` in canvas pixels of the destination and of the source canvas.
   */
  paintPicture(ctx, dst, src, source, horizontal, col, dpr) {
    if (this.style.kind === 'ridge') {
      this.drawRidges(ctx, dst, horizontal, col, dpr);
      return;
    }
    const frac = this.slideFrac();
    // one row (or column) of the picture is the step of the sliding
    const step = (horizontal ? dst.w : dst.h) / ROWS;
    const dx = horizontal ? -frac * step : 0;
    const dy = horizontal ? 0 : frac * step;
    ctx.imageSmoothingEnabled = this.anim.smoothImage;
    ctx.drawImage(source, src.x, src.y, src.w, src.h, dst.x + dx, dst.y + dy, dst.w, dst.h);
    if (this.anim.bloom && !this.style.light && 'filter' in ctx) {
      // the glow: the picture blurred and lifted, drawn over it with a little strength (the mockup's screen blend; the
      // browsers without a canvas filter, Safari, show no glow)
      if (this.glowDirty || this.glow.width !== source.width || this.glow.height !== source.height) {
        this.glow.width = source.width;
        this.glow.height = source.height;
        const g = this.glow.getContext('2d');
        g.clearRect(0, 0, this.glow.width, this.glow.height);
        g.filter = 'blur(4px) brightness(1.25)';
        g.drawImage(source, 0, 0);
        g.filter = 'none';
        this.glowDirty = false;
      }
      const alpha = ctx.globalAlpha;
      ctx.globalAlpha = 0.35;
      ctx.drawImage(this.glow, src.x, src.y, src.w, src.h, dst.x + dx, dst.y + dy, dst.w, dst.h);
      ctx.globalAlpha = alpha;
    } else {
      this.glowDirty = true;
    }
    if (this.style.crt) this.paintCrt(ctx, dst, dpr);
  }

  /** The scanlines and the vignette of the two CRT looks, over the picture (T39.22; as the mockup's `overlay`). */
  paintCrt(ctx, dst, dpr) {
    crtOverlay(ctx, dst, dpr);
  }

  /**
   * The flash at the edge where a station keys (T39.22, UX38-2, D-1): a tone whose level in the newest decoder row is 0.3 and
   * more flashes as a block in the label colour of the palette (white, amber at night), outlined in the ground colour of the
   * look, at the top (vertical) or the right edge (horizontal), at its frequency. The level follows the keying at any speed.
   */
  /** The tones that flash: the markers (the channels, or the tuning of the field), and the tuned station of the single mode even
   * before the decoder has opened its channel (T38.18, as the program). */
  flashTones() {
    const hzs = this.markers.filter((m) => !m.plain && m.hz !== undefined).map((m) => m.hz);
    if (this.flashHz !== null && !hzs.some((hz) => Math.abs(hz - this.flashHz) < 5)) hzs.push(this.flashHz);
    return hzs;
  }

  /** Whether the flash of tone `hz` is lit now: inside the picture and at the level of the newest decoder row (UX38-2, D-1). */
  flashLit(hz) {
    const view = this.viewFracOfHz(hz);
    if (view < 0 || view > 1) return false;
    const full = this.toImageFrac(view);
    const col = Math.min(this.g.cols - 1, Math.floor(full * this.g.cols));
    return this.history.levelNow(col, this.range, this.auto) >= FLASH_LEVEL;
  }

  /** The lit flashes as a signature: it changes when a flash lights or goes out (UX38b-5, CR38b-7). */
  litSignature() {
    return this.flashTones().map((hz) => (this.flashLit(hz) ? '1' : '0')).join('');
  }

  paintEdges(ctx, dst, horizontal, dpr, ink) {
    if (!this.anim.edge) return;
    const [fw, fh] = horizontal ? FLASH_H : FLASH_V;
    for (const hz of this.flashTones()) {
      const view = this.viewFracOfHz(hz);
      if (view < 0 || view > 1) continue;
      if (!this.flashLit(hz)) continue;
      const x = horizontal ? dst.x + dst.w - (2 + fw) * dpr : dst.x + view * dst.w - (fw / 2) * dpr;
      // the vertical flash is below the label row, so that it does not cover the label of its tone (UX38b-2)
      const y = horizontal ? dst.y + view * dst.h - (fh / 2) * dpr : dst.y + FLASH_V_TOP * dpr;
      const { fill, outline } = flashColours(this.style.light, ink, this.style.bg);
      ctx.save();
      ctx.fillStyle = fill;
      ctx.fillRect(x, y, fw * dpr, fh * dpr);
      ctx.strokeStyle = outline;
      ctx.lineWidth = dpr;
      ctx.strokeRect(x - dpr / 2, y - dpr / 2, (fw * dpr) + dpr, (fh * dpr) + dpr);
      ctx.restore();
    }
  }

  /**
   * The ridge look (T39.22, the mockup's "Grzbiety"): every row is a profile line that rises with the level, the newest at the
   * top (vertical) or at the right edge (horizontal); each row covers the ones behind it with the ground colour.
   */
  drawRidges(ctx, dst, horizontal, col, dpr) {
    const RIDGE_ROWS = 46;
    const POINTS = 120;
    // the mockup's canvas is 270 units high: the row step and the padding are in those units
    const step = 1 / (RIDGE_ROWS - 4);
    // the horizontal view: the swing is smaller there, as in the program (T39.26, B5)
    const RIDGE_SWING_H = 0.6;
    const amp = step * (horizontal ? RIDGE_SWING_H : 3.2);
    const pad = 2 / 270;
    const style = this.style;
    const frac = this.slideFrac();
    const { x, y, w, h } = dst;
    const at = (along, across) => (horizontal ? [x + (1 - across) * w, y + along * h] : [x + along * w, y + across * h]);
    const [from, to] = this.edges();
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w, h);
    ctx.clip();
    const line = col.night ? [0xb0, 0x78, 0x40] : [95, 170, 205];
    for (let a = 0; a < RIDGE_ROWS; a++) {
      const base = (a + frac) * step;
      const units = this.history.unitsRow(a, this.range, this.auto, POINTS, from, to);
      const top = [];
      for (let i = 0; i < POINTS; i++) top.push({ along: i / (POINTS - 1), v: units[i], y: base - units[i] ** 1.1 * amp });
      const fd = 1 - style.fade * Math.min(1, a / RIDGE_ROWS);
      // the ground under the profile
      ctx.beginPath();
      const p0 = at(0, base + pad);
      ctx.moveTo(p0[0], p0[1]);
      for (const p of top) {
        const q = at(p.along, p.y);
        ctx.lineTo(q[0], q[1]);
      }
      for (let i = POINTS - 1; i >= 0; i--) {
        const q = at(top[i].along, base + pad);
        ctx.lineTo(q[0], q[1]);
      }
      ctx.closePath();
      ctx.fillStyle = `rgb(${style.bg[0]},${style.bg[1]},${style.bg[2]})`;
      ctx.fill();
      // the profile line, and the loud parts in the colour of their level
      ctx.lineWidth = 1.2 * dpr;
      ctx.strokeStyle = `rgba(${line[0]},${line[1]},${line[2]},${0.55 * fd})`;
      ctx.beginPath();
      top.forEach((p, i) => {
        const q = at(p.along, p.y);
        if (i) ctx.lineTo(q[0], q[1]);
        else ctx.moveTo(q[0], q[1]);
      });
      ctx.stroke();
      ctx.lineWidth = 1.8 * dpr;
      for (let i = 1; i < POINTS; i++) {
        const vv = Math.max(top[i].v, top[i - 1].v);
        if (vv <= 0.4) continue;
        const k = Math.round(vv * 255) * 3;
        ctx.strokeStyle = `rgba(${style.lut[k]},${style.lut[k + 1]},${style.lut[k + 2]},${fd})`;
        const q0 = at(top[i - 1].along, top[i - 1].y);
        const q1 = at(top[i].along, top[i].y);
        ctx.beginPath();
        ctx.moveTo(q0[0], q0[1]);
        ctx.lineTo(q1[0], q1[1]);
        ctx.stroke();
      }
    }
    ctx.restore();
  }

  /** Draws when something changed. Call from requestAnimationFrame. */
  draw() {
    const c = this.canvas;
    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(c.clientWidth * dpr));
    const h = Math.max(1, Math.round(c.clientHeight * dpr));
    if (c.width !== w || c.height !== h) {
      c.width = w;
      c.height = h;
      this.dirty = true;
    }
    // the rows slide between the steps of the decoder: a frame each time, with the smooth scrolling only
    if (this.anim.smoothScroll && this.rowAt) this.dirty = true;
    if (!this.dirty) return;
    this.dirty = false;
    if (this.picDirty) {
      this.picDirty = false;
      this.amberDirty = true;
      this.glowDirty = true;
      if (this.horizontal) {
        const rgba = this.history.renderHorizontal(this.range, this.auto, this.style);
        this.offH.getContext('2d').putImageData(new ImageData(rgba, this.offH.width, this.offH.height), 0, 0);
      } else {
        const rgba = this.history.render(this.range, this.auto, this.style);
        this.offCtx.putImageData(new ImageData(rgba, this.off.width, this.off.height), 0, 0);
      }
    }
    const ctx = c.getContext('2d');
    const col = this.colors();
    const axis = AXIS_H * dpr;
    const imgH = h - axis;
    if (!this.horizontal) this.picBox = { l: 0, t: 0, r: w / dpr, b: imgH / dpr };
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = col.panel;
    ctx.fillRect(0, 0, w, h);
    if (this.horizontal) {
      this.drawHorizontal(ctx, w, h, dpr, col);
      this.paintSelection(ctx, dpr, col);
      this.paintNote(ctx, dpr);
      return;
    }
    ctx.imageSmoothingEnabled = true;
    const [edgeA, edgeB] = this.edges();
    let source = this.off;
    if (col.night) {
      if (this.amberDirty) {
        const img = this.offCtx.getImageData(0, 0, this.off.width, this.off.height);
        this.amberCtx.putImageData(new ImageData(amberRgba(img.data), img.width, img.height), 0, 0);
        this.amberDirty = false;
      }
      source = this.amber;
    } else {
      this.amberDirty = true;
    }
    this.paintPicture(ctx, { x: 0, y: 0, w, h: imgH }, { x: edgeA * this.off.width, y: 0, w: (edgeB - edgeA) * this.off.width, h: this.off.height }, source, false, col, dpr);
    if (this.brightness < 1) {
      ctx.fillStyle = `rgba(0,0,0,${1 - this.brightness})`;
      ctx.fillRect(0, 0, w, imgH);
    }
    this.paintRange(ctx, { x: 0, y: 0, w, h: imgH }, false, dpr, col.label || '#fff', 'dim');
    const x = (hz) => this.viewFracOfHz(hz) * w;
    if (this.band) {
      ctx.fillStyle = 'rgba(255,255,255,0.12)';
      ctx.fillRect(x(this.band.from), 0, x(this.band.to) - x(this.band.from), imgH);
    }
    ctx.font = `${Math.round(12 * dpr)}px ui-monospace, Consolas, monospace`;
    ctx.textBaseline = 'top';
    // the lines first, then the labels on a dark backing, so that no line crosses a label; the lines and labels are
    // drawn after the picture, without any filter, in the colours of the palette
    const labelColor = col.label || '#fff';
    const labels = [];
    for (const m of this.markers) {
      const px = Math.round(x(m.hz));
      if (m.plain) {
        // a thin line (the space tone of the RTTY pair), with a short label on the outer side of the pair
        ctx.strokeStyle = labelColor;
        ctx.lineWidth = dpr;
        ctx.beginPath();
        ctx.moveTo(px + 0.5, 0);
        ctx.lineTo(px + 0.5, imgH);
        ctx.stroke();
        if (m.label && this.showLabel(m)) labels.push({ px, m });
        continue;
      }
      ctx.strokeStyle = m.tag ? QUEUE_COLOR : m.alarm ? col.alarm : col.error;
      ctx.lineWidth = (m.tag ? 3 : 1.5) * dpr;
      ctx.beginPath();
      ctx.moveTo(px, 0);
      ctx.lineTo(px, imgH);
      ctx.stroke();
      if (this.showLabel(m)) labels.push({ px, m });
    }
    // S-1: a label takes its full text where it stays clear of the labels placed before it, else its short form (the frequency),
    // else it is left out and counted in "+N" at the right end (the program's `place_top_labels`)
    const place = (px, m, text) => {
      const tw = ctx.measureText(text).width;
      const gap = LABEL_GAP * dpr;
      const wantsLeft = m.side === 'left' && px >= tw + gap + 2 * dpr;
      const placeLeft = wantsLeft || px + gap + tw > w;
      const lx = placeLeft ? px - gap : px + gap;
      const span = placeLeft ? [lx - tw - 2 * dpr, lx + 2 * dpr] : [lx - 2 * dpr, lx + tw + 2 * dpr];
      return { text, tw, lx, placeLeft, span };
    };
    const items = labels.map(({ px, m }) => ({ m, full: place(px, m, tagged(m, m.label)), short: m.short ? place(px, m, tagged(m, m.short)) : null }));
    const plan = placeTopLabels(items.map((it) => ({ full: it.full.span, short: it.short ? it.short.span : null })), 4 * dpr);
    let hidden = 0;
    const draw = (p) => {
      ctx.fillStyle = 'rgba(0,0,0,0.6)';
      ctx.fillRect(p.span[0], 0, p.span[1] - p.span[0], 16 * dpr);
      ctx.fillStyle = labelColor;
      ctx.textAlign = p.placeLeft ? 'right' : 'left';
      ctx.fillText(p.text, p.lx, 2 * dpr);
    };
    items.forEach((it, i) => {
      if (plan[i] === 'hidden') hidden++;
      else draw(plan[i] === 'full' ? it.full : it.short);
    });
    if (hidden > 0) {
      const text = `+${hidden}`;
      const tw = ctx.measureText(text).width;
      draw({ text, tw, lx: w - LABEL_GAP * dpr, placeLeft: true, span: [w - LABEL_GAP * dpr - tw - 2 * dpr, w - LABEL_GAP * dpr + 2 * dpr] });
    }
    // the flash at the top edge, after the labels of the tones (UX38-2)
    this.paintEdges(ctx, { x: 0, y: 0, w, h: imgH }, false, dpr, labelColor);
    this.paintRange(ctx, { x: 0, y: 0, w, h: imgH }, false, dpr, labelColor, 'note');
    if (this.hoverX !== null) {
      const px = this.hoverX * w;
      const hz = this.g.hz_at_left + this.toImageFrac(this.hoverX) * this.g.hz_span;
      let label = this.hoverLabel(hz);
      let color = labelColor;
      const pair = this.preview ? this.preview(Math.round(hz)) : null;
      ctx.lineWidth = dpr;
      if (pair) {
        // the pair as a click here would set it: two lines at both tones (2 px: a 1 px line is lost on the noise), red when a
        // tone would fall out of band; a tone that lies outside the picture is shown by an arrow at the edge it is beyond
        ctx.lineWidth = 2 * dpr;
        ctx.strokeStyle = pair.ok ? 'rgba(255,255,255,0.8)' : col.error;
        if (pair.ok && col.night) ctx.strokeStyle = 'rgba(224,168,114,0.9)';
        for (const tone of pair.tones) {
          const tx = Math.round(x(tone));
          if (tx < 0 || tx > w) {
            ctx.fillStyle = pair.ok ? ctx.strokeStyle : col.error;
            ctx.textBaseline = 'middle';
            ctx.textAlign = tx < 0 ? 'left' : 'right';
            ctx.fillText(tx < 0 ? '◀' : '▶', tx < 0 ? 2 * dpr : w - 2 * dpr, imgH / 2);
            ctx.textBaseline = 'top';
            continue;
          }
          ctx.beginPath();
          ctx.moveTo(tx, 0);
          ctx.lineTo(tx, imgH);
          ctx.stroke();
        }
        ctx.lineWidth = dpr;
        label = pair.label;
        if (!pair.ok) color = col.error;
      } else {
        ctx.strokeStyle = 'rgba(255,255,255,0.5)';
        ctx.beginPath();
        ctx.moveTo(px, 0);
        ctx.lineTo(px, imgH);
        ctx.stroke();
      }
      ctx.fillStyle = color;
      ctx.textBaseline = 'bottom';
      ctx.textAlign = this.hoverX > 0.5 ? 'right' : 'left';
      ctx.fillText(label, this.hoverX > 0.5 ? px - 5 * dpr : px + 5 * dpr, imgH - 3 * dpr);
      ctx.textBaseline = 'top';
    }
    // the axis
    ctx.fillStyle = col.dim;
    ctx.strokeStyle = col.dim;
    ctx.lineWidth = dpr;
    ctx.font = `${Math.round(11 * dpr)}px system-ui, sans-serif`;
    const ticks = this.ticks();
    const positions = ticks.map((tick, i) => {
      const px = Math.round(this.viewFracOfHz(tick.hz) * (w - 1)) + 0.5;
      const width = ctx.measureText(tick.label).width;
      const last = i === ticks.length - 1;
      // the first stands at its tick; the others are centred on theirs, the last kept inside the canvas (U18: right-aligned to its
      // tick it covered the place of "3000"); where the last tick is the edge of the picture it ends at the edge
      const left = i === 0 ? px : last ? Math.min(px - width / 2, w - width) : px - width / 2;
      return { px, left, right: left + width, hz: tick.hz, label: tick.label };
    });
    ctx.textAlign = 'left';
    // U18: the labels that would collide are chosen by rank (the ends, the thousands, the rest), not left to chance
    const shown = pickAxisLabels(positions, 5 * dpr);
    this.axisDrawn = positions.filter((_, i) => shown[i]).map((t) => ({ label: t.label, left: t.left / dpr, right: t.right / dpr })); // read by the tests
    positions.forEach((t, i) => {
      ctx.beginPath();
      ctx.moveTo(t.px, imgH);
      ctx.lineTo(t.px, imgH + 4 * dpr);
      ctx.stroke();
      if (shown[i]) ctx.fillText(t.label, t.left, imgH + 5 * dpr);
    });
    this.paintSelection(ctx, dpr, col);
    this.paintNote(ctx, dpr);
  }
}
