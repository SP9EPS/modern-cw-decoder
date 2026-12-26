// Conformance vectors of the top bar (R3): for 16 languages x widths x states the page records the widths of the parts of the bar
// (natural, with nothing wrapped) and the plan its own fit chose; the Rust test `bar_plan_matches_the_pages_vectors` (cw-app, topbar.rs)
// feeds the same widths to the program's `bar_plan` and asserts the same plan.
//
//   node tools/web/bar-vectors.mjs --write    records testdata/ui/bar-vectors.json, on Windows bar-vectors-windows.json (all languages; about ten minutes)
//   BAR_VECTORS_FILE=testdata/ui/bar-vectors-cloud.json node tools/web/bar-vectors.mjs --write   records another variant (path relative to the repo root)
//   the check is test-bar-vectors.mjs, which accepts ONE of ACCEPTED_FILES (per platform) completely
//
// What is measured (all in CSS px; derived the way the program's `BarMeasure` is):
//   core      the left group up to and with the frequency field, without the recording button
//   rec_full  the recording button with its word (and the time while recording)     rec_dot  the same without the word
//   tail      tempo, meter (with the box of its text), whole / short / icon = the file button with the separator before it
//   right     the right group (callsign, bar button, Settings)     spacing: the gap of the groups
//   margins   the bar's padding on both sides                       group_gap: the gap between the two groups
// plan: rows (1 or 2), file form, meter, tempo, rec_dot, level_text (the dBFS number beside the meter). The page has no "On top" switch.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { start, root } from './harness.mjs';

// The page measures its text in the fonts of the system (`--mono` in web/style.css: Liberation Mono on Linux, Cascadia Mono or
// Consolas on Windows), so the widths and the plans differ: Windows has its own file (decision of 2026-12-03, way (c)).
export const WINDOWS = process.platform === 'win32';
/** The file `--write` records: BAR_VECTORS_FILE (relative to the repo root) when set, else the platform's own file. */
export const FILE = path.resolve(root, process.env.BAR_VECTORS_FILE || (WINDOWS ? 'testdata/ui/bar-vectors-windows.json' : 'testdata/ui/bar-vectors.json'));
if (path.relative(root, FILE).startsWith('..') || path.isAbsolute(path.relative(root, FILE))) {
  console.error(`BAR_VECTORS_FILE must stay inside the repository: ${process.env.BAR_VECTORS_FILE}`);
  process.exit(2);
}
/**
 * The variants the check accepts on this platform (repo-relative). Windows has its own file only. Elsewhere the reference machine
 * (`bar-vectors.json`) and the cloud sandbox (`bar-vectors-cloud.json`, its fonts) are both accepted; a variant is used only when
 * it exists. The check accepts a recording that matches ONE of them completely, never a mix of rows from several.
 */
export const ACCEPTED_FILES = WINDOWS
  ? ['testdata/ui/bar-vectors-windows.json']
  : ['testdata/ui/bar-vectors.json', 'testdata/ui/bar-vectors-cloud.json'];
export const CODES = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
export const WIDTHS = [];
for (let w = 760; w <= 1400; w += 40) WIDTHS.push(w);
/** The states: the callsign ('' = none), RTTY (no speed), a recording (the time stands in the button), an overload (the word of it). */
export const STATES = [
  { call: '', rtty: false, rec: false, clip: false },
  { call: 'SP9XYZ/QRP', rtty: false, rec: false, clip: false },
  { call: 'SP9XYZ/QRP', rtty: false, rec: true, clip: false },
  { call: 'SP9XYZ/QRP', rtty: false, rec: false, clip: true },
  { call: '', rtty: true, rec: false, clip: false },
  { call: 'SP9XYZ/QRP', rtty: true, rec: false, clip: false },
  { call: 'SP9XYZ/QRP', rtty: true, rec: true, clip: false },
];
export const stateKey = (s) => `${s.call || '-'}|${s.rtty ? 'rtty' : 'cw'}|${s.rec ? 'rec' : '-'}|${s.clip ? 'clip' : '-'}`;

