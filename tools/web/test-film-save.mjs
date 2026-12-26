// FUNC5.2: the recording of a film (web/film-save.js) in Chromium: the trial page of tools/web/film-check.mjs from the disk and from a server.
// It measures times, so tools/web/test-all.sh runs it alone. The thresholds: docs/QUESTIONS.md, "2026-12-23 — FUNC5.2".
// usage: node tools/web/test-film-save.mjs [DIR]   (needs no build of the page; DIR keeps the recordings)
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';
import { checkPage, measure } from './film-check.mjs';
import { filmFormat } from '../../web/film-save.js';

let failed = 0;
const check = (name, ok, more = '') => { console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ` ${more}`}`); if (!ok) failed++; };

check('MP4 with H.264 and AAC is wanted most', filmFormat(() => true).type === 'video/mp4;codecs=avc1.640028,mp4a.40.2' && filmFormat(() => true).ext === 'mp4');
check('a browser with WebM only gives WebM', filmFormat((t) => t.includes('webm')).type === 'video/webm;codecs=vp9,opus' && filmFormat((t) => t.includes('webm')).ext === 'webm');
check('a browser that records nothing has no format', filmFormat(() => false) === null);

const keep = process.argv[2];
const dir = keep ?? fs.mkdtempSync(path.join(os.tmpdir(), 'film-save-'));
const html = checkPage();
// the same page in a browser without MP4 (Firefox)
const htmlWebm = html.replace(/  'video\/mp4[^\n]*\n/g, '');
const file = path.join(dir, 'check.html');
fs.writeFileSync(file, html);
const server = http.createServer((q, r) => { r.setHeader('content-type', 'text/html; charset=utf-8'); r.end(q.url === '/webm' ? htmlWebm : html); }).listen(0, '127.0.0.1');
await new Promise((r) => server.once('listening', r));
let ffmpeg = true;
try { execFileSync('ffmpeg', ['-version'], { stdio: 'ignore' }); execFileSync('ffprobe', ['-version'], { stdio: 'ignore' }); } catch { ffmpeg = false; console.log('SKIP the recordings are not measured: no ffmpeg'); }

const { chromium } = createRequire(import.meta.url)('playwright');
const browser = await chromium.launch();
try {
  for (const [where, url] of [['dysk', pathToFileURL(file).href], ['serwer', `http://127.0.0.1:${server.address().port}/`], ['WebM', `http://127.0.0.1:${server.address().port}/webm`]]) {
    const webm = where === 'WebM';
    const page = await browser.newPage({ viewport: { width: 1000, height: 900 } });
    const asked = [];
    const errors = [];
    page.on('request', (r) => { if (!/^(data|blob):/.test(r.url()) && !r.url().endsWith('favicon.ico')) asked.push(r.url()); });
    page.on('pageerror', (e) => errors.push(e.message));
    await page.goto(url);
    await page.waitForFunction(() => window.ready);
    check(`${where}: the page tells of WebM before the recording`, await page.isVisible('#webm') === webm);
    await page.click('#go-pomiar');
    await page.waitForSelector('#out-pomiar .save', { timeout: 40000 }).catch(() => {});
    const said = await page.textContent('#out-pomiar');
    const [download] = await Promise.all([page.waitForEvent('download', { timeout: 5000 }), page.click('#out-pomiar .save')]);
    const saved = path.join(dir, download.suggestedFilename());
    await download.saveAs(saved);
    check(`${where}: a file is saved under a name of its own`, fs.statSync(saved).size > 1e5 && download.suggestedFilename().endsWith(webm ? '-serwer.webm' : `-${where}.mp4`), said);
    check(`${where}: nothing but the page is asked for`, asked.length === 1 && errors.length === 0, JSON.stringify([asked, errors]));
    if (ffmpeg) {
      const m = measure(saved);
      console.log(JSON.stringify(m), said.slice(0, 120));
      check(`${where}: at least 95 % of the frames are in the file`, m.frames >= 285, `${m.frames} of ${m.of}`);
      check(`${where}: sound and picture at most 50 ms apart`, m.worst_ms <= 50, `${m.offsets_ms}`);
    }
    if (where === 'dysk') {
      // a page that goes out of view: no film, and the next recording can start
      const hide = (on) => page.evaluate((h) => { Object.defineProperty(document, 'hidden', { configurable: true, get: () => h }); document.dispatchEvent(new Event('visibilitychange')); }, on);
      await page.click('#go-pomiar');
      await page.waitForTimeout(1000);
      await hide(true);
      await page.waitForFunction(() => !document.getElementById('go-pomiar').disabled, null, { timeout: 5000 });
      check('a hidden page breaks the recording off and leaves no file', (await page.textContent('#out-pomiar')).startsWith('Przerwane') && (await page.locator('#out-pomiar .save').count()) === 0);
      await hide(false);
      const stopped = await page.evaluate(async () => {
        const stop = new AbortController();
        setTimeout(() => stop.abort(), 700);
        const c = document.getElementById('c');
        return window.save.recordFilm({ canvas: c, draw: (t) => c.getContext('2d').fillRect(t, 0, 1, 1), samples: new Float32Array(8000), rate: 8000, duration: 5, fps: 30, signal: stop.signal }).then(() => 'ended', (e) => e.name);
      });
      check('a recording can be stopped', stopped === 'AbortError', stopped);
    }
    await page.close();
  }
} finally {
  await browser.close();
  server.close();
  if (!keep) fs.rmSync(dir, { recursive: true, force: true });
}
if (failed) { console.log('failed'); process.exit(1); }
