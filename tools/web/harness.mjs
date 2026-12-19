// Shared set-up of the browser tests: server, Chromium, a page with the synthetic clips of
// testdata/web available to `feed`, PASS/FAIL checks and screenshots.
// Screenshots: `page.shot(file)` writes a PNG only when a directory is given (`start(title, { shotsDir })`, or the
// environment variable WEB_SHOTS_DIR, relative to the repository root or absolute). Normal test runs give none and
// save nothing; the page is still captured, so the checks see the same page as before.
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample } from './lib.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
export const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

const CLIPS = {
  cq: 'cq-sp9abc-8k.wav',
  ragchew: 'scene-ragchew-8k.wav',
  contest: 'scene-contest-8k.wav',
  dx: 'scene-dx-8k.wav',
  weak: 'scene-weak-8k.wav',
  snpnocall: 'scene-snp-nocall-8k.wav',
  snpnocalltu: 'scene-snp-nocall-tu-8k.wav',
  dxup: 'scene-dxup-8k.wav',
};

/** Starts the server and the browser; `open()` gives a fresh page (a new browser context). */
export async function start(title, { fakeAudio = false, shotsDir = process.env.WEB_SHOTS_DIR || '', rig = null, audioFile = '' } = {}) {
  let failures = 0;
  const check = (name, ok, detail = '') => {
    console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
    if (!ok) failures++;
  };
  // '' = save no screenshots (the normal test run)
  const outDir = shotsDir ? path.resolve(root, shotsDir) : '';
  const server = await startServer({ root: path.join(root, 'web'), rig });
  // fakeAudio: Chromium's fake microphone (a beep) and no permission window
  // audioFile: a WAV that the fake microphone plays in a loop instead of its beep (the screenshots of a live input with a synthetic scene)
  const browser = await chromium.launch(fakeAudio || audioFile ? { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', ...(audioFile ? [`--use-file-for-fake-audio-capture=${path.resolve(root, audioFile)}`] : [])] } : {});
  const clips = {};
  for (const [k, f] of Object.entries(CLIPS)) {
    const w = readWav(fs.readFileSync(path.join(root, 'testdata/web', f)));
    clips[k] = upsample(w.samples, w.rate, 48000);
  }

  async function open({ width = 1200, height = 700, lang = 'pl', theme = 'dark', init, search = '?nosw=1', permissions, tutorial = false, defaults = false, panelsDefault = false, touch = false, scale = 1 } = {}) {
    // `touch`: a finger screen (`(pointer: coarse)` is true there), as a tablet or phone
    const ctx = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, permissions, hasTouch: touch, isMobile: false });
    if (init) await ctx.addInitScript(init);
    // keep the language of the test whatever the browser says
    await ctx.addInitScript(([l, th, tut, def, pd]) => {
      try {
        if (!localStorage.getItem('cw.lang')) localStorage.setItem('cw.lang', l);
        if (!localStorage.getItem('cw.theme')) localStorage.setItem('cw.theme', th);
        if (!tut && !localStorage.getItem('cw.setup')) localStorage.setItem('cw.setup', '1');
        // the page decodes with context unless the visitor said otherwise; the tests that compare the plain text of the
        // decoder keep it off the way the page was before (`defaults: true` leaves the page's own defaults)
        if (!def && !tut && localStorage.getItem('cw.context') === null) localStorage.setItem('cw.context', '0'); // (a first visit has none of the page's own keys)
        // T56.7: the panels of the Learn area are folded by default; the tests of its controls run with them open (`panelsDefault: true` leaves the page's own state: the layout test and the shots)
        if (!def && !tut && !pd) for (const k of ['learn_aids_open', 'learn_sound_open']) if (localStorage.getItem('cw.' + k) === null) localStorage.setItem('cw.' + k, '1');
        if (!def && !tut && !pd && localStorage.getItem('cw.learn_stations_collapsed') === null) localStorage.setItem('cw.learn_stations_collapsed', '0');
      } catch {}
    }, [lang, theme, tutorial, defaults, panelsDefault]);
    const page = await ctx.newPage();
    page.errors = [];
    page.on('pageerror', (e) => page.errors.push(e.message));
    page.on('console', (m) => {
      if (m.type() === 'error') page.errors.push(m.text());
    });
    for (const [k, samples] of Object.entries(clips)) {
      await page.route(`**/clip/${k}.f32`, (route) => route.fulfill({ body: Buffer.from(samples.buffer, samples.byteOffset, samples.byteLength), contentType: 'application/octet-stream' }));
    }
    await page.goto(server.url + search);
    await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    /** Decodes a clip through the page's own path; `options` as for `feedPcm`. */
    page.feed = (clip, options = {}) =>
      page.evaluate(
        async ([name, opts]) => {
          const samples = new Float32Array(await (await fetch(`/clip/${name}.f32`)).arrayBuffer());
          const r = await window.__cwTest.feedPcm(samples, 48000, opts);
          return { audioS: r.audioS, stats: r.stats };
        },
        [clip, options],
      );
    page.shot = async (file) => {
      await page.evaluate(() => {
        window.scrollTo(0, 0);
        const side = document.getElementById('side');
        if (side) side.scrollTop = 0;
      });
      const png = await page.screenshot(); // taken in every run, so that the page is the same as before
      if (!outDir) return;
      fs.mkdirSync(outDir, { recursive: true });
      fs.writeFileSync(path.join(outDir, file), png);
      console.log('saved', path.join(outDir, file));
    };
    return page;
  }

  async function finish() {
    await browser.close();
    await server.close();
    console.log(failures === 0 ? `ALL PASS (${title})` : `${failures} FAILED (${title})`);
    process.exit(failures === 0 ? 0 : 1);
  }
  return { check, open, finish, server, browser, clips };
}
