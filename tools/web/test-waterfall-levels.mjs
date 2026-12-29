// T39.3: the automatic level and the palette of the page's waterfall (web/waterfall-levels.js) give the same picture as
// the program (crates/cw-app/src/waterfall.rs, tests `the_palette_runs_from_black...`, `a_quiet_band_stays_dark...`,
// `a_signal_stands_out...`, `manual_mode_keeps...`). No browser or wasm needed.
// usage: node tools/web/test-waterfall-levels.mjs
import {
  paletteRgb, scaleOf, unitOf, rowLevels, LevelHistory, DEFAULT_RANGE_DB, AUTO_MIN_SPAN_DB, ROWS, COLUMN_S, timeTicks, timeStepS,
  SPEED_DEFAULT, SPEED_DEFAULT_V, SPEED_MAX, flashColours, FLASH_V_TOP,
} from '../../web/waterfall-levels.js';

const COLS = 486;
let failed = 0;
const check = (name, ok, detail = '') => {
  if (ok) console.log(`PASS ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name} ${detail}`);
  }
};
const near = (a, b, tol = 1e-3) => Math.abs(a - b) < tol;

// the palette: the dark end of the default look (classic, T39.27) at 0, not white at 1, smooth, clamped
check('the palette starts at the dark end of classic', JSON.stringify(paletteRgb(0)) === '[2,3,15]');
check('the top of the palette is amber, never white', JSON.stringify(paletteRgb(1)) === '[255,179,71]');
check('the palette clamps and treats NaN as 0', JSON.stringify(paletteRgb(7)) === JSON.stringify(paletteRgb(1)) && JSON.stringify(paletteRgb(NaN)) === JSON.stringify(paletteRgb(0)));
{
  const a = paletteRgb(0.5);
  const b = paletteRgb(0.505);
  const d = a.reduce((s, x, i) => s + Math.abs(x - b[i]), 0);
  check('the palette is smooth (a small step is a small change)', d < 12, `${a} ${b}`);
}

// the scale: manual is the engine's picture, auto follows floor and peak
{
  const m = scaleOf(-60, -20, 45, false);
  check('manual scale: 5 dB under the floor, the setting is the span', near(m.lo, -65) && near(m.span, 45), JSON.stringify(m));
  const a = scaleOf(-60, -20, DEFAULT_RANGE_DB, true);
  check('auto scale: from 3 dB under the floor to 3 dB over the peak', near(a.lo, -63) && near(a.span, 46), JSON.stringify(a));
  check('auto: a quiet band is at least 24 dB wide', near(scaleOf(-60, -59, 45, true).span, AUTO_MIN_SPAN_DB));
  check('auto: the contrast is an offset (25 dB: 20 dB less span)', near(scaleOf(-60, -20, 25, true).span, 26));
  check('auto: the span is not below 12 dB', near(scaleOf(-60, -59, 25, true).span, 12));
}

// the levels of a row
{
  const flat = new Float32Array(COLS).fill(-60);
  const { floor, peak } = rowLevels(flat);
  check('a flat row: floor and peak are its level', near(floor, -60) && near(peak, -60));
  const bumped = Float32Array.from(flat);
  bumped[100] = -30;
  check('one loud bin is not the peak of the row', near(rowLevels(bumped).peak, -60));
  check('unitOf clamps to 0..1', unitOf(-100, -60, 20) === 0 && unitOf(100, -60, 20) === 1 && unitOf(NaN, 0, 1) === 0);
}

