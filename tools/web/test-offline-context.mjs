// T67.39: the files of the context and of the second opinion when there is no network. What the page could not read is never kept as the choice of the
// person: the text goes on without it, a sentence says so, and it is asked for again when the network is back. And they are stored with the page, so that
// this happens only when the browser has lost them. The page is a copy, as in test-pwa.
// usage: node tools/web/test-offline-context.mjs   (needs `tools/web/build.sh` first)
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample } from './lib.mjs';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
let failures = 0;
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
  if (!ok) failures++;
};

const site = fs.mkdtempSync(path.join(os.tmpdir(), 'cw-offline-'));
for (const f of fs.readdirSync(path.join(root, 'web'))) if (f !== 'dist') fs.cpSync(path.join(root, 'web', f), path.join(site, f), { recursive: true });
fs.mkdirSync(path.join(site, 'dist'));
for (const d of ['pkg', 'pkg-simd', 'models', 'data', 'contests']) if (fs.existsSync(path.join(root, 'web/dist', d))) fs.symlinkSync(path.join(root, 'web/dist', d), path.join(site, 'dist', d), 'junction');
const buildId = fs.readFileSync(path.join(root, 'web/dist/build-id.js'), 'utf8');
const setBuild = (id, id2 = buildId) => fs.writeFileSync(path.join(site, 'dist/build-id.js'), id2.replace(/CW_BUILD = '[^']*'/, `CW_BUILD = '${id}'`));
setBuild('test-v1');

const clip = readWav(fs.readFileSync(path.join(root, 'testdata/web/scene-weak-8k.wav')));
const pcm = upsample(clip.samples, clip.rate, 48000);
// a little more noise (always the same), so that the second opinion has letters to correct
let seed = 1;
const noise = () => ((seed = (seed * 48271) % 2147483647) / 2147483647) * 2 - 1;
for (let i = 0; i < pcm.length; i++) pcm[i] += 0.06 * noise();
const clipBase64 = Buffer.from(pcm.buffer, pcm.byteOffset, pcm.byteLength).toString('base64');

let server = await startServer({ root: site });
const { port } = server;
const origin = `http://localhost:${port}`;
const browser = await chromium.launch();
const errors = [];

/** A visitor of their own: nothing stored. */
async function visitor() {
  const context = await browser.newContext({ viewport: { width: 1200, height: 760 } });
  await context.addInitScript(() => {
    localStorage.setItem('cw.setup', '1');
    localStorage.setItem('cw.lang', 'en');
  });
  const page = await context.newPage();
  page.on('pageerror', (e) => errors.push(e.message));
  return { context, page };
}
const loaded = (page) => page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 40000 });
const open = async (page) => {
  await page.goto(`${origin}/`);
  await loaded(page);
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null, null, { timeout: 40000 });
};
const offline = async ({ context }) => {
  // a connection without a request, as a browser opens them in advance: the server must not wait for it
  const idle = net.connect(port, '127.0.0.1');
  await new Promise((resolve) => idle.once('connect', resolve));
  idle.on('error', () => {});
  await server.close();
  await context.setOffline(true);
};
const online = async ({ context }) => {
  server = await startServer({ root: site, port });
  await context.setOffline(false);
};
// The readings are made in the decoder worker: one of their own worker that comes too late for the stream is left out (T67.33e), and at full speed the load of
// the machine decides which. `elsewhere`: made there all the same, for a check that compares no text.
const decode = (page, elsewhere = false) =>
  page.evaluate(async ([b64, elsewhere]) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    window.__cw.transcript.clear();
    await window.__cwTest.feedPcm(new Float32Array(bytes.buffer), 48000, { elsewhere });
    const $ = (id) => document.getElementById(id);
    return {
      text: window.__cw.transcript.rows.map((r) => r.text).join('|').trim(),
      corrected: document.querySelectorAll('#decoded-text .rev').length,
      second: document.querySelectorAll('#decoded-text [title^="second opinion"]').length,
      on: $('context-check').checked && $('second-check').checked,
      place: !!window.__cw.secondPlace?.on,
      kept: Object.entries(localStorage).filter(([k, v]) => /context|second/.test(k) && v === '0').map(([k]) => k).join(),
      error: $('error-banner').hidden ? '' : $('error-banner').innerText,
      note: $('second-note').textContent,
      main: $('context-note').textContent,
      marks: [...document.querySelectorAll('#decoded-text .rev')].map((e) => `${e.textContent} ${e.title}`).join('|'),
    };
  }, [clipBase64, elsewhere]);
