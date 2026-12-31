// The colours of the waterfall of the page (T39.3): the same arithmetic as `cw-app` (crates/cw-app/src/waterfall.rs),
// so that both editions draw the same picture. The decoder gives the bins in dB (cw-web, `take_spectrum_db`); the page
// keeps them, smooths the noise floor and the peak of each row, and makes the RGBA of the history.
// Constants and formulas are those of waterfall.rs; the tests (tools/web/test-waterfall-levels.mjs) check the same values.
import { DEFAULT_STYLE } from './waterfall-looks.js';

/** Rows of history kept (as `ROWS` of the engine). */
export const ROWS = 256;
/** Seconds of one column of the horizontal picture: one spectrum row, 256 samples at 8 kHz (as `COLUMN_S`). */
export const COLUMN_S = 256 / 8000;
/** A decoder row begins this long before its middle, which is the time it comes with, seconds (as `HALF_ROW_S`). */
export const HALF_ROW_S = COLUMN_S / 2;
/** Spectrum rows the decoder makes per second (as `1 / COLUMN_S`, 31.25). */
export const ENGINE_ROWS_PER_S = 8000 / 256;
/** The speed of the horizontal picture in columns per second: the range of the setting and its default (T38.16; 8 since FUNC6.3, was 4). */
export const SPEED_MIN = 1;
export const SPEED_MAX = 31;
export const SPEED_DEFAULT = 8;
/** The default speed of the vertical picture, rows a second (D-4, T39.66: 16, was 8; as `WF_SPEED_V_DEFAULT` of the program). */
export const SPEED_DEFAULT_V = 16;

/**
 * The column of decoder row `n` at `rowsPerS` columns per second (T38.16, as `speed_group` of the program): the rows of one
 * column share a number, and the picture takes their loudest value per bin.
 */
export function speedGroup(n, rowsPerS) {
  return Math.floor((n * rowsPerS * 256) / 8000);
}

/** Seconds of one column at `rowsPerS` columns per second; 0 means every decoder row is a column (as `COLUMN_S`). */
export function columnSeconds(rowsPerS) {
  return rowsPerS > 0 ? 1 / rowsPerS : COLUMN_S;
}

/**
 * When each column of the picture began, seconds: the place of a moment on the picture (FUNC6.2, as `ColumnTimes` of `cw_lang::wf_letters`). It
 * remembers as many columns again that have left the picture, because a word whose first letter is gone still shows the others.
 */
export class ColumnTimes {
  /** @param columns columns of the whole picture */
  constructor(columns) {
    this.columns = columns;
    this.starts = [];
  }

  /** A new column at the right edge, which began at `startS`. */
  push(startS) {
    if (this.starts.length >= 2 * this.columns) this.starts.shift();
    this.starts.push(startS);
  }

  /**
   * The place of the time `tS`, in columns from the left edge of the picture: negative when it has left the picture, up to the number of
   * columns at the right edge; `columnS` is the length of the newest column, seconds. `null` for a moment before the oldest column remembered.
   */
  xOf(tS, columnS) {
    let lo = 0; // the number of columns that began by `tS`
    let hi = this.starts.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.starts[mid] <= tS) lo = mid + 1;
      else hi = mid;
    }
    if (lo === 0) return null;
    const i = lo - 1;
    const start = this.starts[i];
    const length = i + 1 < this.starts.length ? this.starts[i + 1] - start : columnS;
    return this.columns - this.starts.length + i + (length > 0 ? (tS - start) / length : 0);
  }
}

/** The steps of the time scale of the horizontal picture, seconds, from the finest (UX38-3, as `TIME_STEPS_S` of the program). */
export const TIME_STEPS_S = [2, 5, 10, 15, 30, 60];

// the vertical edge flash sits this far below the top of the picture, points: on the newest rows (the labels, which it must not cover, are at the axis
// since FUNC6.4; as FLASH_V_TOP of the program)
export const FLASH_V_TOP = 2;