// the history: auto keeps a flat band dark, a signal is coloured and not white, the history is redrawn on change
const pixel = (img, row, col) => {
  const i = (row * COLS + col) * 4;
  return [img[i], img[i + 1], img[i + 2]];
};
{
  const h = new LevelHistory(COLS);
  for (let k = 0; k < 40; k++) h.push(new Float32Array(COLS).fill(-90));
  const img = h.render(DEFAULT_RANGE_DB, true);
  const dark = [0, 150, 300].every((c) => pixel(img, 0, c).every((x) => x < 80));
  check('a quiet band (-90 dB) stays dark in auto', dark);
}
{
  const h = new LevelHistory(COLS);
  for (let k = 0; k < 40; k++) h.push(new Float32Array(COLS).fill(-60));
  const loud = new Float32Array(COLS).fill(-60);
  loud[128 - 26] = -25;
  h.push(loud);
  const img = h.render(DEFAULT_RANGE_DB, true);
  const hot = pixel(img, 0, 128 - 26);
  check('a signal stands out: orange, not white', hot[0] > 200 && hot[2] < 100 && JSON.stringify(hot) !== '[255,255,255]', JSON.stringify(hot));
  check('the noise next to it is dark', pixel(img, 0, 10).every((x) => x < 80));
}
{
  const h = new LevelHistory(COLS);
  for (let k = 0; k < 40; k++) h.push(new Float32Array(COLS).fill(-60));
  const img = h.render(45, false);
  const want = paletteRgb(5 / 45);
  check('manual mode: the noise sits at 5 dB of 45 dB (the engine darkness)', JSON.stringify(pixel(img, 0, 3)) === JSON.stringify(want), `${pixel(img, 0, 3)} ${want}`);
  const auto = h.render(45, true);
  check('the same rows drawn in auto are another picture', auto.some((x, i) => x !== img[i]));
  // T44.41: the silence of a receiver that was away; the noise after it is as dark as before
  for (let k = 0; k < 40; k++) h.push(new Float32Array(COLS).fill(-120), 4);
  h.push(new Float32Array(COLS).fill(-60), 4);
  for (const mode of [false, true]) {
    const after = pixel(h.render(45, mode), 0, 3);
    check(`silence does not move the scale (${mode ? 'auto' : 'manual'})`, JSON.stringify(after) === JSON.stringify(pixel(mode ? auto : img, 0, 3)), `${after}`);
  }
}
{
  const h = new LevelHistory(COLS);
  const img = h.render(45, true);
  check('rows not yet written are black', img.every((x, i) => i % 4 === 3 ? x === 255 : x === 0));
  const bright = new Float32Array(COLS).fill(-20);
  h.push(new Float32Array(COLS).fill(-60));
  h.push(bright);
  const top = h.render(DEFAULT_RANGE_DB, false);
  check('the newest row is the top row (the bright one), the older one is below it', pixel(top, 0, 3)[0] > pixel(top, 1, 3)[0] + 100 || pixel(top, 0, 3)[1] > pixel(top, 1, 3)[1] + 100, `${pixel(top, 0, 3)} ${pixel(top, 1, 3)}`);
  check('a row of another length is ignored', (() => { h.push(new Float32Array(10)); return h.rows === 2; })());
  check('the picture has ROWS rows', top.length === COLS * ROWS * 4);
}

// the horizontal view (T39.2): the same picture turned, the newest row at the right edge
{
  const h = new LevelHistory(COLS);
  for (let k = 0; k < 5; k++) {
    const row = new Float32Array(COLS).fill(-60 + k);
    if (k === 4) row[100] = -20;
    h.push(row);
  }
  const v = h.render(DEFAULT_RANGE_DB, true);
  const t = h.renderHorizontal(DEFAULT_RANGE_DB, true);
  let same = true;
  for (const c of [0, 50, 100, COLS - 1]) {
    for (let age = 0; age < 5; age++) {
      const a = pixel(v, age, c);
      const i = (c * ROWS + (ROWS - 1 - age)) * 4;
      if (a[0] !== t[i] || a[1] !== t[i + 1] || a[2] !== t[i + 2]) same = false;
    }
  }
  check('the horizontal picture is the vertical one turned (newest at the right)', same);
  check('the horizontal picture has COLS rows and ROWS columns', t.length === COLS * ROWS * 4);
}

// T39.16: the time scale of the horizontal view: a tick every 2 s back from the newest column (the history is about 8.2 s), as the program
check('the time scale ticks at 2, 4, 6 and 8 s back', JSON.stringify(timeTicks(ROWS, COLUMN_S, 2).map((t) => t.secs)) === '[2,4,6,8]');
check('a tick sits at its seconds over the history', timeTicks(ROWS, COLUMN_S, 2).every((t) => near(t.frac, t.secs / (ROWS * COLUMN_S), 1e-9)));
check('a step past the history gives no tick, and a zero step none', timeTicks(ROWS, COLUMN_S, 10).length === 0 && timeTicks(ROWS, COLUMN_S, 0).length === 0);

