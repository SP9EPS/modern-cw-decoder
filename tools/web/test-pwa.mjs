// T13.12: the page as a PWA on http://localhost: manifest, service worker, offline use, update.
// A copy of web/ is served (so the build id can be changed); web/dist is linked, not copied.
// usage: node tools/web/test-pwa.mjs   (needs `tools/web/build.sh` first)
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample } from './lib.mjs';
import { setMode, withSettings, openSettings, closeSettings, choose } from './ui.mjs';
import { tempDir } from './tmp.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

// ---- a servable copy of web/ ----
const site = tempDir('cw-pwa-');
for (const f of fs.readdirSync(path.join(root, 'web'))) {
  if (f === 'dist') continue;
  fs.cpSync(path.join(root, 'web', f), path.join(site, f), { recursive: true });
}
fs.mkdirSync(path.join(site, 'dist'));
for (const d of ['pkg', 'pkg-simd', 'models', 'data']) {
  if (fs.existsSync(path.join(root, 'web/dist', d))) fs.symlinkSync(path.join(root, 'web/dist', d), path.join(site, 'dist', d), 'junction'); // a junction needs no admin rights on Windows; the type is ignored elsewhere
}
// the model named by tools/web/build.sh (the only place that names it)
const model = /self\.CW_MODEL = '([^']+)'/.exec(fs.readFileSync(path.join(root, 'web/dist/build-id.js'), 'utf8'))[1];
const setBuild = (id) =>
  fs.writeFileSync(path.join(site, 'dist/build-id.js'), `self.CW_BUILD = '${id}';\nself.CW_MODEL = '${model}';\n`);
setBuild('test-v1');

const clip8k = readWav(fs.readFileSync(path.join(root, 'testdata/web/cq-sp9abc-8k.wav')));
const clip48k = upsample(clip8k.samples, clip8k.rate, 48000);

let server = await startServer({ root: site });
const port = server.port;
const origin = `http://localhost:${port}`;
const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 1100, height: 760 }, deviceScaleFactor: 1 });
const page = await context.newPage();
const errors = [];
const foreign = [];
const fromSw = [];
page.on('pageerror', (e) => errors.push(e.message));
context.on('request', (r) => {
  const u = new URL(r.url());
  if (u.origin !== origin && u.protocol.startsWith('http')) foreign.push(r.url());
});
context.on('response', (r) => {
  if (r.fromServiceWorker()) fromSw.push(r.url());
});
const clipBase64 = Buffer.from(clip48k.buffer, clip48k.byteOffset, clip48k.byteLength).toString('base64');

const cacheNames = () => page.evaluate(async () => (await caches.keys()).sort());
const cacheSize = (name) => page.evaluate(async (n) => (await (await caches.open(n)).keys()).length, name);

