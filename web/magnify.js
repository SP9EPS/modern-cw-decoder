// "Magic selection" (M50, T50.7, F08): the rectangle of time and frequency, its limits, the keys that move it, the comparison of the two readings and
// the number that tells a late result from a current one. The same rules as `cw_lang::magnify` of the program (the names are the same; the tests of
// both hold the same vectors). No page, no sound in this file.

export const MIN_LEN_S = 0.5;
export const MAX_LEN_S = 20;
export const MIN_BAND_HZ = 40;
export const MAX_BAND_HZ = 1000;
export const MAX_HZ = 3900;
export const DEFAULT_LEN_S = 6;
export const DEFAULT_HALF_BAND_HZ = 150;
export const STEP_T_S = 0.5;
export const STEP_F_HZ = 10;
export const MARGIN_S = 0.3;
/** The seconds a character of the main reading is kept (the length of the monitor buffer). */
export const KEEP_S = 300;

/** The width of the panel of the Magic selection (the program's `magnify::PANEL_W`). */
export const PANEL_W = 440;

/**
 * Where the panel stands (T50.10, P3; the program's `magnify::panel_place`): in the bottom right corner of the part of the window left of the side panel
 * (of width `side`, 0 when there is none), so that the queue and the rows of the Radar stay visible. Returns `[right offset, width]`; the panel gets
 * narrower in a narrow window, not under 280 px.
 */
export function panelPlace(windowW, side) {
  const free = Math.max(0, windowW - side - 16);
  return [side + 8, Math.min(PANEL_W, Math.max(280, free))];
}

/** Why a selection is refused (the keys of the strings `mg_ref_*` are `refusalKey`). */
export const Refusal = Object.freeze({ TooShort: 'TooShort', TooLong: 'TooLong', BandTooNarrow: 'BandTooNarrow', BandTooWide: 'BandTooWide', AboveLimit: 'AboveLimit', Expired: 'Expired', NoSamples: 'NoSamples' });

/** The key of the string that says a refusal. */
export function refusalKey(r) {
  switch (r) {
    case Refusal.TooShort:
    case Refusal.TooLong:
      return 'mg_ref_time';
    case Refusal.Expired:
      return 'mg_ref_expired';
    case Refusal.NoSamples:
      return 'mg_ref_nosound';
    default:
      return 'mg_ref_band';
  }
}

/** A selection from two corners given in any order. */
export function makeSelection(tA, tB, fA, fB) {
  return { t0: Math.min(tA, tB), t1: Math.max(tA, tB), fLo: Math.min(fA, fB), fHi: Math.max(fA, fB) };
}

export const lenS = (s) => s.t1 - s.t0;
export const widthHz = (s) => s.fHi - s.fLo;
export const centreHz = (s) => 0.5 * (s.fLo + s.fHi);

/** The selection the key opens: the last 6 s up to `nowS`, +-150 Hz round `centre`. */
export function defaultAround(nowS, centre) {
  const s = makeSelection(nowS - DEFAULT_LEN_S, nowS, centre - DEFAULT_HALF_BAND_HZ, centre + DEFAULT_HALF_BAND_HZ);
  return fit(s, nowS);
}

/** Moves the start to `oldestS` when it is earlier (the buffer does not reach so far back); the end stays. */
export function startNotBefore(sel, oldestS, headS) {
  const s = { ...sel };
  if (s.t0 < oldestS) {
    s.t0 = oldestS;
    if (s.t1 < s.t0 + MIN_LEN_S) s.t1 = Math.min(s.t0 + MIN_LEN_S, Math.max(headS, s.t1));
  }
  return s;
}

/** Why the selection is refused, or null: `oldestS` is the time of the oldest sound the monitor holds, `headS` that of the newest. */
export function check(s, oldestS, headS) {
  const all = [s.t0, s.t1, s.fLo, s.fHi, oldestS, headS];
  if (!all.every(Number.isFinite) || s.fHi > MAX_HZ || s.fLo < 0) return Refusal.AboveLimit;
  if (lenS(s) < MIN_LEN_S - 1e-9) return Refusal.TooShort;
  if (lenS(s) > MAX_LEN_S + 1e-9) return Refusal.TooLong;
  if (widthHz(s) < MIN_BAND_HZ - 1e-9) return Refusal.BandTooNarrow;
  if (widthHz(s) > MAX_BAND_HZ + 1e-9) return Refusal.BandTooWide;
  if (headS <= oldestS || s.t0 >= headS) return Refusal.NoSamples;
  if (s.t0 < oldestS - 1e-9) return Refusal.Expired;
  return null;
}