/**
 * The step of the time scale (UX38-3, as `time_step_s`): the finest of `TIME_STEPS_S` at which two neighbouring ticks stand at
 * least the width of the longest label plus `gap` apart. `width` is the width of the picture and `labelW(secs)` the width of
 * the label of a tick of `secs`, in the same units (their digits are equally wide: the longest is the one of the largest tick).
 */
export function timeStepS(columns, columnS, width, labelW, gap) {
  const total = columns * columnS;
  for (const step of TIME_STEPS_S) {
    const ticks = timeTicks(columns, columnS, step);
    if (ticks.length === 0) continue;
    const spacing = (step / total) * width;
    if (spacing >= labelW(ticks[ticks.length - 1].secs) + gap) return step;
  }
  return TIME_STEPS_S[TIME_STEPS_S.length - 1];
}

/**
 * The ticks of the time scale of the horizontal picture (T39.16, as `time_ticks`): every `stepS` seconds back from the newest
 * column, as `{secs, frac}` (`frac`: the distance from the right edge as a fraction of the picture width). A tick past the
 * start of the picture is not given.
 */
export function timeTicks(columns, columnS, stepS) {
  const total = columns * columnS;
  const out = [];
  for (let s = stepS; stepS > 0 && s < total; s += stepS) out.push({ secs: s, frac: s / total });
  return out;
}
/** A column whose loudest bins lie under this is digital silence, dB (nothing at all is -120). */
const NO_SOUND_DB = -119;

/** Smoothing of the noise floor and of the peak, per row (as `LEVEL_ALPHA`). */
export const LEVEL_ALPHA = 0.05;

/** The smoothing for a column of `count` decoder rows: the constant of one row, applied `count` times (T38.16, as the program). */
export function levelAlpha(count) {
  return count <= 1 ? LEVEL_ALPHA : 1 - (1 - LEVEL_ALPHA) ** count;
}
/** The noise floor is the median of the first bins up to this count (bins 26..=448 of the engine: 423 bins). */
export const FLOOR_BINS = 423;
/** The peak of a row is the bin this far up the sorted row (the loudest 1 % of the bins). */
export const PEAK_FRACTION = 0.99;
/** Manual range: the dark end sits this far under the noise floor, dB. */
export const MANUAL_MARGIN_DB = 5;
/** Auto range: the dark end sits this far under the noise floor, dB. */
export const AUTO_FLOOR_MARGIN_DB = 3;
/** Auto range: the top sits this far over the peak, dB. */
export const AUTO_HEADROOM_DB = 3;
/** Auto range: the narrowest natural span, dB. */
export const AUTO_MIN_SPAN_DB = 24;
/** Auto range: the limits of the span with the contrast offset, dB. */
export const AUTO_SPAN_LIMITS_DB = [12, 90];
/** The contrast setting at its default, dB (as `DEFAULT_RANGE_DB` of the engine). */
export const DEFAULT_RANGE_DB = 45;

/** Writes the colour of a level `v` (`0..1`, clamped; not finite: 0) as RGB bytes at `out[at..at+3]`, on the scale `lut`. */
export function paletteInto(v, out, at, lut = DEFAULT_STYLE.lut) {
  const x = Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0;
  const k = Math.round(x * 255) * 3;
  out[at] = lut[k];
  out[at + 1] = lut[k + 1];
  out[at + 2] = lut[k + 2];
}

/** The colour `[r, g, b]` of a position `v` on the scale of the default look (as `paletteInto`). */
export function paletteRgb(v) {
  const out = new Uint8ClampedArray(3);
  paletteInto(v, out, 0);
  return [out[0], out[1], out[2]];
}

/** Where a level `db` lies on the scale that starts at `lo` and is `span` dB wide, 0..1 (not finite: 0). */
export function unitOf(db, lo, span) {
  const v = (db - lo) / span;
  return Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0;
}