/** In the page: the plan it chose now, then the natural widths of the parts (this changes the bar; run `fit` after). */
const inPage = () => {
  const SEPARATOR = 2; // the program's SEPARATOR_WIDTH
  const shown = (el) => !!el && el.getClientRects().length > 0 && getComputedStyle(el).display !== 'none' && getComputedStyle(el).visibility !== 'hidden';
  const $ = (id) => document.getElementById(id);
  const bar = $('topbar');
  const left = $('bar-main');
  const right = $('bar-end');
  const l = left.getBoundingClientRect();
  const r = right.getBoundingClientRect();
  const plan = {
    rows: r.top > l.top + 12 ? 2 : 1,
    file: $('open-wav-btn').dataset.form || 'full',
    // the meter itself: the box around it stays while the bar has dropped the meter, for the word of an overload (R5, RU-9)
    meter: shown($('level-meter')),
    tempo: shown($('speed-readout')),
    rec_dot: bar.classList.contains('fit-rec-dot'),
    // the number beside the meter (R4-A3: the program hides it below the same width, `topbar::level_text_shown`)
    level_text: shown(document.querySelector('#signal-readout .level-db')),
  };
  // natural widths: nothing wraps or shrinks, every part is shown with its widest form
  const style = document.createElement('style');
  style.textContent = '#topbar .bar-group { flex-wrap: nowrap !important; } #topbar .bar-group > * { flex: none !important; }';
  document.head.appendChild(style);
  const w = (el) => el.getBoundingClientRect().width;
  const outer = (el) => {
    const s = getComputedStyle(el);
    return w(el) + parseFloat(s.marginLeft) + parseFloat(s.marginRight);
  };
  bar.classList.remove('fit-no-meter', 'fit-no-tempo', 'fit-rec-dot');
  const btn = $('open-wav-btn');
  const full = btn.getAttribute('aria-label') || btn.textContent; // the label is the aria-label of the short forms (the title has the tip too)
  const gap = parseFloat(getComputedStyle(left).columnGap) || 0;
  const sep = $('open-wav-sep');
  // the form of the file button, with the separator before it (its margins) but not the gaps around it: the program's `BarMeasure`
  // counts those as spacing (two of them) and its own separator as 2 points
  const form = (kind) => {
    btn.dataset.form = kind;
    if (kind === 'icon') btn.innerHTML = '<svg class="folder-icon" viewBox="0 0 20 16" width="16" height="13"></svg>';
    else btn.textContent = kind === 'short' ? 'WAV…' : full;
    return w(btn) + outer(sep) - SEPARATOR;
  };
  const out = { plan };
  const wFull = form('full');
  const wShort = form('short');
  const wIcon = form('icon');
  form('full');
  const tempo = $('speed-readout');
  const meter = $('signal-readout');
  const recBtn = $('record-btn');
  const recFull = w(recBtn);
  bar.classList.add('fit-rec-dot');
  const recDot = w(recBtn);
  bar.classList.remove('fit-rec-dot');
  const hasTempo = shown(tempo);
  // everything of the left group from the first button to the file button, nothing wrapped
  const total = btn.getBoundingClientRect().right - $('run-btn').getBoundingClientRect().left;
  const tailFull = (hasTempo ? outer(tempo) + gap : 0) + outer(meter) + gap + wFull + 2 * gap + SEPARATOR;
  const pad = getComputedStyle(bar);
  Object.assign(out, {
    has_tempo: hasTempo,
    tempo: hasTempo ? outer(tempo) : 0,
    meter: outer(meter),
    whole: wFull,
    short: wShort,
    icon: wIcon,
    rec_full: recFull,
    rec_dot: recDot,
    core: total - recFull - tailFull,
    right: w(right),
    spacing: gap,
    margins: parseFloat(pad.paddingLeft) + parseFloat(pad.paddingRight) + parseFloat(pad.borderLeftWidth) + parseFloat(pad.borderRightWidth),
    group_gap: parseFloat(pad.columnGap) || 0,
  });
  style.remove();
  return out;
};

/** The vectors of the given languages (all of them by default). */
export async function record({ codes = CODES, widths = WIDTHS, states = STATES, log = () => {} } = {}) {
  const t = await start('bar-vectors', { fakeAudio: false });
  const rows = {};
  const round = (v) => (typeof v === 'number' ? Math.round(v * 100) / 100 : v);
  try {
    // a page for every language and state, several at once; the widths one after the other on it
    const left = Object.fromEntries(codes.map((code) => [code, states.length]));
    const parts = await t.each(codes.flatMap((code) => states.map((s) => ({ code, s }))), async ({ code, s }) => {
      const part = {};
      const p = await t.open({ width: widths[0], height: 700, lang: code, defaults: true, storage: { mycall: s.call || null, rtty: s.rtty ? '1' : '0' } });
      for (const width of widths) {
        await p.setViewportSize({ width, height: 700 });
        await p.evaluate(({ rec, clip }) => {
          document.getElementById('record-time').textContent = rec ? '12:34' : '';
          document.getElementById('clip-indicator').hidden = !clip;
        }, s);
        await p.waitForTimeout(120);
        const v = await p.evaluate(inPage);
        // put the bar back as the page's own fit has it
        await p.evaluate(async () => { (await import('./app.js')).fitBarOptional(); });
        const key = `${code}|${stateKey(s)}|${width}`;
        part[key] = Object.fromEntries(Object.entries(v).map(([k, x]) => [k, k === 'plan' ? x : round(x)]));
      }
      await p.context().close();
      if (--left[code] === 0) log(code);
      return part;
    });
    Object.assign(rows, ...parts); // in the order of the cases, so that the file has one order of rows
  } finally {
    await t.browser.close();
    await t.server.close();
  }
  return rows;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const mode = process.argv[2];
  if (mode === '--write') {
    const rows = await record({ log: (c) => console.log('done', c) });
    fs.mkdirSync(path.dirname(FILE), { recursive: true });
    fs.writeFileSync(FILE, JSON.stringify({ widths: WIDTHS, states: STATES.map(stateKey), rows }, null, 1) + '\n');
    console.log('wrote', path.relative(root, FILE), Object.keys(rows).length, 'rows');
  } else {
    console.error('usage: node tools/web/bar-vectors.mjs --write   (the check is tools/web/test-bar-vectors.mjs)');
    process.exit(2);
  }
  process.exit(0);
}
