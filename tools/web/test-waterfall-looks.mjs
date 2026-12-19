// T39.22: the looks of the waterfall of the page (web/waterfall-looks.js) are the looks of the program
// (crates/cw-app/src/waterfall_look.rs): the same ids in the same order, the same colour stops, kinds and extras, the same
// animation presets and the same scale for a look. The Rust table is read from its source, so a change in one edition
// without the other fails here. The picture maths (fade, glow, level at a column, ridge samples) is checked too.
// No browser or wasm needed. usage: node tools/web/test-waterfall-looks.mjs
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { LOOKS, PRESETS, lookOf, lutOf, styleOf, DEFAULT_STYLE } from '../../web/waterfall-looks.js';
import { LevelHistory, ROWS } from '../../web/waterfall-levels.js';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const rust = readFileSync(join(root, 'crates/cw-app/src/waterfall_look.rs'), 'utf8');
const rustWf = readFileSync(join(root, 'crates/cw-app/src/waterfall.rs'), 'utf8');
const rustTexts = readFileSync(join(root, 'crates/cw-app/src/strings/en.rs'), 'utf8');
const webTexts = readFileSync(join(root, 'web/strings.js'), 'utf8');

let failed = 0;
const check = (name, ok, detail = '') => {
  if (ok) console.log(`PASS ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name} ${detail}`);
  }
};
const hex = (a, b, c) => [parseInt(a, 16), parseInt(b, 16), parseInt(c, 16)];

// ---- the Rust table: one block per look (the first one is the default look, T39.27)
const rustLooks = [];
for (const block of rust.split('    Look {').slice(1)) {
  const id = block.match(/id: "(\w+)"/)[1];
  const stopsSrc = block.match(/stops: &\[([\s\S]*?)\],\s*kind/);
  const stops = [...stopsSrc[1].matchAll(/\[0x(\w\w), 0x(\w\w), 0x(\w\w)\]/g)].map((m) => hex(m[1], m[2], m[3]));
  const kind = block.match(/kind: Kind::(\w+)/)[1].toLowerCase();
  const crt = /crt: true/.test(block);
  const light = /light: true/.test(block);
  rustLooks.push({ id, stops, kind, crt, light });
}

check('there are ten looks, the default (classic) first', LOOKS.length === 10 && LOOKS[0].id === 'classic' && rustLooks.length === 10);
check('the ids and their order are those of the program', JSON.stringify(LOOKS.map((l) => l.id)) === JSON.stringify(rustLooks.map((l) => l.id)), JSON.stringify(LOOKS.map((l) => l.id)));
for (const r of rustLooks) {
  const j = LOOKS.find((l) => l.id === r.id);
  check(`look ${r.id}: the colour stops are those of the program`, !!j && JSON.stringify(j.stops) === JSON.stringify(r.stops), `${JSON.stringify(j?.stops)} vs ${JSON.stringify(r.stops)}`);
  check(`look ${r.id}: kind, CRT and light are those of the program`, !!j && j.kind === r.kind && j.crt === r.crt && j.light === r.light);
}

// ---- the scale of a look: its ends are its stops; the dark looks get brighter and their top is not white
const luma = (c) => 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
for (const l of LOOKS) {
  const lut = lutOf(l.stops);
  const at = (i) => [lut[i * 3], lut[i * 3 + 1], lut[i * 3 + 2]];
  check(`look ${l.id}: the scale starts and ends at its stops`, JSON.stringify(at(0)) === JSON.stringify(l.stops[0]) && JSON.stringify(at(255)) === JSON.stringify(l.stops.at(-1)));
  if (l.light) check(`look ${l.id}: ink on paper (dark at the top, light at the bottom)`, luma(at(0)) > luma(at(128)) && luma(at(128)) > luma(at(255)) && luma(at(0)) > 200 && luma(at(255)) < 80);
  else {
    check(`look ${l.id}: brighter from the dark end to the top`, luma(at(0)) < luma(at(128)) && luma(at(128)) < luma(at(255)));
    check(`look ${l.id}: the top is not white`, !(at(255)[0] === 255 && at(255)[1] === 255 && at(255)[2] === 255));
  }
}
check('the removed look "default" is not in the table', !LOOKS.some((l) => l.id === 'default') && !rust.includes('id: "default"'));

