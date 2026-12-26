// T13.8: the page in headless Chromium with a fake audio device that plays a keyed tone.
// usage: node tools/web/test-ui.mjs   (needs `tools/web/build.sh` first and Playwright for Node)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { keyedTone, wavBuffer } from './lib.mjs';
import { setMode, withSettings, openSettings, closeSettings, choose } from './ui.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'cw-ui-'));
// 3 s of silence first: the page needs time between the permission and the first audio block
const wav = path.join(tmp, 'cq-test.wav');
fs.writeFileSync(wav, wavBuffer(keyedTone(['CQ', 'TEST'], { leadS: 3, tailS: 3 }), 48000));

const server = await startServer({ root: path.join(root, 'web') });
const browser = await chromium.launch({
  args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', `--use-file-for-fake-audio-capture=${wav}%noloop`],
});
const page = await browser.newPage({ viewport: { width: 1100, height: 760 }, deviceScaleFactor: 1 });
const errors = [];
page.on('pageerror', (e) => errors.push(e.message));
page.on('console', (m) => {
  if (m.type() === 'error') errors.push(m.text());
});

try {
  await page.addInitScript(() => {
    try {
      localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
    } catch {}
  });
  await page.goto(server.url);
  check('title', (await page.title()) === 'Modern CW Decoder – free online Morse code decoder');
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  const loaded = await page.evaluate(() => window.__cw.loaded);
  check('model loaded', loaded.model === 'cw-v1-s-v7', `${loaded.ms} ms, simd ${loaded.simd}`);
  check('status shows the model', (await page.textContent('#status-model')).includes('cw-v1-s-v7'));

  // the required controls exist
  for (const id of ['device-select', 'run-btn', 'level-meter', 'clip-indicator', 'mode-select', 'freq-input', 'afc-check', 'decoded-text', 'clear-btn', 'copy-btn', 'download-btn', 'status', 'error-banner']) {
    check(`#${id} exists`, (await page.$(`#${id}`)) !== null);
  }
  check('decoded-text is a log', (await page.getAttribute('#decoded-text', 'role')) === 'log');
  check('the run button reads Start before the start', ((await page.textContent('#run-btn')).trim() === 'Start') && (await page.getAttribute('#run-btn', 'data-running')) === 'false');

  // Polish by default for a Polish browser language, English on request
  await withSettings(page, 'text', () => choose(page, '#lang-select', 'en'));
  check('English texts', (await page.textContent('#clear-btn')).trim() === 'Clear');
  await withSettings(page, 'text', () => choose(page, '#lang-select', 'pl'));
  check('Polish texts', (await page.textContent('#clear-btn')).trim() === 'Wyczyść');

  // run: single-signal mode tolerates a small frequency offset
  await setMode(page, 'single');
  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  check('running: the button reads Stop and is enabled', ((await page.textContent('#run-btn')).trim() === 'Stop') && !(await page.isDisabled('#run-btn')) && (await page.getAttribute('#run-btn', 'data-running')) === 'true');
  const ctx = await page.evaluate(() => ({ rate: window.__cw.ctx.sampleRate, state: window.__cw.ctx.state }));
  check('AudioContext at 48 kHz', ctx.rate === 48000 && ctx.state === 'running', JSON.stringify(ctx));
  await page.waitForFunction(() => document.getElementById('decoded-text').textContent.includes('CQ TEST'), null, { timeout: 25000 });
  const decoded = (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');
  check('decoded text contains CQ TEST', decoded.includes('CQ TEST'), JSON.stringify(decoded));
  const meter = await page.evaluate(() => window.__cw.stats);
  check('blocks were processed, none dropped', meter.calls > 10 && meter.dropped === 0, JSON.stringify(meter));
  const level = await page.getAttribute('#level-meter', 'aria-valuenow');
  check('level meter moved', Number(level) > -60 || (await page.evaluate(() => window.__cw.level)) > -60, `aria-valuenow ${level}`);
  check('no error banner', await page.isHidden('#error-banner'));
  const warn = await page.evaluate(() => document.getElementById('warning-banner').textContent);
  console.log('INFO warning banner:', JSON.stringify(warn));
  await page.screenshot({ path: path.join(tmp, 'running.png') });

  await page.click('#run-btn');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  check('stopped: the button reads Start again', ((await page.textContent('#run-btn')).trim() === 'Start') && !(await page.isDisabled('#run-btn')));

  // clear
  await page.click('#clear-btn');
  check('clear empties the text', (await page.textContent('#decoded-text')).trim() === '');

  // errors: no device
  await page.evaluate(() => {
    const sel = document.getElementById('device-select');
    const o = document.createElement('option');
    o.value = 'does-not-exist';
    o.textContent = 'ghost';
    sel.append(o);
    sel.value = 'does-not-exist';
  });
  await page.click('#run-btn');
  await page.waitForFunction(() => !document.getElementById('error-banner').hidden, null, { timeout: 15000 });
  const msg = await page.textContent('#error-banner');
  check('a missing device gives a readable error', msg.includes('ghost'), msg);
  check('back to idle after the error', (await page.evaluate(() => window.__cw.state)) === 'idle');
  check('no page errors', errors.length === 0, errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close();
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
console.log(`screenshots in ${tmp}`);
process.exit(failures === 0 ? 0 : 1);
