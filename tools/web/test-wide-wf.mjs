// T43.3d: the wide-band view of an IQ file in the page, without a browser. The rules of the view (zoom, pan, axes) are those of the
// program, called through the built wasm (`wide_call`); the vectors `testdata/ui/wide-wf-vectors.json` are the ones the program checks too.
// Also: the layout and the pointer arithmetic, the keys, the colours of a grid, and a whole index built by the wasm from a synthetic
// recording made here (a tone).
// usage: node tools/web/test-wide-wf.mjs [web/dist/pkg]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { pickStep, codeUnit, gridRgba, mapRgba, wideScale, widenRow, layout, timeAt, freqAt, timePos, freqPos, keyAct } from '../../web/waterfall-wide.js';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const pkg = path.resolve(process.argv[2] ?? path.join(root, 'web/dist/pkg'));
const glue = await import(pathToFileURL(path.join(pkg, 'cw_web.js')).href);
glue.initSync({ module: fs.readFileSync(path.join(pkg, 'cw_web_bg.wasm')) });

let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failed++;
};
const call = (req) => JSON.parse(glue.wide_call(JSON.stringify(req)));
const close = (a, b, tol) => a.length === b.length && a.every((x, i) => Math.abs(x - b[i]) <= tol);

const V = JSON.parse(fs.readFileSync(path.join(root, 'testdata/ui/wide-wf-vectors.json'), 'utf8'));
const ext = V.extent;
const view = V.view;
const arr = (v) => [v.t0, v.t1, v.f0, v.f1];
const base = { ext, ...view };

check('whole', close(arr(call({ op: 'whole', ext })), [0, ext.duration_s, -ext.fs_hz / 2, ext.fs_hz / 2], V.tolerance_hz));
for (const a of V.anchors) {
  const anchor = Number(/anchor (\.\d+)/.exec(a.name)?.[1] ?? '0');
  const op = a.name.startsWith('zoom_freq') ? 'zoom_freq' : 'zoom_time';
  const r = a.name.includes('out at the end') ? call({ op, ext, t0: 2700, t1: 3600, f0: -1000, f1: 1000, arg: 1e9, anchor: 1 }) : call({ ...base, op, arg: 0.5, anchor });
  check(`anchor ${a.name}`, close(arr(r), a.expect, V.tolerance_hz), JSON.stringify(arr(r)));
}
for (const n of V.nav) {
  const r = call({ ...base, op: 'act', kind: n.kind, arg: n.arg, cursor: n.cursor });
  check(`nav ${n.name}`, close(arr(r), n.expect, V.tolerance_hz), JSON.stringify(arr(r)));
}
for (const f of V.follow) {
  const r = call({ ...base, op: 'following', cursor: f.cursor });
  check(`follow ${f.cursor}`, close(arr(r), f.expect, V.tolerance_hz), JSON.stringify(arr(r)));
}
for (const f of V.freq_ticks) {
  const r = call({ op: 'freq_axis', f0: f.f0, f1: f.f1, center: f.center, step: f.step });
  check(`freq ticks ${f.step}`, close(r.ticks, f.ticks, V.tolerance_hz) && JSON.stringify(r.labels) === JSON.stringify(f.labels), JSON.stringify(r.labels));
}
for (const f of V.time_ticks) {
  const r = call({ op: 'time_axis', t0: f.t0, t1: f.t1, start: f.start, step: f.step });
  check(`time ticks ${f.step}`, close(r.ticks, f.ticks, V.tolerance_hz) && JSON.stringify(r.labels) === JSON.stringify(f.labels), JSON.stringify(r.labels));
}
for (const c of V.clocks) {
  check(`clock ${c.t}`, call({ op: 'clock', t: c.t, start: c.start }) === c.clock && call({ op: 'length', t: c.t }) === c.length);
}
const steps = call({ op: 'freq_steps' });
for (const p of V.pick) {
  const got = pickStep(p.freq ? steps : call({ op: 'constants' }).time_steps, p.span, p.len, () => p.label, p.gap);
  check(`pick ${p.freq ? 'freq' : 'time'} ${p.span}`, got === p.step, `${got} != ${p.step}`);
}
const K = call({ op: 'constants' });
for (const l of V.levels) {
  const { lo, span } = wideScale(l.floor, l.peak, l.range, l.auto, K);
  check(`levels ${l.name} scale`, Math.abs(lo - l.lo) < 1e-6 && Math.abs(span - l.span) < 1e-6, `${lo} ${span}`);
  const units = l.codes.map((c) => codeUnit(l.offset, c, lo, span));
  check(`levels ${l.name} units`, units.every((u, i) => (u === null) === (l.units[i] === null) && (u === null || Math.abs(u - l.units[i]) <= V.tolerance_unit)), JSON.stringify(units));
}