// T39.41: an empty horizontal history is the look's ground, not black (the program's empty history takes the look's colour too)
{
  const { LevelHistory: H } = await import('../../web/waterfall-levels.js');
  const { styleOf } = await import('../../web/waterfall-looks.js');
  const paper = styleOf('paper', 0);
  const rgba = new H(8).renderHorizontal(45, true, paper);
  const [r, g, b] = paper.bg;
  check('T39.41: the empty horizontal history takes the ground of the look (paper, not black)',
    rgba[0] === r && rgba[1] === g && rgba[2] === b && rgba[3] === 255 && (r > 0 || g > 0 || b > 0), `${rgba[0]},${rgba[1]},${rgba[2]} vs ${r},${g},${b}`);
  check('T39.41: the classic look keeps its own ground (black)', (() => {
    const c = styleOf('classic', 0);
    return new H(8).renderHorizontal(45, true, c)[0] === c.bg[0];
  })());
}

// T38.16: the speed of the horizontal picture merges the decoder rows of a column (as `speed_group` of the program)
{
  const { speedGroup, columnSeconds, levelAlpha, LEVEL_ALPHA: A } = await import('../../web/waterfall-levels.js');
  const g = (n, r) => speedGroup(n, r);
  check('T38.16: at 4 columns a second a column is 8 decoder rows (0..7 share a column, 8..15 the next)',
    g(0, 4) === 0 && g(7, 4) === 0 && g(8, 4) === 1 && g(23, 4) === 2 && g(24, 4) === 3, JSON.stringify([g(7, 4), g(8, 4), g(24, 4)]));
  check('T38.16: 1000 decoder rows make 128 columns at 4 a second and 256 at 8 (as the program)',
    g(1000, 4) - g(0, 4) === 128 && g(1000, 8) - g(0, 8) === 256);
  check('T39.64: every speed of the range makes that many columns a second (100 s of decoder rows)',
    [1, 4, 8, 12, 16, 24, 31].every((m) => Math.abs(g(3125, m) - g(0, m) - 100 * m) <= 1) && SPEED_MAX === 31, `${SPEED_MAX}`);
  check('T38.16: the time of a column follows the speed; 0 is the decoder row (COLUMN_S)',
    Math.abs(columnSeconds(4) - 0.25) < 1e-12 && Math.abs(columnSeconds(0) - 256 / 8000) < 1e-12);
  check('T38.16: the level smoothing of a merged column is the constant of one row, applied per row',
    levelAlpha(1) === A && Math.abs(levelAlpha(4) - (1 - (1 - A) ** 4)) < 1e-12);
  // the level follows a step in the same seconds at any speed: four rows at once move it as four rows one by one
  const h = new LevelHistory(4);
  h.push(new Float32Array([-60, -60, -60, -60]));
  const before = h.floor;
  h.push(new Float32Array([-20, -20, -20, -20]), 4);
  const oneByOne = before + (1 - (1 - A) ** 4) * (-20 - before);
  check('T38.16: a column of four rows moves the floor as four rows do', Math.abs(h.floor - oneByOne) < 1e-9, `${h.floor} vs ${oneByOne}`);
}

// T38.16: the column being made counts as the newest one for the edge flash (as `level_at` of the program)
{
  const h = new LevelHistory(4);
  h.push(new Float32Array([-80, -80, -80, -80]));
  const loud = new Float32Array([-80, -40, -80, -80]);
  check('T38.16: a loud bin of the column being made is a full edge level on the scale of the newest row',
    h.levelOfRow(loud, 1, DEFAULT_RANGE_DB, true) > 0.9 && h.levelOfRow(loud, 0, DEFAULT_RANGE_DB, true) < 0.2,
    `${h.levelOfRow(loud, 1, DEFAULT_RANGE_DB, true)} ${h.levelOfRow(loud, 0, DEFAULT_RANGE_DB, true)}`);
}

