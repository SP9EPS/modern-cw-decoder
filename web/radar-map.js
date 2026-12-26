// The map of the Radar card (M66, T66.3): the range, the position and the stacking of the pins. The twin of `cw_lang::radar_map` (crates/cw-lang/src/radar_map.rs):
// the same constants and the same rules, so the program and the page draw the same map; tools/web/test-radar.mjs checks the vectors of its tests.

export const RANGE_STEP_HZ = 100;
export const RANGE_MIN_HZ = 600;
export const RANGE_DEFAULT = [400, 1600];
export const PIN_STEP_PX = 28;
export const PIN_WIDTH_PX = 30;

/** The range of the map, Hz: fitted to the stations (rounded out to 100 Hz, at least 600 Hz wide); with none, the window of the waterfall or the default. */
export function mapRange(freqs, windowHz) {
  const f = (freqs || []).filter((x) => Number.isFinite(x));
  if (f.length === 0) return windowHz && windowHz[1] > windowHz[0] ? [windowHz[0], windowHz[1]] : [...RANGE_DEFAULT];
  let lo = Math.floor(Math.min(...f) / RANGE_STEP_HZ) * RANGE_STEP_HZ;
  let hi = Math.ceil(Math.max(...f) / RANGE_STEP_HZ) * RANGE_STEP_HZ;
  if (hi - lo < RANGE_MIN_HZ) {
    const mid = (lo + hi) / 2;
    lo = Math.floor((mid - RANGE_MIN_HZ / 2) / RANGE_STEP_HZ) * RANGE_STEP_HZ;
    hi = lo + RANGE_MIN_HZ;
    if (f.some((x) => x > hi)) hi += RANGE_STEP_HZ;
  }
  if (lo < 0) { hi -= lo; lo = 0; }
  return [lo, hi];
}

/** The position of a frequency on the strip, 0 to 1 (clamped). */
export function pinX(freq, range) {
  const span = range[1] - range[0];
  return span <= 0 ? 0.5 : Math.min(1, Math.max(0, (freq - range[0]) / span));
}

/** The level of each pin (0 is the lowest): the lowest level where it does not touch a pin placed before it, in the given order. */
export function pinLevels(xs, widthPx) {
  const placed = [];
  return xs.map((x) => {
    const px = x * widthPx;
    let level = placed.findIndex((l) => l.every((p) => Math.abs(p - px) >= PIN_WIDTH_PX));
    if (level < 0) { level = placed.length; placed.push([]); }
    placed[level].push(px);
    return level;
  });
}

/** The height of the strip for the levels, px. */
export function stripHeight(levels) {
  return ((levels.length ? Math.max(...levels) : 0) + 1) * PIN_STEP_PX;
}

/** The step of the ticks of the axis: the smallest of 100, 200, 500, 1000 Hz that keeps the ticks at least 56 px apart. */
export function tickStep(range, widthPx) {
  const span = Math.max(1, range[1] - range[0]);
  return [100, 200, 500, 1000].find((s) => (s / span) * widthPx >= 56) ?? 1000;
}

/** The station the details card shows: the focus while that station is a row, else the queue's choice, else none. */
export function detailStation(rows, queue, focus) {
  const has = (c) => c !== null && c !== undefined && (rows || []).some((r) => r.channel === c);
  if (has(focus)) return focus;
  return has(queue?.selected) ? queue.selected : null;
}