/**
 * The scale of a row as `{lo, span}` in dB, from its smoothed floor and peak and the contrast setting (as `scale_of`). The manual
 * scale takes the floor of the whole band; the auto scale takes `activeDb`, the floor of the active part of the band (T39.65;
 * the floor itself when the argument is left out).
 */
export function scaleOf(floorDb, peakDb, rangeDb, auto, activeDb = floorDb) {
  if (!auto) return { lo: floorDb - MANUAL_MARGIN_DB, span: rangeDb };
  const lo = activeDb - AUTO_FLOOR_MARGIN_DB;
  const natural = Math.max(peakDb + AUTO_HEADROOM_DB - lo, AUTO_MIN_SPAN_DB);
  const span = natural + (rangeDb - DEFAULT_RANGE_DB);
  return { lo, span: Math.min(AUTO_SPAN_LIMITS_DB[1], Math.max(AUTO_SPAN_LIMITS_DB[0], span)) };
}

/** The noise floor (median of the first `FLOOR_BINS` bins) and the peak (`PEAK_FRACTION` up the sorted row), dB (as `row_levels`). */
export function rowLevels(db) {
  if (db.length === 0) return { floor: 0, peak: 0 };
  const floorBins = Float64Array.from(db.subarray(0, Math.min(FLOOR_BINS, db.length))).sort();
  const all = Float64Array.from(db).sort();
  return {
    floor: floorBins[Math.floor(floorBins.length / 2)],
    peak: all[Math.floor((all.length - 1) * PEAK_FRACTION)],
  };
}

/** The noise tracker of a bin rises this fast per decoder row (slowly: the keying does not lift it) (T39.65, as `NOISE_UP`). */
export const NOISE_UP = 0.01;
/** The noise tracker of a bin falls this fast per decoder row (T39.65, as `NOISE_DOWN`). */
export const NOISE_DOWN = 0.05;
/** The bins of the active part of the band are less than this far under the loud end of the band's noise, dB (T39.65). */
export const ACTIVE_WINDOW_DB = 20;
/** The loud end of the band's noise is this far up the sorted noise estimates (T39.65). */
export const ACTIVE_REF_FRACTION = 0.95;
/** Fewer active bins than this: the band has no clear active part and the floor of the whole band is used (T39.65). */
export const ACTIVE_MIN_BINS = 8;

/**
 * Moves the noise estimate of every bin towards the row `db` (T39.65, as `track_noise`): a fall follows quickly, a rise slowly,
 * so a keyed signal does not lift the estimate and the estimate is the level of the noise at that frequency. A column of `count`
 * decoder rows applies the step `count` times. `noise` is changed in place; with `fresh` it is set to the row.
 */
export function trackNoise(noise, db, count, fresh) {
  const up = 1 - (1 - NOISE_UP) ** count;
  const down = 1 - (1 - NOISE_DOWN) ** count;
  for (let i = 0; i < noise.length; i++) {
    if (fresh) noise[i] = db[i];
    else noise[i] += (db[i] < noise[i] ? down : up) * (db[i] - noise[i]);
  }
}

/**
 * The noise floor of the active part of the band, dB (T39.65, as `active_floor`): the median of the row `db` over the bins (up to
 * `FLOOR_BINS`) whose noise estimate is less than `ACTIVE_WINDOW_DB` under the loud end of the estimates (`ACTIVE_REF_FRACTION`
 * up the sorted ones). Audio from a narrow filter has most of its band empty; there the plain median is the level of the empty
 * part, and the noise inside the filter would fill the scale. A band that is noise everywhere is active everywhere and the
 * result is the plain median. Fewer than `ACTIVE_MIN_BINS` active bins: the plain median.
 */
