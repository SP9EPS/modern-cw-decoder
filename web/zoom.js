// Zooming and moving the waterfall (FUNC8, SPEC §36): the arithmetic of the view, the same as `View` and `Piece` in crates/cw-engine/src/zoom.rs. A gesture
// needs its answer at once and the WebAssembly runs in the worker, which may be busy decoding, so it is here once more; both sides are held to
// testdata/ui/zoom-vectors.json (tools/web/test-zoom.mjs). The finer spectrum itself is made in the worker by the Rust code only.
// A view is `[lowest Hz, highest Hz]`.
import { spanForTones } from './waterfall.js';

/** The narrowest view, Hz. */
export const MIN_SPAN_HZ = 100;
/** The widest view that is drawn from the finer spectrum, Hz. */
export const FINE_MAX_HZ = 2000;
/** One press of a button or a key makes the view so many times narrower or wider. */
export const ZOOM_STEP = 1.5;
/** One press of a key moves the view by this part of its width. */
export const PAN_PART = 0.2;
/** The width of the view after "zoom in here", Hz. */
export const HERE_HZ = 200;
/** A tone that is tuned to stays this part of the width away from the edges of a zoomed view. */
export const FOLLOW_PART = 0.1;
/** So long after the last movement of the pointer over the picture the view does not go with a station that drifts, s. */
export const REST_S = 1;
/** The step of a click in the picture, Hz: the tone that is heard after it may stand so far from it. */
const CLICK_STEP_HZ = 5;
/** The edges of the picture of the whole band, Hz. */
export const BAND_HZ = [199.21875, 3996.09375];
const TONE_MARGIN_HZ = 30;
/** The three spans of the setting as views. */
export const SPAN_VIEWS = { full: BAND_HZ, wide: [200, 2000], cw: [300, 1200] };

const widthOf = (v) => v[1] - v[0];
const clamp = (x, a, b) => Math.min(b, Math.max(a, x));

/** The view between two frequencies, kept in the band and at least `MIN_SPAN_HZ` wide (about its middle). */
export function viewOf(lo, hi) {
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) return [...BAND_HZ];
  const [b0, b1] = BAND_HZ;
  const w = clamp(hi - lo, MIN_SPAN_HZ, b1 - b0);
  if (w !== hi - lo) lo = (lo + hi - w) / 2;
  if (lo <= b0) return [b0, b0 + w];
  if (lo + w >= b1) return [b1 - w, b1];
  return [lo, lo + w];
}

/** The name of the span of the setting that the view is, or null. */
export function viewName(v) {
  return Object.keys(SPAN_VIEWS).find((n) => Math.abs(SPAN_VIEWS[n][0] - v[0]) < 0.01 && Math.abs(SPAN_VIEWS[n][1] - v[1]) < 0.01) ?? null;
}

/** The view `times` as wide (below 1: closer) with the frequency `hz` at the place where it was, as far as the band allows. */
export function zoomView(v, hz, times) {
  const was = widthOf(v);
  const w = clamp(was * times, MIN_SPAN_HZ, BAND_HZ[1] - BAND_HZ[0]);
  const lo = hz - ((hz - v[0]) / was) * w;
  return viewOf(lo, lo + w);
}

/** The view moved by `hz`; it stops at the edge of the band and keeps its width. */
export const panView = (v, hz) => viewOf(v[0] + hz, v[1] + hz);

/** A view `width` Hz wide with `hz` in the middle, as far as the band allows. */
export const viewAround = (hz, width) => viewOf(hz - width / 2, hz + width / 2);

/** The view after the operator has tuned to `hz`: moved just so far that the tone is a tenth of the width away from the edge. */
export function followTone(v, hz) {
  const m = FOLLOW_PART * widthOf(v);
  if (hz < v[0] + m) return panView(v, hz - m - v[0]);
  if (hz > v[1] - m) return panView(v, hz + m - v[1]);
  return v;
}

/** `followTone` for a tone that went from `from` to `hz`: a step away from the edge moves nothing, however near the edge the tone still is. */
export function followFrom(v, from, hz) {
  const m = FOLLOW_PART * widthOf(v);
  const away = hz < from ? hz >= v[0] + m : hz <= v[1] - m;
  return away && hz >= v[0] && hz <= v[1] ? v : followTone(v, hz);
}

/**
 * `followTone` for a tone that went from `was` to `now` by itself (`View::drift`): the view goes with it when it enters the last tenth of the width. A tone
 * that is there already takes it along only when it leaves the picture, and so does every tone while the tuning of a click (`clicked`, or null) stands there.
 */
export function followDrift(v, was, now, clicked = null) {
  const near = FOLLOW_PART * widthOf(v);
  const fromEdge = (hz) => Math.min(hz - v[0], v[1] - hz) + 1e-6;
  const from = clicked !== null && fromEdge(clicked) < near + CLICK_STEP_HZ ? 0 : near;
  const enters = (d) => fromEdge(was) >= d && fromEdge(now) < d;
  return enters(from) || enters(0) ? followTone(v, now) : v;
}

/**
 * How a zoomed view goes with the station that is heard when that drifts without taking the picture away from under the pointer (`Follower` of the program):
 * it waits while a button or a finger is held on the picture and `REST_S` after the last movement of the pointer over it. A station that leaves the picture
 * during that second is followed at once, one that left it during the hold at its end. Stations are `{channel, hz}` or null, times are in s.
 */
export class Follower {
  constructor() {
    this.station = null; // where the view went with it last: it does not change while the view waits
    this.held = false;
    this.movedS = -Infinity;
  }