// the constants are the program's
const k = K;
check('the constants of the look', k.lift_db === 5 && Math.abs(k.widen_weight - 0.6) < 1e-6 && k.hatch_min_px === 6 && k.widen_above_hz_per_px === 50);
for (const w of V.widen) check('widen row', JSON.stringify(widenRow(w.row, k.widen_weight)) === JSON.stringify(w.expect), JSON.stringify(widenRow(w.row, k.widen_weight)));
check('constants', k.key_step === 0.1 && k.page_step === 0.9 && k.zoom_step === 1.5 && k.live_max_s === 120 && k.min_span_s === 2);

// layout and pointer: vertical = later on top, low frequency left; horizontal = later to the right, low frequency on top
const v = { t0: 100, t1: 200, f0: -1000, f1: 1000 };
for (const horizontal of [false, true]) {
  const lay = layout(800, 400, horizontal);
  const ok = lay.pic.w > 0 && lay.pic.h > 0 && lay.map.w > 0 && lay.map.h > 0;
  check(`layout ${horizontal ? 'horizontal' : 'vertical'} sizes`, ok && lay.pic.x + lay.pic.w <= 800 && lay.pic.y + lay.pic.h <= 400, JSON.stringify(lay));
  const mid = { x: lay.pic.x + lay.pic.w / 2, y: lay.pic.y + lay.pic.h / 2 };
  check(`pointer middle ${horizontal}`, Math.abs(timeAt(lay, v, mid.x, mid.y) - 150) < 1e-9 && Math.abs(freqAt(lay, v, mid.x, mid.y)) < 1e-9);
  check(`pointer round trip ${horizontal}`, Math.abs(timePos(lay, v, 175) - (horizontal ? lay.pic.x + 0.75 * lay.pic.w : lay.pic.y + 0.25 * lay.pic.h)) < 1e-9 && Math.abs(freqPos(lay, v, -500) - (horizontal ? lay.pic.y + 0.25 * lay.pic.h : lay.pic.x + 0.25 * lay.pic.w)) < 1e-9);
}
const lv = layout(800, 400, false);
check('vertical: later on top', timeAt(lv, v, 400, lv.pic.y) === 200 && timeAt(lv, v, 400, lv.pic.y + lv.pic.h) === 100);
check('vertical: low frequency left', freqAt(lv, v, lv.pic.x, 10) === -1000);
const lh = layout(800, 400, true);
check('horizontal: later right, low frequency on top', timeAt(lh, v, lh.pic.x + lh.pic.w, 50) === 200 && freqAt(lh, v, 300, lh.pic.y) === -1000);