export function activeFloor(db, noise) {
  const n = Math.min(FLOOR_BINS, db.length, noise.length);
  if (n === 0) return 0;
  const sorted = Float64Array.from(noise.subarray(0, n)).sort();
  const ref = sorted[Math.floor((n - 1) * ACTIVE_REF_FRACTION)];
  const picked = [];
  for (let i = 0; i < n; i++) if (noise[i] > ref - ACTIVE_WINDOW_DB) picked.push(db[i]);
  const pool = picked.length >= ACTIVE_MIN_BINS ? Float64Array.from(picked) : Float64Array.from(db.subarray(0, n));
  pool.sort();
  return pool[Math.floor(pool.length / 2)];
}

/**
 * One cell: the colour of the level `unit` on the scale of the style, faded towards its ground by `fadeK` (the mockup's
 * `mixTo`; 0 is no fade). Written at `out[at..at+3]` with the alpha 255 (as `cell_rgba` of waterfall.rs).
 */
function cellInto(unit, fadeK, style, out, at) {
  const k = Math.round(unit * 255) * 3;
  for (let c = 0; c < 3; c++) {
    const base = style.lut[k + c];
    out[at + c] = fadeK > 0 ? Math.round(base + (style.bg[c] - base) * fadeK) : base;
  }
  out[at + 3] = 255;
}

/** The dB rows of the picture with the smoothed levels of each row; `render` makes the RGBA of the history. */
export class LevelHistory {
  /** @param cols bins per row (486) */
  constructor(cols) {
    this.cols = cols;
    this.db = new Float32Array(ROWS * cols);
    this.levels = new Float64Array(ROWS * 3); // (floor, peak, active floor) of each row
    this.noise = new Float64Array(cols); // the noise of each bin (T39.65)
    this.active = 0; // the smoothed floor of the active part of the band (T39.65)
    this.head = 0; // the row written next
    this.rows = 0; // rows written, at most ROWS
    this.floor = 0;
    this.peak = 0;
    this.primed = false;
    this.now = new Float32Array(cols); // the newest decoder row in dB (UX38-2, D-1)
    this.hasNow = false;
    this.blank = null; // a stopped picture (FUNC8.5): 1 for a row whose levels are not there; it has the ground colour
  }

  /** Keeps the newest decoder row, whatever the speed: the edge flash reads it (`levelNow`). */
  setNow(row) {
    if (row.length !== this.cols) return;
    this.now.set(row);
    this.hasNow = true;
  }

  /** Forgets the newest decoder row (a clear, the end of a session or of a file): no flash stays lit (CR38-6). */
  clearNow() {
    this.now.fill(0);
    this.hasNow = false;
  }

  /**
   * The level `0..1` of the newest decoder row at bin column `col`, on the scale of the picture (UX38-2, D-1; as the program's
   * `level_now`): it follows the keying at any speed. Outside the row: 0.
   */
  levelNow(col, rangeDb, auto) {
    if (!this.hasNow || col < 0 || col >= this.cols) return 0;
    const { floor, peak, active } = this.primed
      ? { floor: this.floor, peak: this.peak, active: this.active }
      : { ...rowLevels(this.now), active: activeFloor(this.now, this.now) };
    const { lo, span } = scaleOf(floor, peak, rangeDb, auto, active);
    return unitOf(this.now[col], lo, span);
  }

  /**
   * Adds one row of `cols` dB values; a row of another length is ignored. `count` is the number of decoder rows the column
   * holds (T38.16, as the program): the smoothing is applied `count` times, so the level follows the signal in the same seconds.
   */
  push(row, count = 1) {
    if (row.length !== this.cols) return;
    const { floor, peak } = rowLevels(row);
    // a column without any sound (the silence of a receiver that was away, T44.41) tells nothing of the noise: the scale stays, or the sound that comes
    // next is a bright line through the whole picture
    const silent = this.primed && peak < NO_SOUND_DB;
    if (!silent) trackNoise(this.noise, row, count, !this.primed);
    const active = activeFloor(row, this.noise);
    if (this.primed) {
      const alpha = silent ? 0 : levelAlpha(count);
      this.floor += alpha * (floor - this.floor);
      this.peak += alpha * (peak - this.peak);
      this.active += alpha * (active - this.active);
    } else {
      this.floor = floor;
      this.peak = peak;
      this.active = active;
      this.primed = true;
    }
    this.db.set(row, this.head * this.cols);
    this.levels[this.head * 3] = this.floor;
    this.levels[this.head * 3 + 1] = this.peak;
    this.levels[this.head * 3 + 2] = this.active;
    this.head = (this.head + 1) % ROWS;
    this.rows = Math.min(ROWS, this.rows + 1);
  }