  /** What the pointer does on the picture: a button or a finger is `held` there, it `moved` or turned the wheel. */
  pointer(nowS, held, moved) {
    this.held = held;
    if (moved) this.movedS = nowS;
  }

  rests(nowS) {
    const ago = nowS - this.movedS;
    return !(ago >= 0 && ago < REST_S);
  }

  /** The station that is `heard` when the view does not go with it: nothing is `zoomed`, or a step of the tuning moves the view. */
  see(zoomed, nowS, heard) {
    const same = this.station?.channel === heard?.channel;
    if (!(zoomed && same && (this.held || !this.rests(nowS)))) this.station = heard;
  }

  /** The view after the station that is `heard` was looked at; `clicked` as in `followDrift`. */
  go(v, nowS, heard, clicked) {
    if (!this.station || !heard || this.station.channel !== heard.channel) {
      this.station = heard;
      return v;
    }
    const rests = this.rests(nowS);
    if (this.held || (!rests && heard.hz >= v[0] && heard.hz <= v[1])) return v;
    const next = followDrift(v, this.station.hz, heard.hz, clicked);
    if (rests || next !== v) this.station = heard;
    return next;
  }
}

/** The view that is drawn when RTTY listens to `tones` (two, Hz): it holds both with 30 Hz to spare; null (CW) changes nothing. */
export function holdTones(v, tones) {
  if (!tones) return v;
  const name = viewName(v);
  if (name) return SPAN_VIEWS[spanForTones(name, tones)];
  const lo = Math.min(...tones) - TONE_MARGIN_HZ;
  const hi = Math.max(...tones) + TONE_MARGIN_HZ;
  if (hi - lo > widthOf(v)) return viewOf(lo, hi);
  if (lo < v[0]) return panView(v, lo - v[0]);
  if (hi > v[1]) return panView(v, hi - v[1]);
  return v;
}

/** The narrowest view there is, Hz: `MIN_SPAN_HZ`, or as much as the two tones of RTTY need. */
export const narrowestSpan = (tones) => Math.max(MIN_SPAN_HZ, tones ? Math.abs(tones[1] - tones[0]) + 2 * TONE_MARGIN_HZ : 0);

/** Whether the picture of the view is drawn from the finer spectrum. */
export const isFine = (v) => viewName(v) === null && widthOf(v) <= FINE_MAX_HZ;

/** The smallest round step, Hz, that leaves at least `gap` between two ticks of an axis `px` long. */
export const tickStep = (v, px, gap) => [5, 10, 20, 25, 50, 100, 200, 250, 500].find((s) => (s / widthOf(v)) * px >= gap) ?? 1000;

/** The decimals of a frequency in kHz beside ticks `step` Hz apart, so that no two neighbours read the same and equal steps look equal. */
export const khzDecimals = (step) => (step >= 1000 ? 1 : step % 10 === 0 ? 2 : 3);

/** `hz` in kHz with so many decimals, a half always upwards (`khz_fixed`): neighbours a step apart never get the same text. */
export function khzFixed(hz, decimals) {
  const unit = 10 ** (3 - decimals);
  return ((Math.floor(hz / unit + 0.5) * unit) / 1000).toFixed(decimals);
}

/**
 * How many times as wide one event of the wheel with Ctrl makes the view: the notch of a mouse gives a hundred points at once, two fingers a few. More points
 * never zoom less.
 */
export function wheelTimes(points) {
  const p = Math.abs(points);
  return Math.min(2, Math.max(0.5, Math.exp(Math.sign(points) * Math.max(Math.min(0.01 * p, 0.22), 0.0022 * p))));
}

/** The ticks `[Hz, text]` of the axis of a view that is no span of the setting, `px` long, with at least `gap` between two; the last has the unit. */
export function viewTicks(v, px, gap) {
  const step = tickStep(v, px, gap);
  const first = Math.ceil(v[0] / step - 1e-9);
  const last = Math.floor(v[1] / step + 1e-9);
  return Array.from({ length: Math.max(0, last - first + 1) }, (_, i) => [(first + i) * step, `${(first + i) * step}${first + i === last ? ' Hz' : ''}`]);
}

const FFT = 2048;
const PIECE_MAX_HZ = 2960;

/** The piece of the band whose finer spectrum is made for a view: `{thin, first, cols}`, a quarter of the view more on each side. */
export function pieceOf(v) {
  const w = Math.min(widthOf(v), FINE_MAX_HZ);
  const more = Math.min(w / 4, (PIECE_MAX_HZ - w) / 2);
  const lo = Math.max(v[0] - more, BAND_HZ[0]);
  const hi = Math.min(v[0] + w + more, BAND_HZ[1]);
  const thin = hi - lo <= PIECE_MAX_HZ / 4 ? 8 : hi - lo <= PIECE_MAX_HZ / 2 ? 4 : 2;
  const step = pieceStep({ thin });
  const first = Math.floor(lo / step);
  return { thin, first, cols: Math.ceil(hi / step) - first + 1 };
}

/** The width of a column of a piece, Hz. */
export const pieceStep = (p) => 8000 / FFT / p.thin;

/** The edges of the picture of a piece, Hz. */
export function pieceEdges(p) {
  const lo = (p.first - 0.5) * pieceStep(p);
  return [lo, lo + p.cols * pieceStep(p)];
}

/** Whether the picture of the piece can show the view as finely as one made for it. */
export function pieceServes(p, v) {
  const [lo, hi] = pieceEdges(p);
  return lo <= v[0] && hi >= v[1] && p.thin >= pieceOf(v).thin;
}
