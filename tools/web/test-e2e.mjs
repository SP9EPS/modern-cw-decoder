// T13.10: end-to-end tests of the page.
//   E2E-1  deterministic: `window.__cwTest.feedPcm` feeds a recorded simulation (no audio device)
//   E2E-2  Chromium's fake audio device plays the same clip (microphone path, worklet, pool)
// Both must show SP9ABC in the text. usage: node tools/web/test-e2e.mjs
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample, wavBuffer } from './lib.mjs';
import { setMode, withSettings, openSettings, closeSettings } from './ui.mjs';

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
const WANT = 'CQ CQ DE SP9ABC SP9ABC K';
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'cw-e2e-'));
const server = await startServer({ root: path.join(root, 'web') });

async function openPage(browser) {
  const page = await browser.newPage({ viewport: { width: 1100, height: 760 }, deviceScaleFactor: 1 });
  page.errors = [];
  page.on('pageerror', (e) => page.errors.push(e.message));
  page.on('console', (m) => {
    if (m.type() === 'error') page.errors.push(m.text());
  });
  // the clip reaches the page as bytes, not as a huge JSON array
  await page.route('**/clip48k.f32', (route) => route.fulfill({ body: Buffer.from(clip48k.buffer, clip48k.byteOffset, clip48k.byteLength), contentType: 'application/octet-stream' }));
  // no service worker: it would answer the route below before Playwright sees the request
  await page.addInitScript(() => {
    try {
      localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
    } catch {}
  });
  await page.goto(`${server.url}?nosw=1`);
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  return page;
}

// ---- E2E-1 ----
{
  const browser = await chromium.launch();
  try {
    const page = await openPage(browser);
    const r = await page.evaluate(async () => {
      const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
      return window.__cwTest.feedPcm(samples, 48000, { config: { mode: 'fixed', freq_hz: 600 } });
    });
    const text = (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');
    check('E2E-1: SP9ABC in the text', text.includes('SP9ABC'), JSON.stringify(text));
    check('E2E-1: the whole text', text.includes(WANT), JSON.stringify(text));
    check('E2E-1: no block dropped', r.stats.dropped === 0, JSON.stringify(r.stats));
    check('E2E-1: back to idle', (await page.evaluate(() => window.__cw.state)) === 'idle');
    check('E2E-1: no page errors', page.errors.length === 0, page.errors.join(' | '));
    // the same clip again gives the same text (deterministic)
    const first = await page.evaluate(() => window.__cwTest.text());
    await page.click('#clear-btn');
    await page.evaluate(async () => {
      const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
      await window.__cwTest.feedPcm(samples, 48000, { config: { mode: 'fixed', freq_hz: 600 } });
    });
    const second = await page.evaluate(() => window.__cwTest.text());
    check('E2E-1: a second run gives the same text', first === second && first.length > 0, JSON.stringify(second));
    // the multi-signal mode and context run too (not the text, the plumbing)
    await page.click('#clear-btn');
    await page.evaluate(async () => {
      const samples = new Float32Array(await (await fetch('/clip48k.f32')).arrayBuffer());
      await window.__cwTest.feedPcm(samples, 48000, { config: { mode: 'multi', max_channels: 4 } });
    });
    const multi = (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');
    check('E2E-1: multi mode finds the signal', multi.includes('SP9ABC'), JSON.stringify(multi));
  } catch (e) {
    check('E2E-1 ran to the end', false, String(e.stack || e));
  } finally {
    await browser.close();
  }
}

// ---- E2E-2 ----
{
  const wav = path.join(tmp, 'fake-input.wav');
  const padded = new Float32Array(48000 * 3 + clip48k.length + 48000 * 2);
  padded.set(clip48k, 48000 * 3);
  fs.writeFileSync(wav, wavBuffer(padded, 48000));
  const browser = await chromium.launch({
    args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', `--use-file-for-fake-audio-capture=${wav}%noloop`],
  });
  try {
    const page = await openPage(browser);
    await setMode(page, 'fixed');
    await page.click('#run-btn');
    await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
    await page.waitForFunction(() => document.getElementById('decoded-text').textContent.includes('SP9ABC'), null, { timeout: 40000 });
    const text = (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');
    check('E2E-2: SP9ABC from the fake device', text.includes('SP9ABC'), JSON.stringify(text));
    await page.screenshot({ path: path.join(tmp, 'e2e2.png') });
    await page.click('#run-btn');
    await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
    const stats = await page.evaluate(() => window.__cw.stats);
    check('E2E-2: no block dropped', stats.dropped === 0, JSON.stringify(stats));
    check('E2E-2: no page errors', page.errors.length === 0, page.errors.join(' | '));
  } catch (e) {
    check('E2E-2 ran to the end', false, String(e.stack || e));
  } finally {
    await browser.close();
  }
}

await server.close();
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
