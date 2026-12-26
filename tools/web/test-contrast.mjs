// WCAG 2.2 AA contrast check on the real pairs of the page, in every theme (T51.4).
//   node tools/web/test-contrast.mjs          checks and prints the table; exit 1 when a pair is under its limit
//   node tools/web/test-contrast.mjs --md     the same as a Markdown table (for docs/results/t514-*.md)
// The colours are read from the token blocks at the top of web/style.css (the program's palettes are tied to them by the
// test `the_page_colours_are_the_colours_of_the_program` in crates/cw-app/src/theme.rs). Text needs 4.5:1 (1.4.3), the
// boundary of an active element and the focus ring 3:1 (1.4.11). Decorative lines have no limit and are listed for the record.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const css = readFileSync(path.join(root, 'web/style.css'), 'utf8');

/** The `--name: #hex` declarations of the block that starts with `head`. */
function block(head) {
  const at = css.indexOf(head);
  if (at < 0) throw new Error(`block ${head} missing in style.css`);
  const body = css.slice(at + head.length, css.indexOf('}', at));
  const out = {};
  for (const m of body.matchAll(/--([a-z-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) out[m[1]] = m[2].toLowerCase();
  return out;
}

const base = block(':root {');
const themes = {
  dark: base,
  light: { ...base, ...block(':root[data-theme="light"] {') },
  contrast: { ...base, ...block(':root[data-theme="contrast"] {') },
  night: { ...base, ...block(':root[data-theme="night"] {') },
};
// the system theme is the light palette under `prefers-color-scheme: light` and the dark one otherwise
const sys = { ...base, ...block('  :root[data-theme="system"] {') };
const safe = {
  dark: block(':root[data-safe="1"] {'),
  light: block(':root[data-safe="1"][data-theme="light"] {'),
};

const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const lin = (v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
const lum = (h) => { const [r, g, b] = rgb(h).map(lin); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const mix = (a, b, t) => '#' + rgb(a).map((v, i) => Math.round(v + (rgb(b)[i] - v) * t).toString(16).padStart(2, '0')).join('');

// M66 (T66.2): the colours of the groups of the scoring: `--group-window` and `--group-prepare` are colours of their own in every theme, `--group-watch` and
// `--group-outside` are aliases of the dim and the faint text (`var(--text-dim)`); an alias is read from the CSS, so that a changed alias is checked
const GROUPS = Object.fromEntries(['window', 'prepare', 'watch', 'outside'].map((g) => {
  const m = new RegExp(`--group-${g}:\\s*var\\(--([a-z-]+)\\)\\s*;`).exec(css);
  return [g, m ? m[1] : `group-${g}`];
}));
const TEXT = 4.5, NONTEXT = 3.0;
/** [what, foreground, background, limit]; a name starting with `=` is a literal colour. */
function pairs(t, name) {
  const p = [];
  const add = (what, fg, bg, limit) => p.push([what, fg, bg, limit]);
  for (const bg of ['bg-window', 'bg-panel', 'bg-widget']) add(`text / ${bg}`, 'text', bg, TEXT);
  for (const bg of ['bg-window', 'bg-panel', 'bg-widget']) add(`text-dim (time, captions) / ${bg}`, 'text-dim', bg, TEXT);
  for (const bg of ['bg-window', 'bg-panel']) add(`text-faint / ${bg}`, 'text-faint', bg, TEXT);
  add('text-dimmed (low-confidence row) / bg-window', 'text-dimmed', 'bg-window', TEXT);
  for (const bg of ['bg-window', 'bg-panel', 'call-bg']) add(`call / ${bg}`, 'call', bg, TEXT);
  add('text / call-bg (character ground)', 'text', 'call-bg', TEXT);
  add('own call / bg-window', 'mycall-fg', 'bg-window', TEXT);
  add('own call / its ground', 'mycall-fg', 'mycall-bg', TEXT);
  for (const bg of ['bg-window', 'bg-panel']) add(`procedure words / ${bg}`, 'proc', bg, TEXT);
  for (const k of ['alt', 'ok', 'warn', 'error']) for (const bg of ['bg-window', 'bg-panel']) add(`${k} (state, level) / ${bg}`, k, bg, TEXT);
  if (t['zone-warn']) add('zone warning / bg-panel', 'zone-warn', 'bg-panel', TEXT);
  for (const [g, token] of Object.entries(GROUPS)) for (const bg of ['bg-window', 'bg-panel', 'bg-widget']) add(`group ${g} (${token}) / ${bg}`, token, bg, TEXT);
  add('Start: window colour on call', 'bg-window', 'call', TEXT);
  add('pressed switch: text / bg-panel', 'text', 'bg-panel', TEXT);
  add('pressed .seg button (call mix over the control): text', 'text', `=${mix(t['bg-widget'], t.call, name === 'night' ? 0.2 : 0.28)}`, TEXT);
  add('text-dim / pressed .seg fill', 'text-dim', `=${mix(t['bg-widget'], t.call, name === 'night' ? 0.2 : 0.28)}`, 0);
  add('inactive switch: text-dim / group ground', 'text-dim', 'bg-widget', TEXT);
  const sel = mix(t['bg-panel'], t.call, name === 'night' ? 50 / 255 : 80 / 255);
  add('text / selection fill', 'text', `=${sel}`, TEXT);
  for (const bg of ['bg-window', 'bg-panel']) add(`focus ring / ${bg}`, 'focus', bg, NONTEXT);
  for (const bg of ['bg-window', 'bg-panel']) add(`field and list edge / ${bg}`, 'edge', bg, NONTEXT);
  add('pressed switch edge / group ground', 'call', 'bg-widget', NONTEXT);
  add('splitter line / bg-window', 'text-faint', 'bg-window', NONTEXT);
  add('decorative line / bg-window (no limit)', 'line', 'bg-window', 0);
  add('decorative line / bg-panel (no limit)', 'line', 'bg-panel', 0);
  return p;
}
const get = (t, k) => (k.startsWith('=') ? k.slice(1) : t[k]);

const rows = [];
let fails = 0;
function run(name, t) {
  for (const [what, fg, bg, limit] of pairs(t, name)) {
    const a = get(t, fg), b = get(t, bg);
    if (!a || !b) { rows.push([name, what, '?', '?', limit, 'MISSING']); fails++; continue; }
    const r = ratio(a, b);
    const ok = r >= limit;
    if (!ok) fails++;
    rows.push([name, what, `${a} / ${b}`, r.toFixed(2), limit || '-', limit ? (ok ? 'ok' : 'FAIL') : 'info']);
  }
}
for (const [n, t] of Object.entries(themes)) run(n, t);
run('system-light', sys);
for (const [n, over] of Object.entries(safe)) run(`${n} + colour-blind-safe`, { ...themes[n], ...over });

if (process.argv.includes('--md')) {
  console.log('| Theme | Pair | Colours | Ratio | Limit | Result |\n|---|---|---|---|---|---|');
  for (const r of rows) console.log(`| ${r.join(' | ')} |`);
} else {
  for (const r of rows.filter((x) => x[5] === 'FAIL' || x[5] === 'MISSING')) console.log(`FAIL ${r[0]}: ${r[1]} ${r[2]} = ${r[3]} (< ${r[4]})`);
  console.log(`${rows.length} pairs, ${fails} under the limit`);
}
process.exit(fails ? 1 : 0);