const corrected = (r) => r.corrected > 0 && r.second > 0;
const show = (r) => JSON.stringify({ ...r, marks: undefined, text: r.text.slice(0, 60), error: r.error.slice(0, 60), note: r.note.slice(0, 60) });
const CONTEXT_FILES = ['models/lm-v1.json', 'models/lm-ragchew-open-v2.json', 'data/scowl-60.txt', 'data/cw-abbrev.txt', 'data/MASTER.SCP', 'data/active-calls.txt'];
/** The browser has lost the files of the context (or never got them), whatever the installation stores. */
const forget = (page) =>
  page.evaluate(async (files) => {
    for (const name of await caches.keys()) {
      const cache = await caches.open(name);
      for (const f of files) await cache.delete(`dist/${f}`);
    }
  }, CONTEXT_FILES);
const update = async (page, id, build) => {
  setBuild(id, build);
  await page.evaluate(async () => (await navigator.serviceWorker.getRegistration()).update());
  await page.waitForFunction(() => !document.getElementById('update-banner').hidden, null, { timeout: 40000 });
  await Promise.all([page.waitForEvent('load'), page.click('#update-btn')]);
  await loaded(page);
};

const page_ready = (page) => page.evaluate(() => window.__cw.offlineReady || document.getElementById('status-offline').textContent !== '');
const ready = (page) => page.waitForFunction(() => window.__cw.offlineReady && document.getElementById('status-offline').textContent !== '', null, { timeout: 40000 }).then(() => true, () => false);

