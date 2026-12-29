// T67.68: the callsigns of ordinary traffic (dist/data/active-calls.txt) beside the callsign book: the line in the settings, that they work in ordinary
// traffic only, and that a page without the file, or with one that is no such list, works as before.
// usage: node tools/web/test-active-calls.mjs
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample } from './lib.mjs';
import { withSettings, openSettings, openAdvanced, closeSettings, choose } from './ui.mjs';
import { STRINGS } from '../../web/strings.js';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};
// whether the decoder of many stations has the list too: the sentence in the settings and the mode "All" follow it
const many = /const ACTIVE_CALLS_FOR_MANY: bool = true;/.test(fs.readFileSync(path.join(root, 'crates/cw-engine/src/engine.rs'), 'utf8'));
const fill = (text, ...values) => values.reduce((s, v) => s.replace('{}', v), text);

const clip = readWav(fs.readFileSync(path.join(root, 'testdata/web/cq-sp9abc-8k.wav')));
const pcm = upsample(clip.samples, clip.rate, 48000);
const server = await startServer({ root: path.join(root, 'web') });
const browser = await chromium.launch();
const errors = [];

/** A page whose server has the callsign book `book` and answers the request for the list with `list` (a text; null = no such file). */
async function open(list, { book, lang = 'en' } = {}) {
  const context = await browser.newContext({ viewport: { width: 1100, height: 800 }, deviceScaleFactor: 1 });
  const page = await context.newPage();
  page.on('pageerror', (e) => errors.push(e.message));
  const asked = [];
  await page.route('**/clip48k.f32', (r) => r.fulfill({ body: Buffer.from(pcm.buffer, pcm.byteOffset, pcm.byteLength), contentType: 'application/octet-stream' }));
  if (book) await page.route('**/dist/data/MASTER.SCP', (r) => r.fulfill({ body: book, contentType: 'text/plain' }));
  await page.route('**/dist/data/active-calls.txt', (r) => {
    asked.push(r.request().url());
    if (list === undefined) return r.continue();
    return list === null ? r.fulfill({ status: 404, body: 'not here' }) : r.fulfill({ body: list, contentType: 'text/plain' });
  });
  await page.addInitScript(() => {
    try {
      localStorage.setItem('cw.setup', '1');
    } catch {}
  });
  // no service worker: it would answer before the routes above
  await page.goto(`${server.url}?nosw=1`);
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await withSettings(page, 'text', () => choose(page, '#lang-select', lang));
  return { page, asked, close: () => context.close() };
}

/** What the line in the Context tab says; `null` when it is not there. */
async function line(page) {
  await openSettings(page, 'context');
  await openAdvanced(page, 'context');
  // the answer of the worker comes a moment later
  await page.waitForFunction(() => window.__cw.scpInfo, null, { timeout: 20000 }).catch(() => {});
  await page.waitForTimeout(300);
  const said = await page.evaluate(() => {
    const p = document.getElementById('active-calls-note');
    return p.getClientRects().length ? { text: p.textContent, warn: p.classList.contains('warn-line'), wide: p.scrollWidth > p.clientWidth } : null;
  });
  await closeSettings(page);
  return said;
}

/** Everything that the decoding of the clip in an area leaves on the page: the text, its corrections and the callsigns with their marks. */
async function decode(page, area, config = { mode: 'fixed', freq_hz: 600 }) {
  await page.click(`#ws-${area}-btn`);
  await page.click('#clear-btn');
  return page.evaluate(async (config) => {
    const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
    await window.__cwTest.feedPcm(samples, 48000, { config });
    const text = document.getElementById('decoded-text');
    return JSON.stringify({
      text: [...window.__cw.transcript.rows].map((r) => r.text),
      corrected: [...text.querySelectorAll('.rev')].map((e) => `${e.textContent} ${e.title}`),
      calls: [...document.getElementById('calls-list').children].map((c) => c.textContent),
      error: document.getElementById('error-banner').hidden ? '' : document.getElementById('error-banner').innerText,
    });
  }, config);
}

try {
  // ---- the file of the page: the settings say how many callsigns and from which days, in Polish and in English ----
  const lines = fs.readFileSync(path.join(root, 'databases/active-calls.txt'), 'utf8').split('\n');
  const count = lines.filter((l) => l && !/^[#*]/.test(l)).length;
  for (const lang of ['en', 'pl']) {
    const real = await open(undefined, { lang });
    const said = await line(real.page);
    const want = fill(STRINGS[lang][many ? 'active_calls' : 'active_calls_one'], count, '2026-10-15 – 2026-11-25');
    check(`${lang}: the settings say what is loaded`, said?.text === want && !said.warn && !said.wide, JSON.stringify(said));
    check(`${lang}: the file is fetched once`, real.asked.length === 1, String(real.asked.length));
    await real.close();
  }

  // ---- a list that knows the station of the clip, which the book does not ----
  const book = 'DL1XYZ\nW1AW\n';
  const LIST = '# Test, 1 May to 2 June 2026.\n* 1\nSP9ABC 40\n';
  const results = {};
  for (const [name, list] of Object.entries({ with: LIST, without: null, empty: '', cut: '* 1\nSP9ABC 4', page: '<!DOCTYPE html><title>404</title>', other: 'SP9ABC\nW1AW\n' })) {
    const p = await open(list, { book });
    const said = await line(p.page);
    const areas = {};
    for (const area of name === 'with' || name === 'without' ? ['ragchew', 'contest', 'dx', 'ragchew'] : ['ragchew']) areas[area] = await decode(p.page, area);
    if (name === 'with' || name === 'without') areas.all = await decode(p.page, 'ragchew', { mode: 'multi', max_channels: 4 });
    results[name] = { said, areas };
    await p.close();
  }
  const { with: a, without: b } = results;
  check('the station is read', b.areas.ragchew.includes('SP9ABC'), b.areas.ragchew);
  check('ordinary traffic: with the list its callsign is a known one', a.areas.ragchew.includes('SP9ABC ✓') && !b.areas.ragchew.includes('✓'), a.areas.ragchew);
  for (const area of ['contest', 'dx']) check(`${area}: the list changes nothing`, a.areas[area] === b.areas[area], `${a.areas[area]} ${b.areas[area]}`);
  check('many stations: the station is read', b.areas.all.includes('SP9ABC'), b.areas.all);
  check(`many stations: the list ${many ? 'makes its callsign a known one' : 'changes nothing'}`, many ? a.areas.all.includes('SP9ABC ✓') : a.areas.all === b.areas.all, `${a.areas.all} ${b.areas.all}`);
  check('a page without the file says nothing about it, and no error', b.said === null && b.areas.ragchew.includes('"error":""'), JSON.stringify(b.said));
  for (const name of ['empty', 'cut', 'page', 'other']) {
    const r = results[name];
    check(`a file that is no such list (${name}): as without it, and the settings say so`, r.areas.ragchew === b.areas.ragchew && r.said?.text === fill(STRINGS.en.active_calls_bad, 'active-calls.txt') && r.said.warn, JSON.stringify(r));
  }
  check('no page errors', errors.length === 0, errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close();
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