try {
  // ---- manifest and icons ----
  await page.addInitScript(() => {
    try {
      localStorage.setItem('cw.setup', '1'); // no first-run tutorial in front of the page
    } catch {}
  });
  await page.goto(`${origin}/`);
  const manifestHref = await page.getAttribute('link[rel="manifest"]', 'href');
  check('page links a manifest', manifestHref === 'manifest.webmanifest');
  const manifest = await page.evaluate(async () => (await fetch('manifest.webmanifest')).json());
  check('manifest: name, standalone, start_url, colours', manifest.name === 'Modern CW Decoder' && manifest.display === 'standalone' && manifest.start_url === './' && /^#[0-9a-f]{6}$/i.test(manifest.theme_color), JSON.stringify(manifest).slice(0, 120));
  for (const icon of manifest.icons) {
    const r = await page.evaluate(async (src) => {
      const res = await fetch(src);
      return { ok: res.ok, type: res.headers.get('content-type'), bytes: (await res.arrayBuffer()).byteLength };
    }, icon.src);
    check(`icon ${icon.src} is served as ${icon.type}`, r.ok && r.type.startsWith(icon.type) && r.bytes > 200, JSON.stringify(r));
  }
  const png = fs.readFileSync(path.join(root, 'web/icon-512.png'));
  check('icon-512.png is 512x512', png.readUInt32BE(16) === 512 && png.readUInt32BE(20) === 512);

  // ---- the service worker installs and fills its cache ----
  await page.evaluate(() => navigator.serviceWorker.ready);
  await page.waitForFunction(async () => (await caches.keys()).includes('cw-test-v1'), null, { timeout: 30000 });
  await page.waitForFunction(async () => (await (await caches.open('cw-test-v1')).keys()).length >= 18, null, { timeout: 30000 });
  check('cache named after the build', (await cacheNames()).join() === 'cw-test-v1', (await cacheNames()).join());
  const entries = await page.evaluate(async () => (await (await caches.open('cw-test-v1')).keys()).map((r) => new URL(r.url).pathname));
  check('the wasm, the glue and the model are in the cache', ['/dist/pkg-simd/cw_web_bg.wasm', '/dist/pkg-simd/cw_web.js', '/dist/models/cw-v1-s-v7/model-stream.onnx', '/dist/models/cw-v1-s-v7/model.json', '/app.js', '/index.html'].every((p) => entries.includes(p)), `${entries.length} entries`);
  await page.waitForFunction(() => window.__cw && window.__cw.offlineReady, null, { timeout: 15000 });
  await withSettings(page, 'text', () => choose(page, '#lang-select', 'en'));
  check('the page says it is ready for offline use', (await page.textContent('#status-offline')).includes('offline'));

  // ---- offline: the server is gone, the network is off; straight after the first visit, without a second one that would fill the cache (FUNC7.9) ----
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null);
  await server.close();
  await context.setOffline(true);
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('offline: the page and the model load', (await page.title()) === 'Modern CW Decoder – free online Morse code decoder' && (await page.evaluate(() => window.__cw.loaded.model)) === 'cw-v1-s-v7');
  await page.evaluate(async (b64) => {
    // the clip is handed over inline: with the server gone there is nothing to fetch it from
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const samples = new Float32Array(bytes.buffer);
    await window.__cwTest.feedPcm(samples, 48000, { config: { mode: 'fixed', freq_hz: 600 } });
  }, clipBase64);
  const text = (await page.textContent('#decoded-text')).replace(/\s+/g, ' ');
  check('offline: SP9ABC is decoded', text.includes('SP9ABC'), JSON.stringify(text));
  check('offline: the files came from the service worker', fromSw.some((u) => u.endsWith('.wasm')) && fromSw.some((u) => u.endsWith('model-stream.onnx')), `${fromSw.length} responses`);
  await page.screenshot({ path: path.join(site, 'offline.png') });

  // ---- a new build: installed next to the old one, taken over on request ----
  const second = await context.newPage(); // T67.51: another tab of the same page
  await context.setOffline(false);
  server = await startServer({ root: site, port });
  await second.goto(`${origin}/`);
  await second.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  setBuild('test-v2');
  fs.appendFileSync(path.join(site, 'style.css'), '\n/* build v2 */\n');
  await page.evaluate(async () => (await navigator.serviceWorker.getRegistration()).update());
  await page.waitForFunction(() => !document.getElementById('update-banner').hidden, null, { timeout: 30000 });
  check('an update is announced', true);
  check('old and new caches exist side by side', (await cacheNames()).join() === 'cw-test-v1,cw-test-v2', (await cacheNames()).join());
  const stillOld = await page.evaluate(async () => (await (await fetch('/style.css')).text()).includes('build v2'));
  check('until the update is accepted the old files are used', !stillOld);
  await Promise.all([page.waitForEvent('load'), page.click('#update-btn')]);
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await page.waitForFunction(async () => (await caches.keys()).join() === 'cw-test-v2', null, { timeout: 15000 });
  check('after the update only the new cache is left', (await cacheNames()).join() === 'cw-test-v2');
  const nowNew = await page.evaluate(async () => (await (await fetch('/style.css')).text()).includes('build v2'));
  check('the new files are used', nowNew);
  // the second tab still has the old page; its button waited for ever for a change that had happened already (T67.51)
  const again = second.waitForEvent('load', { timeout: 10000 }).then(() => true, () => false);
  await second.click('#update-btn');
  check('the button of a second tab gives it the new page too', await again);
  await second.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('where no update is offered any more', await second.isHidden('#update-banner'));
  check('nothing was requested from another origin', foreign.length === 0, foreign.join(' '));
  check('no page errors', errors.length === 0, errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close().catch(() => {});
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