// ---- the presets are those of the program (`Preset::animation`)
const presetFields = (name) => {
  const block = rust.match(new RegExp(`Preset::${name} => Animation \\{([\\s\\S]*?)\\}`))[1];
  const out = {};
  for (const m of block.matchAll(/(\w+): (true|false|\d+),/g)) out[m[1]] = m[2] === 'true' ? true : m[2] === 'false' ? false : Number(m[2]);
  return out;
};
const toRust = (p) => ({ smooth_scroll: p.smoothScroll, smooth_image: p.smoothImage, fade_pct: p.fade, bloom: p.bloom, edge_flash: p.edge, labels: p.labels });
for (const [name, key] of [['Calm', 'calm'], ['Live', 'live'], ['Crt', 'crt']]) {
  check(`preset ${key} holds the values of the program`, JSON.stringify(toRust(PRESETS[key])) === JSON.stringify(presetFields(name)), JSON.stringify(presetFields(name)));
}

// ---- the names of the looks and of the presets exist in the texts of both editions
const looksNamed = [...rust.matchAll(/"(\w+)" => s\.(wf_look_\w+)/g)].map((m) => m[2]);
check('every look has its text in the program', looksNamed.length === 10 && looksNamed.every((k) => rustTexts.includes(`    ${k}: `)));
const webKeys = ['wf_look_classic', 'wf_look_ice', 'wf_look_magma', 'wf_look_neon', 'wf_look_amber', 'wf_look_phosphor', 'wf_look_viridis', 'wf_look_aurora', 'wf_look_paper', 'wf_look_ridges', 'wf_preset_calm', 'wf_preset_live', 'wf_preset_crt'];
check('the page has the texts of the looks and the presets in both languages', webKeys.every((k) => (webTexts.match(new RegExp(`^    ${k}: `, 'gm')) || []).length === 2));

// ---- the picture: the fade, the default style, the level of a column and the ridge samples
check('the default style is the default look (classic) without fade', DEFAULT_STYLE.id === 'classic' && DEFAULT_STYLE.fade === 0);
check('the fade is 0.85 of a full fade, percent 100', Math.abs(styleOf('classic', 100).fade - 0.85) < 1e-9 && styleOf('classic', 0).fade === 0);
check('an unknown look and the removed "default" are the default one (classic)', lookOf('nope').id === 'classic' && styleOf('nope').id === 'classic' && lookOf('default').id === 'classic');
{
  const cols = 486;
  const h = new LevelHistory(cols);
  for (let i = 0; i < ROWS; i++) {
    const row = new Float32Array(cols).fill(-30);
    if (i === ROWS - 1) row[100] = 5; // the oldest row only: the newest will not have it
    h.push(row);
  }
  const bump = new Float32Array(cols).fill(-60);
  bump[128] = -20;
  h.push(bump);
  check('the level at a column is read from the newest row', h.levelAt(128, 45, true) > 0.5 && h.levelAt(10, 45, true) < 0.2, `${h.levelAt(128, 45, true)} ${h.levelAt(10, 45, true)}`);
  check('the level outside the history is 0', h.levelAt(cols + 5, 45, true) === 0);
  const ridge = h.unitsRow(0, 45, true, cols, 0, 1);
  check('a row of the ridge look has one sample per point and the bump is its top', ridge.length === cols && ridge[128] > 0.5 && ridge[128] > 3 * ridge[10]);
  check('a part of a row covers only that part', h.unitsRow(0, 45, true, 9, 0, 0.1).every((v) => v < 0.2));
  check('a row not yet written gives zeros', new LevelHistory(cols).unitsRow(0, 45, true, 5, 0, 1).every((v) => v === 0));
  const plain = h.render(45, true, styleOf('classic', 0));
  const faded = h.render(45, true, styleOf('classic', 100));
  const newest = 0;
  const oldest = (ROWS - 1) * cols * 4;
  const same = (a, b, i) => a[i] === b[i] && a[i + 1] === b[i + 1] && a[i + 2] === b[i + 2];
  check('the newest row is not faded', same(plain, faded, newest + 3 * 4));
  check('the oldest row is faded towards the ground', !same(plain, faded, oldest + 3 * 4));
  const flat = h.render(45, true, DEFAULT_STYLE);
  check('the default style renders as before (no fade)', flat.length === cols * ROWS * 4 && flat[3] === 255);
}

check('the scale has 256 entries of three bytes', lutOf(LOOKS[0].stops).length === 768);

console.log(failed === 0 ? 'all checks passed' : `${failed} failed`);
process.exit(failed === 0 ? 0 : 1);