  /** The scale `{lo, span}` of the stored row `src` (T39.65: the auto scale takes the floor of the active part of the band). */
  scaleAt(src, rangeDb, auto) {
    return scaleOf(this.levels[src * 3], this.levels[src * 3 + 1], rangeDb, auto, this.levels[src * 3 + 2]);
  }

  /**
   * The level `0..1` of the newest row at bin column `col`, on the scale of the picture (T39.22: the edge flash of a station).
   * Outside the history: 0.
   */
  levelAt(col, rangeDb, auto) {
    if (this.rows === 0 || col < 0 || col >= this.cols) return 0;
    const src = (this.head + ROWS - 1) % ROWS;
    if (this.blank?.[src]) return 0;
    const { lo, span } = this.scaleAt(src, rangeDb, auto);
    return unitOf(this.db[src * this.cols + col], lo, span);
  }

  /**
   * The level `0..1` of a row of dB values (the column being made at a speed, T38.16) at bin column `col`, on the scale of the
   * newest written row, as the program's `level_at` for a pending column.
   */
  levelOfRow(row, col, rangeDb, auto) {
    if (col < 0 || col >= this.cols || col >= row.length) return 0;
    let scale = scaleOf(row[col], row[col], rangeDb, auto);
    if (this.rows > 0) scale = this.scaleAt((this.head + ROWS - 1) % ROWS, rangeDb, auto);
    const { lo, span } = scale;
    return unitOf(row[col], lo, span);
  }

  /**
   * The levels `0..1` of the row `age` (0 the newest) at `n` points across the part `from..to` of the picture (fractions), for
   * the ridge look (T39.22; as `units_row`). A row not yet written gives zeros.
   */
  unitsRow(age, rangeDb, auto, n, from, to) {
    const out = new Float64Array(n);
    if (age >= this.rows || n === 0) return out;
    const src = (this.head + ROWS - 1 - age) % ROWS;
    if (this.blank?.[src]) return out;
    const { lo, span } = this.scaleAt(src, rangeDb, auto);
    for (let i = 0; i < n; i++) {
      const u = n > 1 ? i / (n - 1) : 0;
      const p = Math.min(1, Math.max(0, from + (to - from) * u)) * (this.cols - 1);
      const j = Math.floor(p);
      const k = Math.min(j + 1, this.cols - 1);
      const f = p - j;
      out[i] = unitOf(this.db[src * this.cols + j] * (1 - f) + this.db[src * this.cols + k] * f, lo, span);
    }
    return out;
  }

  /**
   * The RGBA bytes of the picture turned for the horizontal view (`ROWS * cols * 4`): `ROWS` columns of time, the newest at
   * the right edge, and `cols` rows of frequency, the lowest at the top (as `rgba_horizontal` of waterfall.rs). `style` is the
   * look (`styleOf`): its scale, and the fade of the old rows.
   */
  renderHorizontal(rangeDb, auto, style = DEFAULT_STYLE) {
    // the history not yet filled takes the ground of the look, not black (T39.41, as the program's empty history)
    const out = new Uint8ClampedArray(ROWS * this.cols * 4);
    const [gr, gg, gb] = style.bg;
    for (let i = 0; i < out.length; i += 4) {
      out[i] = gr;
      out[i + 1] = gg;
      out[i + 2] = gb;
      out[i + 3] = 255; // opaque
    }
    for (let age = 0; age < this.rows; age++) {
      const x = ROWS - 1 - age;
      const src = (this.head + ROWS - 1 - age) % ROWS;
      if (this.blank?.[src]) continue;
      const { lo, span } = this.scaleAt(src, rangeDb, auto);
      const fadeK = (age / ROWS) * style.fade;
      for (let c = 0; c < this.cols; c++) {
        const o = (c * ROWS + x) * 4;
        cellInto(unitOf(this.db[src * this.cols + c], lo, span), fadeK, style, out, o);
      }
    }
    return out;
  }