// UX38-2, D-1: the edge flash reads the newest decoder row, whatever the speed of the picture
{
  const h = new LevelHistory(4);
  check('D-1: no row yet, no level', h.levelNow(1, DEFAULT_RANGE_DB, true) === 0);
  h.setNow(new Float32Array([-80, -40, -80, -80]));
  h.push(new Float32Array([-80, -80, -80, -80]), 8); // a column of 8 rows that is still being made or was just written
  check('D-1: the level of the newest row is a full level for the loud bin', h.levelNow(1, DEFAULT_RANGE_DB, true) > 0.9, `${h.levelNow(1, DEFAULT_RANGE_DB, true)}`);
  h.setNow(new Float32Array([-80, -80, -80, -80]));
  check('D-1: a quiet newest row puts the flash out at once', h.levelNow(1, DEFAULT_RANGE_DB, true) < 0.2, `${h.levelNow(1, DEFAULT_RANGE_DB, true)}`);
  check('D-1: outside the row: 0', h.levelNow(9, DEFAULT_RANGE_DB, true) === 0);
  h.setNow(new Float32Array([1, 2]));
  check('D-1: a row of another length is ignored', h.levelNow(1, DEFAULT_RANGE_DB, true) < 0.2);
}

// UX38-3: the step of the time scale: the finest that keeps the labels 16 px apart (the same rule as the program)
{
  const label = (secs, w = 7) => `-${secs} s`.length * w;
  for (const speed of [1, 4, 8]) {
    for (const width of [1000, 300]) {
      const colS = 1 / speed;
      const step = timeStepS(ROWS, colS, width, (s) => label(s), 16);
      const total = ROWS * colS;
      const ticks = timeTicks(ROWS, colS, step);
      const longest = ticks.length ? label(ticks[ticks.length - 1].secs) : 0;
      const spacing = (step / total) * width;
      check(`UX38-3: ${speed} rows/s at ${width} px: the labels do not overlap`, step === 60 || spacing >= longest + 16, `${step} ${spacing} ${longest}`);
    }
  }
  check('UX38-3: 4 rows/s on 1000 px: 5 s (the labels of 2 s would overlap)', timeStepS(ROWS, 0.25, 1000, (s) => label(s), 16) === 5);
}

// CR38-1: the flash on the light look (paper) is dark with a light outline; on the dark looks the label colour with the backing
check('CR38-1: the flash on the light look is dark ink with a light outline', JSON.stringify(flashColours(true, '#ffffff', [2, 3, 15])) === JSON.stringify({ fill: '#12234a', outline: 'rgba(255,255,255,0.878)' }));
check('CR38-1: the flash on a dark look is the label colour with the backing as its outline', JSON.stringify(flashColours(false, '#ffffff', [2, 3, 15])) === JSON.stringify({ fill: '#ffffff', outline: 'rgb(2,3,15)' }));
// CR38-6: a clear forgets the newest row, so no flash stays lit
{
  const h = new LevelHistory(COLS);
  const quiet = new Float32Array(COLS).fill(-120);
  const loud = new Float32Array(COLS).fill(-120);
  loud[1] = -10;
  h.setNow(loud);
  check('CR38-6: a loud newest row lights the flash before a clear', h.levelNow(1, DEFAULT_RANGE_DB, true) > 0.9);
  h.clearNow();
  check('CR38-6: after a clear the flash is out', h.levelNow(1, DEFAULT_RANGE_DB, true) === 0);
  h.setNow(quiet);
  check('CR38-6: a new row after the clear is read again', h.levelNow(1, DEFAULT_RANGE_DB, true) < 0.2);
}
// UX38b-2: the vertical flash does not cover the label of its tone: it is on the newest rows, the labels are at the axis (FUNC6.4; test-wf-lines.mjs draws both)
check('UX38b-2: the vertical flash is on the newest rows', FLASH_V_TOP === 2, `${FLASH_V_TOP}`);
check('D-4: the default speeds are 8 (horizontal, FUNC6.3) and 16 (vertical, T39.66)', SPEED_DEFAULT === 8 && SPEED_DEFAULT_V === 16);

console.log(failed === 0 ? 'ALL PASS (waterfall-levels)' : `${failed} FAILED (waterfall-levels)`);
process.exit(failed === 0 ? 0 : 1);
