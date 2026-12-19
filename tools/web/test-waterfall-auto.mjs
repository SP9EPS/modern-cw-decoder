// T39.65: the Auto scale of the waterfall for audio from a narrow filter (a KiwiSDR in CW mode: noise only between 270 and
// 660 Hz). The floor is that of the active part of the band, not the median of the whole band, so the noise inside the filter is
// dark and the keyed tone is bright. The program's test (`waterfall::tests`) reads the same vectors, `testdata/ui/waterfall-auto-vectors.json`.
// The rows are made by the generator below (the same in the program's test): the noise of a bin is exponential power from an integer
// hash, a tone at column 35 (480 Hz) is keyed 8 rows on and 8 rows off.
// usage: node tools/web/test-waterfall-auto.mjs                (checks)
//        node tools/web/test-waterfall-auto.mjs --write        (writes the expected values of the vectors from this implementation)
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { LevelHistory, rowLevels, scaleOf, unitOf, DEFAULT_RANGE_DB } from '../../web/waterfall-levels.js';

const COLS = 486;
const file = fileURLToPath(new URL('../../testdata/ui/waterfall-auto-vectors.json', import.meta.url));
let failed = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failed++;
};

/** The integer hash of the generator (also in the program's test). */
function mix32(x) {
  x = (x ^ (x >>> 16)) >>> 0;
  x = Math.imul(x, 0x7feb352d) >>> 0;
  x = (x ^ (x >>> 15)) >>> 0;
  x = Math.imul(x, 0x846ca68b) >>> 0;
  return (x ^ (x >>> 16)) >>> 0;
}

/** One row of dB values: noise at `noiseDb` inside the filter (columns `lo..=hi`, all when `filter` is null) and `deadDb` outside, the tone keyed. */
export function makeRow(row, sc) {
  const out = new Float32Array(COLS);
  for (let c = 0; c < COLS; c++) {
    const u = ((mix32(row * COLS + c + 1) >>> 8) + 0.5) / 16777216;
    const inside = !sc.filter || (c >= sc.filter[0] && c <= sc.filter[1]);
    out[c] = (inside ? sc.noiseDb : sc.deadDb) + 10 * Math.log10(-Math.log(u));
  }
  if (Math.floor(row / 8) % 2 === 0) {
    out[35] = sc.toneDb;
    out[34] = sc.toneDb - 12;
    out[36] = sc.toneDb - 12;
  }
  return out;
}

/** Runs a scenario and measures the newest row: the levels and the mean unit of the tone, the noise in the filter and the dead part. */
export function measure(sc) {
  const h = new LevelHistory(COLS);
  for (let r = 0; r < sc.rows; r++) h.push(makeRow(r, sc));
  const u = h.unitsRow(0, DEFAULT_RANGE_DB, true, COLS, 0, 1);
  const mean = (a, b) => {
    let s = 0;
    for (let c = a; c <= b; c++) s += u[c];
    return s / (b - a + 1);
  };
  const first = rowLevels(makeRow(0, sc));
  return {
    floor: h.floor,
    peak: h.peak,
    active: h.active,
    toneUnit: u[35],
    noiseUnit: (mean(12, 30) + mean(41, 55)) / 2,
    deadUnit: mean(70, 200),
    firstFloor: first.floor,
  };
}

const SCENARIOS = [
  { name: 'wide', note: 'noise over the whole band (a wideband receiver)', filter: null, noiseDb: -40, deadDb: -40, toneDb: -10, rows: 72 },
  { name: 'narrow', note: 'noise only in columns 9..58 (270 to 660 Hz), the rest 45 dB lower (a filter of 330 Hz)', filter: [9, 58], noiseDb: -40, deadDb: -85, toneDb: -10, rows: 72 },
  { name: 'narrower', note: 'noise only in columns 22..48 (about 200 Hz wide)', filter: [22, 48], noiseDb: -40, deadDb: -85, toneDb: -10, rows: 72 },
];