/** Brings the rectangle into the limits (a new object): the end is not later than `headS`, the length and the band are cut or widened, a too long selection loses its older part. */
export function fit(sel, headS) {
  const s = { ...sel };
  if (s.t1 > headS) {
    s.t0 -= s.t1 - headS;
    s.t1 = headS;
  }
  const len = Math.min(MAX_LEN_S, Math.max(MIN_LEN_S, lenS(s)));
  if (lenS(s) > MAX_LEN_S) s.t0 = s.t1 - len;
  else s.t1 = s.t0 + len;
  if (s.t1 > headS) {
    s.t0 -= s.t1 - headS;
    s.t1 = headS;
  }
  const c = centreHz(s);
  const w = Math.min(MAX_BAND_HZ, Math.max(MIN_BAND_HZ, widthHz(s)));
  s.fLo = c - w / 2;
  s.fHi = c + w / 2;
  if (s.fLo < 0) {
    s.fHi -= s.fLo;
    s.fLo = 0;
  }
  if (s.fHi > MAX_HZ) {
    s.fLo -= s.fHi - MAX_HZ;
    s.fHi = MAX_HZ;
  }
  return s;
}

/** The arrow keys: `dx` steps in time, `dy` steps in frequency; with `shift` the rectangle grows (time later, band wider) instead of moving. */
export function nudge(sel, dx, dy, shift, headS) {
  const s = { ...sel };
  if (dx) {
    const d = dx * STEP_T_S;
    if (shift) s.t1 += d;
    else {
      s.t0 += d;
      s.t1 += d;
    }
  }
  if (dy) {
    const d = dy * STEP_F_HZ;
    if (shift) {
      s.fLo -= d;
      s.fHi += d;
    } else {
      s.fLo += d;
      s.fHi += d;
    }
  }
  return fit(s, headS);
}

/** Compares two readings word by word (the longest common subsequence): `[a, b]`, each a list of `{text, differs}`. */
export function compare(a, b) {
  const wa = a.split(/\s+/).filter(Boolean);
  const wb = b.split(/\s+/).filter(Boolean);
  const n = wa.length;
  const m = wb.length;
  const l = Array.from({ length: n + 1 }, () => new Array(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) l[i][j] = wa[i] === wb[j] ? l[i + 1][j + 1] + 1 : Math.max(l[i + 1][j], l[i][j + 1]);
  const ra = [];
  const rb = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && wa[i] === wb[j]) {
      ra.push({ text: wa[i], differs: false });
      rb.push({ text: wb[j], differs: false });
      i++;
      j++;
    } else if (j >= m || (i < n && l[i + 1][j] >= l[i][j + 1])) {
      ra.push({ text: wa[i], differs: true });
      i++;
    } else {
      rb.push({ text: wb[j], differs: true });
      j++;
    }
  }
  return [ra, rb];
}

/** The record of the last characters of the main reading with their time and tone. */
export class HeardLog {
  constructor() {
    this.items = [];
  }

  push(t, hz, text) {
    this.items.push({ t, hz, text });
    let k = 0;
    while (k < this.items.length && t - this.items[k].t > KEEP_S) k++;
    if (k) this.items.splice(0, k);
  }

  clear() {
    this.items = [];
  }

  /** The text of the main reading inside the selection. */
  textIn(s) {
    const text = this.items.filter((h) => h.t >= s.t0 && h.t <= s.t1 && h.hz >= s.fLo && h.hz <= s.fHi).map((h) => h.text).join('');
    return text.split(/\s+/).filter(Boolean).join(' ');
  }
}

/** The number of the selection that is current: a result that comes with another number is late. */
export class Latest {
  constructor() {
    this.n = 0;
  }

  advance() {
    return ++this.n;
  }

  current() {
    return this.n;
  }

  isCurrent(id) {
    return id === this.n && id !== 0;
  }

  cancel() {
    this.n++;
  }
}

/** The time at the place `age` (0 = the newest edge, 1 = the oldest) of a strip that holds `spanS` seconds and ends at `headS`. */
export const timeAt = (headS, age, spanS) => headS - age * spanS;
/** The place of the time `t` on such a strip (the inverse of `timeAt`). */
export const ageFrac = (headS, t, spanS) => (spanS > 0 ? (headS - t) / spanS : 0);

/** Cuts a selection out of a ring of 8 kHz samples (`buf.read`, `buf.head`, `buf.oldest`): `{samples, lead, len}` with a margin of 0.3 s each side, or `{refusal}`. */
export function cutClip(buf, rate, sel) {
  const r = check(sel, buf.oldest / rate, buf.head / rate);
  if (r) return { refusal: r };
  const first = Math.round(sel.t0 * rate);
  const last = Math.min(Math.round(sel.t1 * rate), buf.head);
  const margin = Math.round(MARGIN_S * rate);
  const from = Math.max(buf.oldest, Math.max(0, first - margin));
  const to = Math.min(last + margin, buf.head);
  const out = new Float32Array(Math.max(0, to - from));
  const got = buf.read(from, out);
  const samples = got < out.length ? out.slice(0, got) : out;
  const lead = Math.max(first, from) - from;
  const len = Math.min(Math.max(0, last - Math.max(first, from)), samples.length - lead);
  if (len <= 0) return { refusal: Refusal.NoSamples };
  return { samples, lead, len };
}