  /**
   * The RGBA bytes of the picture (`cols * ROWS * 4`), the newest row first; rows not yet written are black. `style` as in
   * `renderHorizontal`.
   */
  render(rangeDb, auto, style = DEFAULT_STYLE) {
    const out = new Uint8ClampedArray(this.cols * ROWS * 4);
    for (let r = 0; r < ROWS; r++) {
      const o = r * this.cols * 4;
      if (r >= this.rows) {
        for (let c = 0; c < this.cols; c++) out[o + c * 4 + 3] = 255; // black: the rest is zero
        continue;
      }
      const src = (this.head + ROWS - 1 - r) % ROWS;
      if (this.blank?.[src]) {
        for (let c = 0; c < this.cols; c++) out.set([...style.bg.slice(0, 3), 255], o + c * 4);
        continue;
      }
      const { lo, span } = this.scaleAt(src, rangeDb, auto);
      const fadeK = (r / ROWS) * style.fade;
      for (let c = 0; c < this.cols; c++) {
        cellInto(unitOf(this.db[src * this.cols + c], lo, span), fadeK, style, out, o + c * 4);
      }
    }
    return out;
  }
}

/**
 * The colours of an edge flash (CR38-1, as the program's `flash_colours`): the label colour with the backing as its outline; on the
 * light look (`paper`) the flash is the dark ink of its labels with a light outline, so it shows on the light ground.
 * @param light the look is light (`style.light`)
 * @param ink the label colour (a CSS colour)
 * @param bg the backing colour `[r, g, b]`
 * @returns {{fill: string, outline: string}}
 */
export function flashColours(light, ink, bg) {
  if (light) return { fill: '#12234a', outline: 'rgba(255,255,255,0.878)' };
  return { fill: ink, outline: `rgb(${bg[0]},${bg[1]},${bg[2]})` };
}


/** How far (Hz) a click may be from a confirmed track and still tune to the track (T39.67; `cw_engine::waterfall::SNAP_HZ`). */
export const SNAP_HZ = 30;
/** A station farther than this many times the capture range is not mentioned (`FAR_CAPTURES`). */
export const FAR_CAPTURES = 3;

/**
 * What a click at `hz` means for the confirmed `tracks` (Hz) and the capture range (T39.67): the arithmetic of
 * `cw_engine::waterfall::resolve_click`, which the program uses (the tests give both the same cases).
 * `{ kind: 'plain' | 'snapped' | 'far', hz, station? }`: `hz` is what a click tunes to (a multiple of 5 Hz, in `min`..`max`): the track for
 * `snapped`, the clicked frequency otherwise; `far` also names the `station` that is out of reach (shown under the pointer).
 * With no capture range (many signals: `capture` is `Infinity`) no station is out of reach.
 */
export function resolveClick(hz, tracks, capture, min = 200, max = 3500) {
  const round5 = (x) => Math.min(max, Math.max(min, Math.round(x / 5) * 5));
  let best = null;
  for (const t of tracks || []) if (Number.isFinite(t) && (best === null || Math.abs(t - hz) < Math.abs(best - hz))) best = t;
  if (best === null) return { kind: 'plain', hz: round5(hz) };
  const d = Math.abs(best - hz);
  if (d <= SNAP_HZ) return { kind: 'snapped', hz: round5(best) };
  if (d > capture && d <= FAR_CAPTURES * capture) return { kind: 'far', hz: round5(hz), station: round5(best) };
  return { kind: 'plain', hz: round5(hz) };
}
