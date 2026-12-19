// The dots-and-dashes bar of the Learn area (M49, T49.6): the key-down stretches the decoder's key mask reports (`WebSession.take_keyruns`, stream
// time), cut to a window that ends at the moment of the sound the learner hears and drawn as bars of their real length. The arithmetic is that
// of `cw_lang::keybar` (the program). The bar is a pattern, not text: it names no letter.

/** The key mask reports a stretch this long after it ended, seconds (`cw_lang::keybar::KEY_BAR_LAG_S`). */
export const KEY_BAR_LAG_S = 0.4;
/** The seconds the bar shows. */
export const WIDTH_S = 6;
const KEEP_S = 330;
const MAX_RUNS = 4000;

/** The stretches of the channels. */
export class KeyRuns {
  constructor() {
    this.chans = new Map();
  }

  /** Adds `[[channel, start, end], ...]` (the page's JSON of `take_keyruns`). */
  add(list) {
    for (const [ch, a, b] of list) {
      if (!(Number.isFinite(a) && Number.isFinite(b) && b > a)) continue;
      let q = this.chans.get(ch);
      if (!q) this.chans.set(ch, (q = []));
      q.push([a, b]);
      while (q.length > MAX_RUNS || (q.length > 0 && q[0][1] < b - KEEP_S)) q.shift();
    }
  }

  clear() {
    this.chans.clear();
  }

  /** The end of the newest stretch of the channel, or -Infinity. */
  latestEnd(ch) {
    const q = this.chans.get(ch);
    return q && q.length ? q[q.length - 1][1] : -Infinity;
  }

  /** The silence around stream time `t` of the channel, `{from, to}` (`to` null while open), or null inside a stretch or without a stretch before `t` (`cw_lang::keybar::KeyBar::gap_at`). */
  gapAt(ch, t) {
    const q = this.chans.get(ch);
    if (!q) return null;
    let lo = 0;
    let hi = q.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (q[mid][0] <= t) lo = mid + 1;
      else hi = mid;
    }
    if (lo === 0 || q[lo - 1][1] > t) return null;
    return { from: q[lo - 1][1], to: lo < q.length ? q[lo][0] : null };
  }

  /** Where the bar ends: the heard moment of a replay or a pause, else the live stream time less the lag (not before the newest stretch). */
  rightEdge(ch, heard, now) {
    return heard !== null && heard !== undefined ? heard : Math.max(now - KEY_BAR_LAG_S, this.latestEnd(ch));
  }

  /** The stretches inside `[right - width, right]`, cut to it, `[from, to]` in seconds from its left edge. */
  window(ch, right, width = WIDTH_S) {
    const q = this.chans.get(ch);
    if (!q) return [];
    const left = right - width;
    const out = [];
    for (const [s, e] of q) {
      if (e > left && s < right) out.push([Math.max(s, left) - left, Math.min(e, right) - left]);
    }
    return out;
  }
}

/** Draws the bar on a canvas (`runs` from `KeyRuns.window`); the colours come from the page's variables. */
export function drawBar(canvas, runs, width = WIDTH_S) {
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  const css = getComputedStyle(canvas);
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  const dpr = window.devicePixelRatio || 1;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = css.color || '#ddd';
  const perS = w / width;
  for (const [from, to] of runs) {
    const x0 = from * perS;
    const x1 = Math.max(to * perS, x0 + 3);
    ctx.fillRect(x0, 4, Math.min(x1, w) - x0, h - 8);
  }
}