if (process.argv.includes('--write')) {
  const out = {
    note: 'T39.65 vectors of the Auto scale. Generator: tools/web/test-waterfall-auto.mjs (makeRow) and the program test the_auto_scale_*; expected values are the smoothed levels of the history after `rows` rows and the mean units of the newest row (contrast at its default). Read by both.',
    tolerance_db: 0.05,
    tolerance_unit: 0.01,
    scenarios: SCENARIOS.map((sc) => ({ ...sc, expected: Object.fromEntries(Object.entries(measure(sc)).map(([k, v]) => [k, Number(v.toFixed(4))])) })),
  };
  fs.writeFileSync(file, JSON.stringify(out, null, 2) + '\n');
  console.log('written', file);
  process.exit(0);
}

const vec = JSON.parse(fs.readFileSync(file, 'utf8'));
const by = Object.fromEntries(vec.scenarios.map((s) => [s.name, s]));
for (const sc of vec.scenarios) {
  const m = measure(sc);
  for (const k of ['floor', 'peak', 'active']) check(`${sc.name}: ${k} is the vector's (+-${vec.tolerance_db} dB)`, Math.abs(m[k] - sc.expected[k]) <= vec.tolerance_db, `${m[k]} vs ${sc.expected[k]}`);
  for (const k of ['toneUnit', 'noiseUnit', 'deadUnit']) check(`${sc.name}: ${k} is the vector's (+-${vec.tolerance_unit})`, Math.abs(m[k] - sc.expected[k]) <= vec.tolerance_unit, `${m[k]} vs ${sc.expected[k]}`);
}
// the numbers that matter
const wide = measure(by.wide);
const narrow = measure(by.narrow);
const narrower = measure(by.narrower);
// before the fix the auto scale took the plain floor (the median of the whole band) for the dark end
const oldUnit = (m, db) => {
  const { lo, span } = scaleOf(m.floor, m.peak, DEFAULT_RANGE_DB, true);
  return unitOf(db, lo, span);
};
check('the old scale fills the picture with the noise of the filter (noise at -40 dB above 0.4 of the scale)', oldUnit(narrow, -40) > 0.4, `${oldUnit(narrow, -40).toFixed(3)}`);
check('the new scale keeps the noise of the filter dark (mean unit under 0.2)', narrow.noiseUnit < 0.2 && narrower.noiseUnit < 0.2, `${narrow.noiseUnit.toFixed(3)} ${narrower.noiseUnit.toFixed(3)}`);
check('the keyed tone is bright (unit over 0.8) and at least 0.6 above the noise', narrow.toneUnit > 0.8 && narrow.toneUnit - narrow.noiseUnit > 0.6 && narrower.toneUnit - narrower.noiseUnit > 0.6, `${narrow.toneUnit.toFixed(3)}`);
check('the empty part of the band stays dark', narrow.deadUnit < 0.05, `${narrow.deadUnit.toFixed(3)}`);
// wideband audio: the colours are those of the plain floor within a tolerance
check('wideband audio: the floor of the active part is the plain floor within 0.5 dB', Math.abs(wide.active - wide.floor) <= 0.5, `${wide.active} vs ${wide.floor}`);
const sPlain = scaleOf(wide.floor, wide.peak, DEFAULT_RANGE_DB, true);
const sActive = scaleOf(wide.floor, wide.peak, DEFAULT_RANGE_DB, true, wide.active);
const dUnit = Math.max(Math.abs(sPlain.lo - sActive.lo), Math.abs(sPlain.lo + sPlain.span - sActive.lo - sActive.span)) / sPlain.span;
check('wideband audio: the ends of the scale move by under 0.03 of the scale (the colours stay)', dUnit <= 0.03, `${dUnit.toFixed(4)}`);
// the manual scale does not use the active floor
const man = scaleOf(narrow.floor, narrow.peak, DEFAULT_RANGE_DB, false, narrow.active);
check('the manual scale ignores the active floor', Math.abs(man.lo - (narrow.floor - 5)) < 1e-9 && man.span === DEFAULT_RANGE_DB);

console.log(failed === 0 ? 'ALL PASS (waterfall-auto)' : `${failed} FAILED (waterfall-auto)`);
process.exit(failed === 0 ? 0 : 1);