try {
  // ---- (a) no network and no files: a sentence, nothing kept, and everything back at the next start ----
  const a = await visitor();
  await open(a.page);
  const reference = await decode(a.page);
  check('online: letters are corrected, some by the second opinion', corrected(reference), show(reference));
  for (const when of ['a visit', 'an update']) {
    if (when === 'an update') await update(a.page, 'test-v2');
    await forget(a.page);
    await offline(a);
    await a.page.reload();
    await loaded(a.page);
    const without = await decode(a.page);
    check(`offline after ${when}, without the files: the text is read`, without.text.length > 20 && without.corrected === 0, show(without));
    check(`offline after ${when}: the page says it in words, and why the second opinion is off`, without.error.includes('the page tries again by itself') && without.note.includes('tries again by itself'), show(without));
    check(`offline after ${when}: no name of a file and no English reason in the sentence (B17)`, !/lm-v1|models|fetch|\{\}/i.test(without.error), without.error);
    check(`offline after ${when}: the main switch has the same note as the ones under it (B18)`, without.main !== '' && without.main === without.note, `${without.main} | ${without.note}`);
    const unticked = await a.page.evaluate(() => {
      const box = document.getElementById('context-check');
      const flip = (on) => { box.checked = on; box.dispatchEvent(new Event('change', { bubbles: true })); };
      flip(false);
      const main = document.getElementById('context-note').textContent;
      flip(true);
      return main;
    });
    check(`offline after ${when}: with the switch off the note goes at once`, unticked === '', unticked);
    check(`offline after ${when}: the page does not say that it is ready to work offline`, !(await page_ready(a.page)));
    check(`offline after ${when}: the switches stay as the person left them, nothing is stored`, without.on && without.kept === '', show(without));
    await online(a);
    check(`online again after ${when}: the files are fetched and the page says that it is ready`, await ready(a.page));
    const back = await decode(a.page);
    check(`online again after ${when}: the next start has the context and the second opinion`, corrected(back) && back.text === reference.text, show(back));
    check(`online again after ${when}: the sentence is gone`, back.error === '' && !back.note.includes('tries again') && !back.main.includes('tries again'), show(back));
  }

  // ---- (a) the network comes back while a recording plays: the running session gets the context by itself ----
  await forget(a.page);
  await offline(a);
  await a.page.reload();
  await loaded(a.page);
  await a.page.locator('#open-wav-input').setInputFiles(path.join(root, 'testdata/web/scene-weak-8k.wav'));
  await a.page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.contextFailed, null, { timeout: 40000 });
  check('a session that started without the network runs without the context', await a.page.evaluate(() => window.__cw.sessionContext === ''));
  await online(a);
  const came = await a.page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.sessionContext.includes('true') && !window.__cw.contextFailed, null, { timeout: 8000 }).then(() => true, () => false);
  check('the network is back: the running session takes the context and the second opinion, the sentence goes', came && (await a.page.evaluate(() => document.getElementById('error-banner').hidden)));
  await a.context.close();

  // ---- (a) one file of the others is lost: it is asked for again too, and never kept as a choice ----
  const b = await visitor();
  await b.page.goto(`${origin}/?nosw=1`);
  await loaded(b.page);
  for (const f of CONTEXT_FILES) {
    const url = `**/${f}`;
    await b.page.reload();
    await loaded(b.page);
    await b.context.route(url, (route) => route.abort());
    const without = await decode(b.page);
    const missing = await b.page.evaluate(() => window.__cw.contextMissing);
    await b.context.unroute(url);
    const again = await decode(b.page);
    const state = await b.page.evaluate(() => ({ missing: window.__cw.contextMissing, files: window.__cw.rollingFiles, second: window.__cw.secondFile }));
    check(`${f} is lost once: known as lost, nothing stored, there at the next start`, missing === 1 && without.on && without.kept === '' && state.missing === 0 && state.files.lm && state.files.words && state.second && again.text === reference.text, JSON.stringify({ missing, state, same: again.text === reference.text }));
  }
  await b.context.close();

  // ---- (b) the files are stored with the page: the first decoding of all without the network ----
  const same = (x, y) => x.text === y.text && x.marks === y.marks && corrected(x);
  const c = await visitor();
  const fetched = [];
  c.context.on('request', (r) => {
    const f = CONTEXT_FILES.find((name) => r.url().endsWith(name));
    if (f && !(r.serviceWorker() === null && r.frame())) fetched.push(f);
  });
  setBuild('test-v3');
  await open(c.page);
  check('a first visit: the page says that it is ready to work offline', await ready(c.page));
  check('and the files of the context were fetched for it, each once', fetched.slice().sort().join() === CONTEXT_FILES.slice().sort().join(), fetched.join());
  await offline(c);
  await c.page.reload();
  await loaded(c.page);
  check('offline after the first visit: the page still says it', await ready(c.page));
  const first = await decode(c.page);
  check('offline after the first visit, nothing decoded before: the text and its corrections are those of online', same(first, reference) && first.error === '', show(first));
  const apart = await decode(c.page, true);
  check('offline after the first visit: the worker of the second opinion starts and reads too', apart.place && corrected(apart) && apart.error === '', show(apart));
  await online(c);

  // ---- (b) an update takes what has not changed from the older cache ----
  fetched.length = 0;
  await update(c.page, 'test-v4');
  check('an update without a change in them fetches none of the files again', (await ready(c.page)) && fetched.length === 0, fetched.join());
  await offline(c);
  await c.page.reload();
  await loaded(c.page);
  const second = await decode(c.page);
  check('offline right after the update: the text and its corrections are those of online', same(second, reference) && second.error === '', show(second));
  await online(c);
  // the build says that one file is another now
  await update(c.page, 'test-v5', buildId.replace(/("dist\/data\/MASTER\.SCP": ")[0-9a-f]{64}/, `$1${'0'.repeat(64)}`));
  check('an update with one changed file fetches that one', (await ready(c.page)) && fetched.join() === 'data/MASTER.SCP', fetched.join());
  await c.context.close();
  check('no page errors', errors.length === 0, errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
} finally {
  await browser.close();
  await server.close().catch(() => {});
  fs.rmSync(site, { recursive: true, force: true });
}
console.log(failures === 0 ? 'ALL PASS' : `${failures} FAILED`);
process.exit(failures === 0 ? 0 : 1);