// keys (table 4.3): the arrows follow the screen
const key = (kk, o = {}) => keyAct({ key: kk, shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, ...o }, o.h === true, k);
check('key up (vertical) = later', key('ArrowUp').kind === 'pan_time' && key('ArrowUp').arg > 0);
check('key right (horizontal) = later', keyAct({ key: 'ArrowRight' }, true, k).kind === 'pan_time' && keyAct({ key: 'ArrowRight' }, true, k).arg > 0);
check('key right (vertical) = higher', key('ArrowRight').kind === 'pan_freq' && key('ArrowRight').arg > 0);
check('key down (horizontal) = higher', keyAct({ key: 'ArrowDown' }, true, k).kind === 'pan_freq');
check('keys + = − zoom the time on every layout (Shift does not change that)', key('+').kind === 'zoom_time' && key('+').arg < 1 && key('=').kind === 'zoom_time' && key('+', { shiftKey: true }).kind === 'zoom_time' && key('-', { shiftKey: true }).kind === 'zoom_time' && key('-').arg > 1 && key('_').kind === 'zoom_time');
check('keys ] and [ zoom the band', key(']').kind === 'zoom_freq' && key(']').arg < 1 && key('[').kind === 'zoom_freq' && key('[').arg > 1 && key('}').kind === 'zoom_freq' && key('{').kind === 'zoom_freq');
check('keys 0 Home End', key('0').kind === 'whole' && key('Home').kind === 'start' && key('End').kind === 'to_cursor');
check('Ctrl and Alt keys are not the view\'s', key('ArrowUp', { ctrlKey: true }) === null && key('Home', { altKey: true }) === null && key('a') === null);
check('PageUp is a page', key('PageUp').arg === k.page_step);

// the colours of a grid: code 0 is the ground, the rows have their own scale
const style = { bg: [1, 2, 3], lut: new Uint8Array(256 * 3).map((_, i) => Math.floor(i / 3)) };
const grid = { w: 2, h: 2, codes: new Uint8Array([0, 200, 100, 0]), floor: [-100, -100], peak: [-50, -50] };
const img = gridRgba(grid, -100, 45, false, style, false, false, k);
check('grid: size and opaque pixels', img.width === 2 && img.height === 2 && img.rgba[3] === 255 && img.rgba[7] === 255);
const at = (x, y) => [...img.rgba.slice((y * img.width + x) * 4, (y * img.width + x) * 4 + 3)].join();
// vertical: row 0 (the oldest) is at the bottom: code 0 at (0,0) → bottom-left is the ground
check('grid: gap is the ground, the oldest row at the bottom', at(0, 1) === '1,2,3' && at(1, 0) === '1,2,3' && at(1, 1) !== '1,2,3');
const imgH = gridRgba(grid, -100, 45, false, style, true, false, k);
const thin = gridRgba({ w: 3, h: 1, codes: new Uint8Array([0, 200, 0]), floor: [-100], peak: [-50] }, -100, 45, false, style, false, true, k);
check('a thin track is widened by a pixel (and a gap stays the ground without it)', [...thin.rgba.slice(0, 3)].join() !== '1,2,3' && [...gridRgba({ w: 3, h: 1, codes: new Uint8Array([0, 200, 0]), floor: [-100], peak: [-50] }, -100, 45, false, style, false, false, k).rgba.slice(0, 3)].join() === '1,2,3');
const mp = mapRgba(Float32Array.from([-1, 0.5, 0]), style, false);
check('the map is a strip of time: busy rows lit, a gap the ground', mp.width === 1 && mp.height === 3 && [...mp.rgba.slice(4, 7)].join() !== '1,2,3' && [...mp.rgba.slice(8, 11)].join() === '1,2,3');
// U8 (2026-12-12): the map scale is 0.12 + 0.45 * sqrt(occupancy); the test palette gives the level index as the red value
const mp2 = mapRgba(Float32Array.from([1, 0]), style, false);
check('the map scale stops at 0.57 of the palette and starts at 0.12 (as the program)', mp2.rgba[0] === 31 && mp2.rgba[4] === 145, `${mp2.rgba[0]} ${mp2.rgba[4]}`);
const mp3 = mapRgba(Float32Array.from([0.25]), style, false);
check('a quarter of the cells busy: 0.12 + 0.45 * sqrt(0.25) = 0.345, palette index 88 (as the program)', mp3.rgba[0] === 88, `${mp3.rgba[0]}`);
check('grid horizontal: time runs right, frequency down', imgH.width === 2 && [...imgH.rgba.slice(0, 3)].join() === '1,2,3');

