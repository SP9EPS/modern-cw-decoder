// Shared set-up of the browser tests: server, Chromium, a page with the synthetic clips of
// testdata/web available to `feed`, PASS/FAIL checks and screenshots.
// Screenshots: `page.shot(file)` writes a PNG only when a directory is given (`start(title, { shotsDir })`, or the
// environment variable WEB_SHOTS_DIR, relative to the repository root or absolute). Normal test runs give none and
// save nothing; the page is still captured, so the checks see the same page as before.
import fs from 'node:fs';
import os from 'node:os';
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

/** The clips at 48 kHz (Float32Array), each read and resampled when it is first asked for: a test uses one or two of the eight. */
function makeClips() {
  const made = {};
  const clips = {};
  for (const [k, f] of Object.entries(CLIPS)) {
    Object.defineProperty(clips, k, {
      enumerable: true,
      get() {
        if (!made[k]) {
          const w = readWav(fs.readFileSync(path.join(root, 'testdata/web', f)));
          made[k] = upsample(w.samples, w.rate, 48000);
        }
        return made[k];
      },
    });
  }
  return clips;
}

/** How many pages `eachOf` works with at once: WEB_TEST_PAGES (test-all.sh sets it for its parallel runs), else one per core and at most four. */
const PAGES = Math.max(1, Number(process.env.WEB_TEST_PAGES) || Math.min(4, os.availableParallelism()));

/**
 * Runs `fn(item, check)` for every item, up to `pages` at once, and gives the results in the order of the items. For items with a page of their own and a
 * result that does not depend on how fast the page is (the layout in every language and width). The `check` that `fn` gets waits with its line until the
 * items before are done and then goes to `check`, so the lines come in one order whatever the order of the runs. An error stops the items that have not begun
 * and is thrown when the others have ended. The tests call it as `t.each(items, fn)`.
 */
export async function eachOf(items, fn, check, pages = PAGES) {
  const results = [];
  const errors = [];
  const waiting = items.map(() => []); // the checks of an item until it is its turn
  const done = items.map(() => false);
  let next = 0;
  let shown = 0;
  const work = async () => {
    while (next < items.length && errors.length === 0) {
      const i = next++;
      try {
        // (a line that comes after its turn, from something the item did not wait for, goes out at once: no check is lost)
        results[i] = await fn(items[i], (...args) => (i < shown ? check(...args) : waiting[i].push(args)));
      } catch (e) {
        errors.push(e);
      }
      done[i] = true;
      while (done[shown]) for (const args of waiting[shown++]) check(...args);
    }
  };
  await Promise.all(Array.from({ length: Math.min(pages, items.length) }, work));
  if (errors.length > 0) throw errors[0];
  return results;
}

/** Starts the server and the browser; `open()` gives a fresh page (a new browser context). */
export async function start(title, { fakeAudio = false, shotsDir = process.env.WEB_SHOTS_DIR || '', rig = null, audioFile = '', files = {} } = {}) {
  let failures = 0;
  const check = (name, ok, detail = '') => {
    console.log(`${ok ? 'PASS' : 'FAIL'} ${name} ${detail}`);
    if (!ok) failures++;
  };
  /** `eachOf` with the checks of this test. */
  const each = (items, fn) => eachOf(items, fn, check);
  // '' = save no screenshots (the normal test run)
  const outDir = shotsDir ? path.resolve(root, shotsDir) : '';
  const clips = makeClips();
  // the clips come from the server of the test (`/clip/<name>.f32`), not from a `page.route`: a route makes the browser ask the test about every request of the page
  // `files`: other contents for files of the page, by path (`{ '/second-worker.js': text }`), false = the file is not there; a test may change them between two pages
  const extra = (file) => {
    if (Object.hasOwn(files, file)) return files[file] === false ? false : Buffer.from(files[file]);
    const name = /^\/clip\/(\w+)\.f32$/.exec(file)?.[1];
    if (!name || !Object.hasOwn(CLIPS, name)) return null;
    const c = clips[name];
    return Buffer.from(c.buffer, c.byteOffset, c.byteLength);
  };
  const server = await startServer({ root: path.join(root, 'web'), rig, extra });
  // fakeAudio: Chromium's fake microphone (a beep) and no permission window
  // audioFile: a WAV that the fake microphone plays in a loop instead of its beep (the screenshots of a live input with a synthetic scene)
  const browser = await chromium.launch(fakeAudio || audioFile ? { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', ...(audioFile ? [`--use-file-for-fake-audio-capture=${path.resolve(root, audioFile)}`] : [])] } : {});

  // `storage`: what an earlier visit left in the storage of the page, by the names of the page (`{ ws: 'contest' }` is the key `cw.ws`), there before
  // the page first loads: a test that starts from a stored setting needs no second load. null = the key is not there. It is written once, so what the
  // page or the test stores later is still there after a `reload()`
  async function open({ width = 1200, height = 700, lang = 'pl', theme = 'dark', init, storage = {}, search = '?nosw=1', permissions, tutorial = false, defaults = false, panelsDefault = false, touch = false, scale = 1 } = {}) {
    // `touch`: a finger screen (`(pointer: coarse)` is true there), as a tablet or phone
    const ctx = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, permissions, hasTouch: touch, isMobile: false });
    if (init) await ctx.addInitScript(init);
    if (Object.keys(storage).length > 0) {
      await ctx.addInitScript((entries) => {
        try {
          if (sessionStorage.getItem('harness.stored')) return;
          sessionStorage.setItem('harness.stored', '1');
          for (const [k, v] of entries) if (v === null) localStorage.removeItem('cw.' + k); else localStorage.setItem('cw.' + k, String(v));
        } catch {}
      }, Object.entries(storage));
    }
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
    /**
     * The language of the page, changed as the list in the Settings changes it. A test of all languages opens and decodes once and goes through them on
     * that page: a change takes about a tenth of a second, a page with a decode of its own about three. What is read after a change is what a page
     * opened in that language shows: test-lang-switch holds the page to it.
     */
    page.setLang = async (code) => {
      await page.evaluate((c) => {
        const list = document.getElementById('lang-select');
        list.value = c;
        list.dispatchEvent(new Event('change', { bubbles: true }));
      }, code);
      await page.waitForFunction((c) => window.__cw.lang === c, code, { timeout: 15000 }); // (the texts of a language are a file of their own)
      await page.evaluate(async () => {
        const drawn = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        await drawn(); // Japanese, Chinese and Korean have fonts of their own: the first drawing asks for them
        await document.fonts.ready;
        await drawn();
      });
    };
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
  return { check, each, open, finish, server, browser, clips };
}
