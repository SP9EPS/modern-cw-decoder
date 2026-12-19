// T13.11: work areas, context and profiles in the page; revisions in the transcript.
// usage: node tools/web/test-context.mjs
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample } from './lib.mjs';
import { setMode, withSettings, openSettings, closeSettings, choose } from './ui.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

const clip8k = readWav(fs.readFileSync(path.join(root, 'testdata/web/cq-sp9abc-8k.wav')));
const clip48k = upsample(clip8k.samples, clip8k.rate, 48000);
const server = await startServer({ root: path.join(root, 'web') });
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1100, height: 800 }, deviceScaleFactor: 1 });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
await page.route('**/clip48k.f32', (route) => route.fulfill({ body: Buffer.from(clip48k.buffer, clip48k.byteOffset, clip48k.byteLength), contentType: 'application/octet-stream' }));
// no service worker: it would answer the route above before Playwright sees the request
await page.addInitScript(() => {
  try {
    localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
  } catch {}
});
await page.goto(`${server.url}?nosw=1`);
await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
await withSettings(page, 'text', () => choose(page, '#lang-select', 'en'));

const feed = (config = { mode: 'fixed', freq_hz: 600 }) =>
  page.evaluate(async (cfg) => {
    const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
    const r = await window.__cwTest.feedPcm(samples, 48000, { config: cfg });
    return { stats: r.stats, state: window.__cw.state };
  }, config);
const text = async () => (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');

try {
  // work areas
  check('Ragchew is the default area', (await page.getAttribute('#ws-ragchew-btn', 'aria-pressed')) === 'true');
  await openSettings(page, 'context');
  const exchangeInRagchew = await page.isHidden('#exchange-field');
  await closeSettings(page);
  check('exchange and DX fields hidden in Ragchew', exchangeInRagchew && (await page.isHidden('#dxcall-field')));
  await page.click('#ws-contest-btn');
  await openSettings(page, 'context');
  const exchangeInContest = await page.isVisible('#exchange-field');
  await closeSettings(page);
  check('Contest shows the exchange field', exchangeInContest && (await page.isHidden('#dxcall-field')));
  check('only Contest is pressed', (await page.getAttribute('#ws-contest-btn', 'aria-pressed')) === 'true' && (await page.getAttribute('#ws-ragchew-btn', 'aria-pressed')) === 'false');
  await page.click('#ws-dx-btn');
  await openSettings(page, 'context');
  const exchangeInDx = await page.isHidden('#exchange-field');
  await closeSettings(page);
  check('DX shows the callsign field', (await page.isVisible('#dxcall-field')) && exchangeInDx);

  // the configuration the page builds for each area
  const cfg = async () => page.evaluate(() => {
    const sel = (id) => document.getElementById(id);
    return JSON.stringify({ ws: window.__cw.ws, ctx: sel('context-check').checked });
  });
  console.log('INFO', await cfg());

  // context on, Ragchew: loaded on demand, decoding with context
  await page.click('#ws-ragchew-btn');
  await withSettings(page, 'context', () => page.check('#context-check'));
  const r1 = await feed();
  check('Ragchew with context: SP9ABC decoded', (await text()).includes('SP9ABC'), JSON.stringify(await text()));
  check('context data was loaded (note in the page)', (await page.textContent('#context-note')).includes('language model loaded'), await page.textContent('#context-note'));
  check('the bundled callsign book is used', (await page.textContent('#context-note')).includes('bundled'));
  check('no error, idle again', (await page.isHidden('#error-banner')) && r1.state === 'idle');

  // Contest with the zone exchange (needs cty.dat), then DX with a callsign
  await page.click('#clear-btn');
  await page.click('#ws-contest-btn');
  await withSettings(page, 'context', () => page.selectOption('#exchange-select', 'RstZone'));
  await feed();
  check('Contest (zone): runs and decodes', (await text()).includes('SP9ABC') && (await page.isHidden('#error-banner')), await text());
  await page.click('#clear-btn');
  await page.click('#ws-dx-btn');
  await page.fill('#dx-call-input', 'sp9abc');
  await page.dispatchEvent('#dx-call-input', 'change');
  await feed();
  check('DX with a callsign: runs and decodes', (await text()).includes('SP9ABC') && (await page.isHidden('#error-banner')), await text());

  // a callsign that is not one: the session is refused with a readable error
  await page.click('#clear-btn');
  await page.fill('#dx-call-input', 'x');
  await page.dispatchEvent('#dx-call-input', 'change');
  const bad = await page.evaluate(async () => {
    const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
    try {
      await window.__cwTest.feedPcm(samples.subarray(0, 48000), 48000, { config: { mode: 'fixed', freq_hz: 600 } });
      return 'started';
    } catch (e) {
      return String(e.message);
    }
  });
  check('a bad DX callsign is refused', bad !== 'started' && bad.includes('profile'), bad);
  check('the page is idle again after the refused start', (await page.evaluate(() => window.__cw.state)) === 'idle');
  await page.fill('#dx-call-input', '');

  // an own MASTER.SCP file
  const before = await page.textContent('#context-note');
  await withSettings(page, 'context', () => page.setInputFiles('#scp-file', { name: 'my.scp', mimeType: 'text/plain', buffer: Buffer.from('SP9ABC\nDL1XYZ\n') }));
  await page.waitForFunction(() => document.getElementById('context-note').textContent.includes('my.scp'));
  check('own callsign file is announced', (await page.textContent('#context-note')).includes('my.scp'), before);

  // revisions: the DOM logic with a revision made from the real row
  await page.click('#ws-ragchew-btn');
  await page.click('#clear-btn');
  await withSettings(page, 'context', () => page.uncheck('#context-check'));
  await feed();
  const applied = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const raw = row.chars.map((c) => c.raw).join('');
    const t0 = row.chars[0].time;
    const t1 = row.chars[row.chars.length - 1].time;
    const ctx = raw.replace('SP9ABC', 'SP9A8C');
    const ok = tr.applyRevision({ channel: row.channel, t_start: t0, t_end: t1, raw, ctx, alternatives: [] }, 'revised fragment');
    const marked = [...row.body.querySelectorAll('.rev')].map((s) => `${s.textContent}:${s.title}`);
    return { ok, text: row.text, marked, count: marked.length };
  });
  check('a revision replaces the text', applied.ok && applied.text.includes('SP9A8C'), JSON.stringify(applied));
  check("changed characters are marked with the raw text", applied.count === 1 && applied.marked.every((m) => m.includes('B')), JSON.stringify(applied.marked));
  // a revision that does not match what is on the page is ignored
  const ignored = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const row = tr.rows[0];
    const before = row.text;
    const ok = tr.applyRevision({ channel: row.channel, t_start: 0, t_end: 1e9, raw: 'SOMETHING ELSE', ctx: 'SOMETHING ELSE!', alternatives: [] });
    return { ok, same: before === row.text };
  });
  check('a revision of other text is ignored', !ignored.ok && ignored.same);
  await page.screenshot({ path: '/tmp/cw-context.png' });
  check('no page errors', errors.length === 0, errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close();
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
