// FUNC8.2: the arithmetic of the zoomed waterfall on the page (web/zoom.js) is that of the program (crates/cw-engine/src/zoom.rs): both read
// testdata/ui/zoom-vectors.json, which the test of the program writes. P5: a click tunes where it tuned before, in every view.
// usage: node tools/web/test-zoom.mjs (no build and no browser needed)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import * as Z from '../../web/zoom.js';
import { resolveClick } from '../../web/waterfall-levels.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const V = JSON.parse(fs.readFileSync(path.join(root, 'testdata/ui/zoom-vectors.json'), 'utf8'));
let failed = 0;
const check = (name, ok, more = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok || !more ? '' : `: ${more}`}`);
};
const near = (a, b) => a.length === b.length && a.every((x, i) => Math.abs(x - b[i]) < 1e-6);
const all = (name, wrong) => check(name, V.cases.length >= 40 && V.cases.every((c) => !wrong(c)), JSON.stringify(V.cases.find(wrong)));

const N = V.numbers;
check('the constants are those of the program', near([Z.MIN_SPAN_HZ, Z.FINE_MAX_HZ, Z.ZOOM_STEP, Z.PAN_PART, Z.HERE_HZ, Z.FOLLOW_PART, Z.REST_S, ...Z.BAND_HZ], [N.min, N.fine_max, N.step, N.pan, N.here, N.follow, N.rest_s, ...N.band]));
all('names of the three spans, and which views are finer', (c) => Z.viewName(c.view) !== c.name || Z.isFine(c.view) !== c.fine);
all('zoom about a frequency', (c) => !near(Z.zoomView(c.view, c.at, c.times), c.zoom));
all('move', (c) => !near(Z.panView(c.view, c.by), c.pan));
all('a tone that drifts', (c) => !near(Z.followDrift(c.view, c.from, c.near), c.drift) || !near(Z.followDrift(c.view, c.from, c.near, c.near), c.clicked));
check('a view that goes with a station waits for the pointer', V.follower.length === 12 && V.follower.every((steps) => {
  const f = new Z.Follower();
  let view = [600, 800];
  return steps.length === 80 && steps.every(([t, held, moved, set, channel, hz, clicked, after]) => {
    f.pointer(t, held, moved);
    view = f.go(set ?? view, t, channel === null ? null : { channel, hz }, clicked);
    return near(view, after);
  });
}));
all('follow the tone', (c) => !near(Z.followFrom(c.view, c.from, c.near), c.follow_from) || !near(Z.followTone(c.view, c.tone), c.follow) || !near(Z.viewAround(c.tone, c.view[1] - c.view[0]), c.around));
all('RTTY keeps both tones in sight', (c) => !near(Z.holdTones(c.view, c.tones), c.holding) || Z.holdTones(c.view, null) !== c.view || Math.abs(Z.narrowestSpan(c.tones) - c.narrowest) > 1e-6 || Z.narrowestSpan(null) !== N.min);
all('the piece of the finer spectrum', (c) => {
  const p = Z.pieceOf(c.view);
  return !near([p.thin, p.first, p.cols], c.piece) || Z.pieceServes(p, c.next) !== c.serves;
});
const sameTicks = (a, b) => a.length === b.length && a.every(([hz, text], i) => Math.abs(hz - b[i][0]) < 1e-6 && text === b[i][1]);
all('ticks of the axis', (c) => c.name === null && !(sameTicks(Z.viewTicks(c.view, 1280, 58), c.ticks) && sameTicks(Z.viewTicks(c.view, 200, 18), c.ticks_h)));
check('the wheel zooms as much as in the program', V.wheel.length === 101 && V.wheel.every(([p, times]) => Math.abs(Z.wheelTimes(-p) - times) < 1e-9));
check('and more of it never zooms less', Array.from({ length: 400 }, (_, p) => Z.wheelTimes(p + 1) >= Z.wheelTimes(p) && Z.wheelTimes(-p - 1) <= Z.wheelTimes(-p)).every(Boolean));
check('kHz beside the ticks', V.khz.length === 30 && V.khz.every(([step, hz, d, text]) => Z.khzDecimals(step) === d && Z.khzFixed(hz, d) === text), JSON.stringify(V.khz));
check('a view of no numbers is the whole band', near(Z.viewOf(NaN, 5), Z.BAND_HZ));
for (const { view, tunes } of V.clicks) {
  const wrong = tunes.filter((to, i) => {
    const hz = view[0] + ((i + 0.5) / tunes.length) * (view[1] - view[0]);
    const five = Math.round(hz / 5) * 5;
    const mine = five < 200 || five > 3500 ? null : resolveClick(hz, V.tracks, V.capture_hz).hz;
    return mine !== to;
  });
  check(`P5: ${tunes.length} clicks between ${view.map(Math.round).join(' and ')} Hz tune where they always did`, tunes.length === 1000 && wrong.length === 0, `${wrong.length} wrong`);
}
if (failed) {
  console.error(`${failed} check(s) failed`);
  process.exit(1);
}
