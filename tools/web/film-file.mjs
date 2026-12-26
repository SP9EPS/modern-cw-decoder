// Makes the template of the film file of the program (FUNC5.5): crates/cw-engine/assets/film.html, one page with the window of "Replay of the DX"
// (its markup from web/index.html, its style from web/style.css), the drawing and saving code of the page and the texts in 16 languages.
//   node tools/web/film-file.mjs            writes the template
//   node tools/web/film-file.mjs --check    fails when it is not what the sources give (tools/web/test-film-file.mjs runs it)
// The program puts the film at the mark (`cw_engine::replay::film_file`). The rule of the page (CSP) allows this one script and this one style, by
// their hashes, and nothing else: no other script, no picture, no connection.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { LANGUAGES, STRINGS, loadLanguage } from '../../web/strings.js';
import { FILM_TEXTS } from '../../web/film.js';

const root = path.resolve(import.meta.dirname, '../..');
export const TEMPLATE = path.join(root, 'crates/cw-engine/assets/film.html');
export const MARK = '@FILM@';

const web = (file) => fs.readFileSync(path.join(root, 'web', file), 'utf8');
const between = (text, a, b) => {
  const i = text.indexOf(a);
  const j = b === null ? text.length : text.indexOf(b, i);
  if (i < 0 || j < 0) throw new Error(`not found: ${a} ... ${b}`);
  return text.slice(i, j);
};
/** The rest of the style: the page of the program has none of the page of the decoder. */
const STYLE = `
:root { color-scheme: dark; --mono: ui-monospace, "Cascadia Mono", Consolas, monospace; --small: 13px; --text-dim: #a4b0bd; --warn: #ee8a45; }
* { box-sizing: border-box; }
[hidden] { display: none !important; }
body { margin: 0; background: #0c1116; color: #e6ebf0; font: 15px/1.45 Inter, "Segoe UI", system-ui, "Noto Sans", sans-serif; }
.dialog { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 16px; }
.dialog-head { margin-bottom: 12px; }
h2 { margin: 0; font-size: 20px; font-weight: 600; }
.field > label { display: block; margin-bottom: 4px; font-size: 13px; color: var(--text-dim); }
button, input[type="text"] { min-height: 40px; padding: 6px 14px; border: 1px solid #41505f; border-radius: 6px; background: #1b2530; color: inherit; font: inherit; }
button { cursor: pointer; }
button:hover:enabled { background: #26333f; }
button.primary, button.primary:hover:enabled { color: #031923; background: #5accff; border-color: #5accff; font-weight: 700; }
button:disabled, input:disabled { opacity: 0.5; cursor: default; }
:focus-visible { outline: 2px solid #7cc4ff; outline-offset: 2px; }
progress { accent-color: #ffc53d; }
`;

export async function template() {
  for (const { code } of LANGUAGES) await loadLanguage(code);
  const box = between(web('index.html'), '<div id="replay-dialog"', '\n\n  <div id="mark-dialog"').replace(' hidden>', '>').replace(' role="dialog" aria-modal="true"', ' role="main"').replace('class="icon-btn"', 'class="icon-btn" hidden');
  const parts = ['film.js', 'film-save.js', 'replay-ui.js', 'film-page.js'].map(web);
  const code = parts.map((p) => p.replace(/^import .*\n/gm, '').replace(/^export /gm, '')).join('\n');
  if (/<\/script|<!--/i.test(code)) throw new Error('the code would end its own block');
  const used = new Set([...(box + code).matchAll(/\b(replay_\w+|dx_call_label|settings_close)\b/g)].map((m) => m[1]));
  const keys = [...FILM_TEXTS, ...used].filter((k) => STRINGS.en[k] !== undefined);
  const texts = Object.fromEntries(LANGUAGES.map(({ code: l }) => [l, Object.fromEntries(keys.map((k) => [k, STRINGS[l][k]]))]));
  const style = STYLE + between(web('style.css'), '/* "Replay of the DX"', null);
  const script = `\n${code}`;
  const hash = (s) => `'sha256-${crypto.createHash('sha256').update(s, 'utf8').digest('base64')}'`;
  const rule = `default-src 'none'; script-src ${hash(script)}; style-src ${hash(style)}; base-uri 'none'; form-action 'none'`;
  const html = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${rule}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>CW</title>
<style>${style}</style>
</head>
<body>
  ${box}
<script type="application/json" id="texts">${JSON.stringify(texts).replaceAll('<', '\\u003c')}</script>
<script type="application/json" id="film">${MARK}</script>
<script type="module">${script}</script>
</body>
</html>
`;
  if (html.split(MARK).length !== 2) throw new Error('the mark must be there once');
  return html;
}

if (process.argv[1] === import.meta.filename) {
  const made = await template();
  if (process.argv.includes('--check')) {
    if (!fs.existsSync(TEMPLATE) || fs.readFileSync(TEMPLATE, 'utf8') !== made) {
      console.error('crates/cw-engine/assets/film.html is out of date: node tools/web/film-file.mjs');
      process.exitCode = 1;
    }
  } else {
    fs.mkdirSync(path.dirname(TEMPLATE), { recursive: true });
    fs.writeFileSync(TEMPLATE, made);
    console.log(`${TEMPLATE}: ${(made.length / 1024).toFixed(0)} KiB`);
  }
}