// a whole index built by the wasm from a recording made here: a tone at +10 kHz, 20 s at 96 kHz (float, two channels)
const frames = 96000 * 20;
const wav = Buffer.alloc(44 + frames * 8);
wav.write('RIFF', 0); wav.writeUInt32LE(36 + frames * 8, 4); wav.write('WAVEfmt ', 8); wav.writeUInt32LE(16, 16);
wav.writeUInt16LE(3, 20); wav.writeUInt16LE(2, 22); wav.writeUInt32LE(96000, 24); wav.writeUInt32LE(96000 * 8, 28);
wav.writeUInt16LE(8, 32); wav.writeUInt16LE(32, 34); wav.write('data', 36); wav.writeUInt32LE(frames * 8, 40);
for (let i = 0; i < frames; i++) {
  const ph = (2 * Math.PI * 10000 * i) / 96000;
  wav.writeFloatLE(0.3 * Math.cos(ph), 44 + i * 8);
  wav.writeFloatLE(0.3 * Math.sin(ph), 48 + i * 8);
}
const name = '20261128T120000Z_14025000_linear.wav';
let idx = null;
try {
  idx = new glue.WebWideIndex(new Uint8Array(wav), name, undefined, NaN);
} catch (e) {
  check('index opens', false, String(e));
}
if (idx) {
  let done = false;
  let guard = 0;
  while (!done && guard++ < 10000) done = idx.step(1 << 16);
  check('index is built', done && idx.error() === '' && idx.progress() === 1, idx.error());
  const e = JSON.parse(idx.extent());
  check('extent', Math.abs(e.duration_s - 20) < 1e-6 && e.center_hz === 14025000 && e.complete === true, JSON.stringify(e));
  check('render', idx.render(0, 20, -48000, 48000, 100, 200, 0));
  const w = idx.grid_w();
  const h = idx.grid_h();
  const codes = idx.grid_codes();
  const row = codes.slice(Math.floor(h / 2) * w, Math.floor(h / 2) * w + w);
  let best = 0;
  for (let i = 0; i < w; i++) if (row[i] > row[best]) best = i;
  const hz = -48000 + ((best + 0.5) * 96000) / w;
  check('the tone is in its column', Math.abs(hz - 10000) < 1000, `${hz} Hz`);
  check('rows have levels', idx.grid_floor().length === h && idx.grid_peak().length === h);
  for (const o of V.occupancy) {
    // the same vector as the program: the wasm fn gives it through a grid, so only the shape is checked here
    check('occupancy of the map has a value per row', idx.grid_occupancy().length === h && o.expect.length === o.h);
  }
  check('the extent lists gaps and padding', Array.isArray(e.zones));
  check('a view that is not valid is refused', idx.render(5, 5, 0, 1, 10, 10, 0) === false && idx.grid_w() === 0);
  // a short view gets its detail step by step and then is exact
  idx.render(5, 7, 9000, 11000, 100, 400, 1);
  if (idx.detail_begin(5, 7, 9000, 11000, 100, 400, 1)) {
    let n = 0;
    while (!idx.detail_step(16) && n++ < 100000);
    check('detail comes out exact', idx.grid_exact());
  } else check('no detail is needed only when the stored level is fine enough', idx.grid_exact());
  idx.free();
}
let refused = false;
try {
  new glue.WebWideIndex(new Uint8Array(100), 'x.wav', undefined, NaN);
} catch {
  refused = true;
}
check('bytes that are not an IQ recording are refused with a text', refused);

console.log(failed === 0 ? 'ALL PASS' : `${failed} FAILED`);
process.exit(failed === 0 ? 0 : 1);
