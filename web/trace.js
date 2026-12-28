// The trace of speed and strength under the rows of the Learn area (M49, T49.15; the program's `learn_ui::trace_strip`). The data come from the
// session (`WebSession.take_trace`, `cw_lang::trace`): `{channel, t0, t1, points: [[t, wpm, snr_db], ...]}` in stream time, each point the median
// of three readings. A click gives the stream time of the point; the page then plays from exactly there (`seek` of the monitor).

/** The height of the legend over the plot, CSS px: the lines stay under it (T67.38p). */
export const LEGEND_H = 14;

/** The stream time of a click at `x` (0 = the left edge, 1 = the right edge; values outside are clamped). */
export function timeAt(trace, x) {
  const f = Number.isFinite(x) ? Math.min(1, Math.max(0, x)) : 1;
  return trace.t0 + f * (trace.t1 - trace.t0);
}

/** The range of column `k` (1 = speed, 2 = strength) of the points, at least `minSpan` wide around its middle; null without a value. */
export function rangeOf(trace, k, minSpan) {
  let lo = Infinity;
  let hi = -Infinity;
  for (const p of trace.points) {
    const v = p[k];
    if (v === null || v === undefined) continue;
    lo = Math.min(lo, v);
    hi = Math.max(hi, v);
  }
  if (!Number.isFinite(lo)) return null;
  if (hi - lo < minSpan) {
    const mid = 0.5 * (lo + hi);
    lo = mid - 0.5 * minSpan;
    hi = mid + 0.5 * minSpan;
  }
  return [lo, hi];
}

/** The point nearest to stream time `t`. */
export function nearest(trace, t) {
  let best = null;
  for (const p of trace.points) if (best === null || Math.abs(p[0] - t) < Math.abs(best[0] - t)) best = p;
  return best;
}

/** The ticks of the time axis, seconds before the right edge, newest first (`cw_lang::trace::axis_ticks`: a round step, at most six, not the edge itself). */
export function axisTicks(spanS) {
  if (!Number.isFinite(spanS) || spanS < 5) return [];
  const step = [5, 10, 20, 30, 60].find((st) => spanS / st <= 6) ?? 60;
  const out = [];
  for (let k = 1; k * step < spanS - step * 0.25; k++) out.push(k * step);
  return out;
}

export class TraceView {
  /** `canvas` is drawn on; `t` translates; `onSeek(streamTime)` is called by a click. */
  constructor(canvas, t, onSeek) {
    this.canvas = canvas;
    this.t = t;
    this.onSeek = onSeek;
    this.data = null;
    canvas.addEventListener('click', (e) => {
      if (!this.data) return;
      const r = canvas.getBoundingClientRect();
      this.onSeek(timeAt(this.data, (e.clientX - r.left) / Math.max(1, r.width)));
    });
    canvas.addEventListener('mousemove', (e) => {
      if (!this.data) return;
      const r = canvas.getBoundingClientRect();
      const tm = timeAt(this.data, (e.clientX - r.left) / Math.max(1, r.width));
      const p = nearest(this.data, tm);
      const v = (x) => (x === null || x === undefined ? '--' : String(Math.round(x)));
      canvas.title = p ? this.t('learn_trace_hover', String(Math.round(p[0] - this.data.t1)), v(p[1]), v(p[2])) : '';
    });
  }

  /** The newest trace or null to take it away. */
  setData(data) {
    this.data = data;
    this.canvas.hidden = !data;
    this.render();
  }

  /** The legend in words (also the label of the picture for a screen reader). */
  legend() {
    const d = this.data;
    if (!d) return '';
    const w = rangeOf(d, 1, 6);
    const s = rangeOf(d, 2, 6);
    if (!w || !s) return '';
    const r = (x) => String(Math.round(x));
    return this.t('learn_trace_legend', r(w[0]), r(w[1]), r(s[0]), r(s[1]));
  }

  /** Draws the speed (thick line) and the strength (thin line) and the legend. */
  render() {
    const canvas = this.canvas;
    const ctx = canvas.getContext('2d');
    if (!ctx || !this.data) return;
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
    const d = this.data;
    const span = Math.max(1e-6, d.t1 - d.t0);
    const line = (k, minSpan, color, width) => {
      const rg = rangeOf(d, k, minSpan);
      if (!rg) return;
      ctx.strokeStyle = color;
      ctx.lineWidth = width;
      ctx.beginPath();
      let pen = false;
      for (const p of d.points) {
        if (p[k] === null || p[k] === undefined) {
          pen = false;
          continue;
        }
        const x = ((p[0] - d.t0) / span) * w;
        const y = h - 4 - ((p[k] - rg[0]) / (rg[1] - rg[0])) * (h - 4 - LEGEND_H - width / 2);
        if (pen) ctx.lineTo(x, y);
        else ctx.moveTo(x, y);
        pen = true;
      }
      ctx.stroke();
    };
    line(2, 6, css.getPropertyValue('--text-faint').trim() || '#8493a1', 1);
    line(1, 6, css.color || '#ddd', 2);
    // the time axis (M66, T66.8b): a tick and its distance from now ("-20 s") along the lower edge; a click still replays from the place
    ctx.fillStyle = css.getPropertyValue('--text-dim').trim() || '#b4c0cc';
    ctx.font = '11px system-ui, sans-serif';
    ctx.textBaseline = 'bottom';
    ctx.textAlign = 'right';
    for (const back of axisTicks(span)) {
      const x = w - (back / span) * w;
      ctx.fillRect(Math.round(x), h - 8, 1, 7);
      ctx.fillText(`\u2212${Math.round(back)} s`, x - 3, h - 2);
    }
    ctx.textAlign = 'left';
    const legend = this.legend();
    ctx.fillStyle = css.getPropertyValue('--text-faint').trim() || '#8493a1';
    ctx.font = '10px system-ui, sans-serif';
    ctx.textBaseline = 'top';
    ctx.fillText(legend, 4, 2);
    canvas.setAttribute('aria-label', `${this.t('learn_trace')}: ${legend}`);
  }
}
