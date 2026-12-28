// T67.51: a random operator of the page. It makes hundreds of repeatable steps (the seed gives them) and looks only at what must never happen: an
// uncaught error, an error in the console, a session that ends or stands still without a word, a state that never ends, a page wider than its window,
// `undefined` or the name of a text on the screen, a setting that is another one after a reload, a microphone or a sound context left open after Stop.
//
//   node tools/web/monkey.mjs [--seeds 1-20] [--steps 300] [--profile NAME] [--root web] [--out DIR] [--replay FILE] [--slow N] [--verbose]
//
// Profiles (`all` takes them in turn by the seed): `mic` a sound card, `files` files opened one after another, `hard` a refused storage, no network, a sound
// context that stops, a hidden tab, `tabs` two tabs of one browser, `old` the settings that v0.0.5 left, `broken` damaged settings, `slow` a processor four times slower,
// `sdr` the simulated receiver of `cw-cli bridge --sdr`, whose bridge goes away and comes back (needs target/release/cw-cli; without it the profile is that of `mic`).
// `--out` keeps the steps of a run that failed (`<profile>-<seed>.json`), and `--replay` makes the steps of such a file again (cut the list to find the shortest).
// The page is reached at localhost only: every other name is refused by the browser itself. The short run of `test-all.sh` is test-monkey.mjs.
import fs from 'node:fs';
import os from 'node:os';
import { spawn, spawnSync } from 'node:child_process';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { startServer } from './serve.mjs';
import { readWav, upsample, wavBuffer } from './lib.mjs';
import { tempDir } from './tmp.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const PROFILES = ['mic', 'files', 'hard', 'tabs', 'old', 'broken', 'slow', 'sdr'];
const LANGS = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];

/** A small generator of random numbers (mulberry32): the same seed gives the same steps. */
export function rng(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let x = Math.imul(a ^ (a >>> 15), 1 | a);
    x = (x + Math.imul(x ^ (x >>> 7), 61 | x)) ^ x;
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
  };
  const below = (n) => Math.floor(next() * n);
  return { next, below, pick: (list) => list[below(list.length)], chance: (p) => next() < p, between: (a0, b0) => a0 + below(b0 - a0 + 1) };
}

const TEXTS = [
  '', ' ', 'SP9XYZ', 'sp9xyz/p', 'DL1ABC, OK2XYZ OM3QQ', 'K1ABC\nK1ABD', 'Щука ЪЫ', '日本語テスト', 'Ünïcödé', '🙂🙂', '<img src=x onerror="window.__injected=1">', '"\'`&lt;', '../../etc', 'x'.repeat(3000),
  '0', '-1', '1', '5', '45,45', '45.45', '599', '600', '700.5', '7030', '14025,3', '7,048 MHz', '1e9', '1e-9', '999999999999', 'nan', '1e999', '--', '14', '14 KP', 'JO90', 'http://127.0.0.1:47999', '127.0.0.1:47999', 'ftp://x', 'a b',
];
const KEYS = [
  'Control+Shift+Enter', 'Control+Shift+Enter', 'Control+F1', 'Control+Backspace', 'Control+,', 'Control+1', 'Control+2', 'Control+3', 'Control+4', 'Alt+1', 'Alt+2', 'Alt+3', 'Alt+4', 'Control+.', 'Control+m', 'Control+m', 'Control+y',
  'Control+b', 'Control+Shift+B', 'Control+Shift+C', 'x', 'ArrowLeft', 'ArrowRight', 'Shift+ArrowLeft', 'Shift+ArrowRight', 'PageUp', 'PageDown', 'End', 'Home', 'Control+=', 'Control+-', 'Control+0', '[', ']', 'r', ',', 'w', 'p', 'l', 'o',
  '1', '2', '3', '4', 's', 'n', 'f', 'k', 'h', 'b', '+', '-', 'z', 'v', 'q', 'Space', 'Space', 'Escape', 'Escape', 'Escape', 'Enter', 'Tab', 'Tab', 'Tab', 'Shift+Tab', 'ArrowUp', 'ArrowDown', 'Delete', 'Control+a', 'Control+z', 'F2', 'Insert',
];
const SIZES = [[360, 640], [390, 844], [640, 360], [768, 1024], [1024, 600], [1100, 700], [1366, 768], [1920, 1080]];

/** A WAV of two channels (I and Q) at 96 kHz with a keyed carrier, as an IQ recording. */
function iqWav(seconds, rate = 96000) {
  const frames = Math.round(rate * seconds);
  const b = Buffer.alloc(44 + frames * 4);
  b.write('RIFF', 0);
  b.writeUInt32LE(36 + frames * 4, 4);
  b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(2, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * 4, 28);
  b.writeUInt16LE(4, 32);
  b.writeUInt16LE(16, 34);
  b.write('data', 36);
  b.writeUInt32LE(frames * 4, 40);
  const pattern = [1, 0, 1, 1, 1, 0, 1, 0, 1, 1, 1, 0, 0, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]; // C Q
  const r = rng(77);
  for (let i = 0; i < frames; i++) {
    const on = pattern[Math.floor(i / (0.06 * rate)) % pattern.length] ? 4000 : 0;
    const w = (2 * Math.PI * 5000 * i) / rate;
    b.writeInt16LE(Math.round(on * Math.cos(w) + 200 * (r.next() - 0.5)), 44 + 4 * i);
    b.writeInt16LE(Math.round(on * Math.sin(w) + 200 * (r.next() - 0.5)), 46 + 4 * i);
  }
  return b;
}

/** The files the operator opens: sound of several rates, an IQ recording, and files that are none. Written once per process. */
function makeFiles(dir) {
  const clip = (name) => readWav(fs.readFileSync(path.join(repo, 'testdata/web', name)));
  const contest = clip('scene-contest-8k.wav');
  const cq = clip('cq-sp9abc-8k.wav');
  const put = (name, bytes) => {
    const p = path.join(dir, name);
    fs.writeFileSync(p, bytes);
    return p;
  };
  const good = wavBuffer(contest.samples, 8000);
  const files = [
    put('contest-8k.wav', good),
    put('cq-8k.wav', wavBuffer(cq.samples, 8000)),
    put('cq-48k.wav', wavBuffer(upsample(cq.samples, 8000, 48000), 48000)),
    put('cq-44k1.wav', wavBuffer(upsample(cq.samples, 8000, 44100), 44100)),
    put('short.wav', wavBuffer(cq.samples.subarray(0, 4000), 8000)),
    put('one.wav', wavBuffer(cq.samples.subarray(0, 1), 8000)),
    put('iq-96k.wav', iqWav(20)),
    put('empty.wav', Buffer.alloc(0)),
    put('no-samples.wav', wavBuffer(new Float32Array(0), 8000)),
    put('cut-header.wav', good.subarray(0, 30)),
    put('cut-data.wav', good.subarray(0, 44 + 50001)),
    put('rate-3.wav', wavBuffer(cq.samples.subarray(0, 8000), 3)),
    put('rate-192k.wav', wavBuffer(cq.samples, 192000)),
    put('not-a.wav', Buffer.from('this is no sound at all, only letters '.repeat(40))),
    put('notes.txt', Buffer.from('K1ABC\nDL1ABC\n')),
    put('MASTER.SCP', Buffer.from('# Release Date: 2026-01-01\nK1ABC\nSP9XYZ\nDL1ABC\n')),
  ];
  // the sound card: 48 kHz, two minutes that are never silent for long
  const mic = put('mic.wav', wavBuffer(upsample(contest.samples, 8000, 48000), 48000));
  return { files, mic };
}

/** What a visitor of v0.0.5 has in the storage of the page (written by the code of that version: tools/web/monkey-old.json). */
export const OLD_STORAGE = JSON.parse(fs.readFileSync(path.join(repo, 'tools/web/monkey-old.json'), 'utf8'));

/** Damaged settings: half a list, another type, a number that is none, an empty text. */
function brokenStorage(r) {
  const junk = ['', 'null', 'undefined', '{', '[1,', 'NaN', '-1', '1e99', 'x'.repeat(500), '{"a":1}', '[]', '0', '🙂'];
  const out = {};
  for (const [k, v] of Object.entries(OLD_STORAGE)) out[k] = r.chance(0.5) ? r.pick(junk) : r.chance(0.3) ? v.slice(0, v.length >> 1) : v;
  out['cw.setup'] = '1';
  return out;
}

/** Runs in the page before its own code: counts what is opened and never closed, and lets a step refuse the storage or hide the tab. */
export function instrument() {
  const m = (window.__monkey = { contexts: [], tracks: [], refuse: false, hidden: false, rejections: [] });
  window.addEventListener('unhandledrejection', (e) => m.rejections.push(String(e.reason?.stack ?? e.reason)));
  const Real = window.AudioContext;
  window.AudioContext = class extends Real {
    constructor(...a) {
      super(...a);
      m.contexts.push(this);
    }
  };
  const get = navigator.mediaDevices?.getUserMedia?.bind(navigator.mediaDevices);
  if (get) {
    navigator.mediaDevices.getUserMedia = async (c) => {
      const s = await get(c);
      m.tracks.push(...s.getTracks());
      return s;
    };
  }
  const set = Storage.prototype.setItem;
  Storage.prototype.setItem = function (k, v) {
    if (m.refuse) throw new DOMException('full', 'QuotaExceededError');
    return set.call(this, k, v);
  };
  // what the decoder was told: the configuration of its last start with every change after it
  const post = Worker.prototype.postMessage;
  Worker.prototype.postMessage = function (d, ...more) {
    if (d?.type === 'start' && d.config) m.told = { ...d.config };
    else if (m.told) {
      if (d?.type === 'mode') Object.assign(m.told, d.config);
      else if (d?.type === 'setcontext') m.told.context = d.config.context;
      else if (d?.type === 'afc') m.told.afc = d.on;
      else if (d?.type === 'alert') Object.assign(m.told, { my_call: d.call || null, alert_near: d.near, alert_partial: d.partial });
      else if (d?.type === 'watch') Object.assign(m.told, { watch_calls: d.calls, watch_quiet: d.quiet });
    }
    return post.call(this, d, ...more);
  };
  Object.defineProperty(Document.prototype, 'visibilityState', { configurable: true, get: () => (m.hidden ? 'hidden' : 'visible') });
  Object.defineProperty(Document.prototype, 'hidden', { configurable: true, get: () => m.hidden });
}

/** What can be clicked, typed in or chosen now, as `[selector, kind]`: visible, enabled, in the open window when there is one. Runs in the page. */
function targets() {
  const pathOf = (el) => {
    if (el.id) return `#${CSS.escape(el.id)}`;
    const parts = [];
    for (let e = el; e && e !== document.body; e = e.parentElement) {
      if (e.id) {
        parts.unshift(`#${CSS.escape(e.id)}`);
        break;
      }
      parts.unshift(`${e.tagName.toLowerCase()}:nth-child(${[...e.parentElement.children].indexOf(e) + 1})`);
    }
    return parts.join(' > ');
  };
  const list = [];
  for (const el of document.querySelectorAll('button, input, select, textarea, summary, a[href], [role="button"], [tabindex="0"], canvas, [data-call]')) {
    if (el.disabled || el.closest('[inert]')) continue;
    const b = el.getBoundingClientRect();
    if (b.width < 2 || b.height < 2 || getComputedStyle(el).visibility === 'hidden') continue;
    const x = b.x + b.width / 2;
    const y = b.y + b.height / 2;
    const inView = x >= 0 && y >= 0 && x < innerWidth && y < innerHeight;
    if (inView) {
      const top = document.elementFromPoint(x, y);
      if (top && !el.contains(top) && !top.contains(el) && !top.closest('label')?.contains(el)) continue; // something lies over it
    }
    let kind = el.tagName.toLowerCase();
    if (kind === 'a') {
      if (!el.getAttribute('href').startsWith('#')) continue; // it leaves the page
    } else if (kind === 'input') {
      const type = el.type;
      if (type === 'file') continue;
      kind = type === 'checkbox' || type === 'radio' ? 'button' : type === 'range' ? 'range' : 'text';
    } else if (kind === 'textarea') kind = 'text';
    else if (kind !== 'select' && kind !== 'canvas') kind = 'button';
    list.push([pathOf(el), kind]);
  }
  return list;
}

/** The state of the page after a step. Runs in the page. */
function look() {
  const a = window.__cw;
  const m = window.__monkey;
  const visible = (id) => {
    const e = document.getElementById(id);
    return !!e && !e.hidden && e.getClientRects().length > 0;
  };
  // the words on the screen that no operator should see: the name of a text, a value that is none
  const bad = [];
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const s = walk.currentNode.nodeValue.trim();
    if (!s) continue;
    const el = walk.currentNode.parentElement;
    if (!/^[a-z]+(_[a-z0-9]+)+$|\bundefined\b|\bNaN\b|\[object |\{\d\}|\bInfinity\b/.test(s)) continue;
    if (el.closest('script,style,code,option,#decoded-text,#my-call-input') || el.getClientRects().length === 0) continue;
    bad.push(`${el.id || el.className}: ${s.slice(0, 80)}`);
  }
  const d = document.documentElement;
  return {
    state: a.state, swapping: a.swapping, error: visible('error-banner') ? document.getElementById('error-banner').textContent.trim() : '', paused: !!a.wavRun?.paused, file: !!a.wavRun && !a.sdrRun, iq: !!a.iqRun, iqOpen: !!a.iq,
    rows: window.__cwTest.waterfallInfo()?.rows ?? 0, time: a.stats?.streamTime ?? 0, ctx: a.ctx?.state ?? null, wide: d.scrollWidth - d.clientWidth, over: d.scrollWidth > d.clientWidth ? [...document.querySelectorAll('body *')].filter((e) => e.getBoundingClientRect().right > innerWidth + 1).slice(0, 3).map((e) => e.id || e.className || e.tagName) : [],
    bad, contexts: m.contexts.filter((c) => c.state !== 'closed').length, tracks: m.tracks.filter((t) => t.readyState === 'live').length, rejections: m.rejections.splice(0), injected: !!window.__injected, hidden: m.hidden,
    loaded: !!a.loaded, failed: a.loadFailed, word: document.getElementById('status-state')?.hidden ? '' : document.getElementById('status-state')?.textContent ?? '', level: document.getElementById('status-level')?.textContent ?? '',
    waiting: [...a.waiters].map(([k, v]) => `${k}:${v.length}`).join(), letters: a.transcript.plainText({ clock: false }).length,
  };
}

/** What the running session was told and what the page shows now, where the two differ. Runs in the page. */
export function differs() {
  const a = window.__cw;
  const { told } = window.__monkey;
  if (!told || a.state !== 'running' || a.swapping || a.iqRun || a.wavRun?.paused) return ''; // a paused file takes the choice when it goes on
  const now = window.__cwTest.config();
  const keys = ['decoder', 'my_call', 'alert_near', 'alert_partial', 'watch_calls', 'watch_quiet', 'mode', 'afc', ...(now.mode === 'multi' ? ['max_channels'] : []), ...(now.mode === 'fixed' ? ['freq_hz'] : []), ...(now.mode === 'single' ? ['capture_hz'] : []), ...(now.decoder === 'rtty' ? ['mark_hz', 'shift_hz', 'baud', 'reverse'] : [])];
  const context = (c) => (c ? [c.profile, c.rolling === true, c.rolling_preset === true, c.second === true] : null);
  const out = keys.filter((k) => JSON.stringify(told[k] ?? null) !== JSON.stringify(now[k] ?? null)).map((k) => `${k}: ${JSON.stringify(told[k])}, on the screen ${JSON.stringify(now[k])}`);
  if (JSON.stringify(context(told.context)) !== JSON.stringify(context(now.context))) out.push(`context: ${JSON.stringify(context(told.context))}, on the screen ${JSON.stringify(context(now.context))}`);
  return out.join('; ');
}

/** The settings as the fields show them and as the storage keeps them. Runs in the page. */
function settings() {
  const out = {};
  for (const e of document.querySelectorAll('select[id], input[id], textarea[id]')) {
    if (['file', 'button'].includes(e.type) || e.getAttribute('aria-invalid') === 'true' || e.id === 'watch-input' || e.closest('[data-transient]')) continue;
    out[e.id] = e.type === 'checkbox' || e.type === 'radio' ? e.checked : e.value;
  }
  out['(area)'] = window.__cw.ws;
  out['(language)'] = window.__cw.lang;
  out['(theme)'] = document.documentElement.dataset.theme ?? '';
  return out;
}

// what is not a setting: the text of a moment, the place in a file, the choice of what is on the screen now
const NOT_KEPT = new Set(['channel-select', 'wav-progress', 'iq-center-input', 'iq-run-speed', 'freq-input', 'sdr-strip-dial', 'device-select', 'listen-device', 'track-check', 'mg-tone', 'wide-follow', 'sdr-dial', 'sdr-gain', 'sdr-gain-on', 'sdr-agc']);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/**
 * One run of the random operator: `{ seed, steps, profile, browser, url, files }`. Gives `{ faults, log, notes }`; it ends at the first fault that leaves
 * the page unusable, else it goes on and gives each kind of fault once. `replay`: the steps to make instead of random ones.
 */
export async function run({ seed, steps, profile, browser, url, files, receiver = null, replay = null, slow = 1, verbose = false, budgetMs = Infinity }) {
  const r = rng(seed * 7919 + 13);
  const faults = [];
  const log = [];
  const seen = new Set();
  let step = 0;
  const fault = (kind, detail) => {
    const key = `${kind} ${String(detail).replace(/\d+/g, '#').slice(0, 90)}`;
    if (seen.has(key)) return;
    seen.add(key);
    faults.push({ kind, detail: String(detail).slice(0, 1200), step, seed, profile });
    if (verbose) console.log(`   fault at step ${step}: ${kind}: ${String(detail).slice(0, 300)}`);
  };
  const size = r.pick(SIZES);
  const ctx = await browser.newContext({ viewport: { width: size[0], height: size[1] }, permissions: ['microphone', 'clipboard-read', 'clipboard-write'], hasTouch: r.chance(0.2), acceptDownloads: true });
  await ctx.addInitScript(instrument);
  const stored = profile === 'old' ? OLD_STORAGE : profile === 'broken' ? brokenStorage(r) : { 'cw.lang': r.pick(LANGS), ...(r.chance(0.8) ? { 'cw.setup': '1' } : {}) };
  if (profile === 'sdr' && receiver) {
    await receiver.on();
    Object.assign(stored, { 'cw.sdr_use': '1', 'cw.sdr_bridge': receiver.url, 'cw.setup': '1' });
  }
  await ctx.addInitScript((all) => {
    if (sessionStorage.getItem('monkey') || localStorage.getItem('monkey')) return;
    sessionStorage.setItem('monkey', '1');
    localStorage.setItem('monkey', '1');
    for (const [k, v] of Object.entries(all)) localStorage.setItem(k, v);
  }, stored);
  // the links to other sites (a callsign, the source) open nothing: the tab they would open is closed, and no request may leave the page's own server
  await ctx.addInitScript(() => document.addEventListener('click', (e) => {
    const a = e.target instanceof Element && e.target.closest('a[href]');
    if (a && a.origin !== location.origin) e.preventDefault();
  }, true));
  ctx.on('page', (p) => p.opener().then((o) => o && p.close()).catch(() => {}));
  let offline = false;
  let refusedOnce = false; // since the last load a setting may not have been kept
  const watch = (page, name) => {
    page.on('pageerror', (e) => fault('uncaught error', `${name}${e.stack ?? e.message ?? e}`));
    page.on('console', (m) => {
      if (m.type() !== 'error') return;
      // the browser itself reports every address that did not answer (a bridge that is not there, no network); the page says it in its own words
      if (/Failed to load resource|blocked by CORS policy|ERR_/.test(m.text())) {
        if (/localhost/.test(m.location().url) && !offline && !/DISCONNECTED/.test(m.text()) && !m.location().url.includes('/api/')) fault('file not found', `${name}${m.text()} ${m.location().url}`);
        return;
      }
      fault('console error', `${name}${m.text()} (${m.location().url})`);
    });
    page.on('crash', () => fault('crash', name));
    page.on('dialog', (d) => d.accept().catch(() => {}));
    page.on('download', (d) => d.cancel().catch(() => {}));
  };
  const open = async (name) => {
    const page = await ctx.newPage();
    watch(page, name);
    await page.goto(`${url}?nosw=1`);
    await page.waitForFunction(() => window.__cw?.loaded || window.__cw?.loadFailed, null, { timeout: 60000 });
    if (slow > 1) await (await ctx.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: slow });
    return page;
  };
  const pages = [await open('')];
  if (profile === 'tabs') pages.push(await open('second tab: '));
  let page = pages[0];

  const drop = (names) => page.evaluate((list) => {
    const dt = new DataTransfer();
    for (const [name, b64] of list) dt.items.add(new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], name));
    document.body.dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
  }, names.map((f) => [path.basename(f), fs.readFileSync(f).toString('base64')]));

  // ---- the kinds of steps: `choose` gives the concrete step (or null), `act` makes it, so that a log can be made again ----
  const of = async (kind) => (await page.evaluate(targets)).filter(([, k]) => k === kind).map(([s]) => s);
  const acts = {
    click: async ({ sel, n = 1, right }) => page.click(sel, { timeout: 1500, clickCount: n, button: right ? 'right' : 'left', force: true, noWaitAfter: true }),
    at: async ({ x, y, n = 1, right }) => page.mouse.click(x, y, { clickCount: n, button: right ? 'right' : 'left' }),
    drag: async ({ a, b, shift }) => {
      if (shift) await page.keyboard.down('Shift');
      await page.mouse.move(...a);
      await page.mouse.down();
      await page.mouse.move((a[0] + b[0]) / 2, (a[1] + b[1]) / 2);
      await page.mouse.move(...b);
      await page.mouse.up();
      if (shift) await page.keyboard.up('Shift');
    },
    wheel: async ({ x, y, dy, ctrl }) => {
      await page.mouse.move(x, y);
      if (ctrl) await page.keyboard.down('Control');
      await page.mouse.wheel(0, dy);
      if (ctrl) await page.keyboard.up('Control');
    },
    key: async ({ key }) => page.keyboard.press(key),
    type: async ({ sel, text, end }) => {
      await page.fill(sel, text, { timeout: 1500 }).catch(async (e) => {
        if (!/Cannot type text into input|Malformed value/.test(e.message)) throw e;
        await page.focus(sel, { timeout: 1500 });
        await page.keyboard.type(text.slice(0, 40)); // a field of numbers takes only what a keyboard can give it
      });
      if (end === 'Enter') await page.press(sel, 'Enter', { timeout: 1500 });
      else await page.evaluate(() => document.activeElement?.blur());
    },
    select: async ({ sel, i }) => page.evaluate(([s, n]) => {
      const e = document.querySelector(s);
      if (!e || e.options.length === 0) return;
      e.selectedIndex = n % e.options.length;
      e.dispatchEvent(new Event('input', { bubbles: true }));
      e.dispatchEvent(new Event('change', { bubbles: true }));
    }, [sel, i]),
    range: async ({ sel, at }) => page.evaluate(([s, f]) => {
      const e = document.querySelector(s);
      if (!e) return;
      e.value = String(Number(e.min || 0) + f * (Number(e.max || 100) - Number(e.min || 0)));
      e.dispatchEvent(new Event('input', { bubbles: true }));
      e.dispatchEvent(new Event('change', { bubbles: true }));
    }, [sel, at]),
    file: async ({ names, dropped }) => (dropped ? drop(names) : page.setInputFiles('#open-wav-input', names)),
    book: async ({ name }) => page.setInputFiles('#scp-file', name),
    size: async ({ w, h }) => page.setViewportSize({ width: w, height: h }),
    media: async (m) => page.emulateMedia({ colorScheme: m.dark ? 'dark' : 'light', forcedColors: m.forced ? 'active' : 'none', reducedMotion: m.still ? 'reduce' : 'no-preference' }),
    lang: async ({ i }) => page.evaluate((n) => {
      const e = document.getElementById('lang-select');
      e.selectedIndex = n % e.options.length;
      e.dispatchEvent(new Event('change', { bubbles: true }));
    }, i),
    wait: async ({ ms }) => sleep(ms),
    hide: async ({ on }) => page.evaluate((h) => {
      window.__monkey.hidden = h;
      document.dispatchEvent(new Event('visibilitychange'));
      if (!h) window.dispatchEvent(new Event('focus'));
    }, on),
    network: async ({ on }) => {
      offline = !on;
      await ctx.setOffline(!on);
    },
    storage: async ({ on }) => {
      refusedOnce ||= !on;
      await page.evaluate((refuse) => { window.__monkey.refuse = refuse; }, !on);
    },
    sound: async ({ on }) => page.evaluate(async (go) => {
      for (const c of window.__monkey.contexts) if (c.state !== 'closed') await (go ? c.resume() : c.suspend());
    }, on),
    unplug: async () => page.evaluate(() => {
      for (const tr of window.__monkey.tracks) {
        if (tr.readyState !== 'live') continue;
        tr.stop();
        tr.dispatchEvent(new Event('ended')); // (`stop()` of the page's own tells nobody; the browser tells of a sound card that went away)
      }
    }),
    bridge: async ({ on }) => (on ? receiver?.on() : receiver?.off()),
    tab: async ({ i }) => {
      page = pages[i % pages.length];
      await page.bringToFront();
    },
    reload: async () => {
      const refused = refusedOnce;
      const iq = await page.evaluate(() => Boolean(window.__cw.iq));
      refusedOnce = false;
      await page.evaluate(() => document.activeElement?.blur());
      await sleep(150);
      await page.waitForFunction(() => window.__cw.tuneWaiters.size === 0, null, { timeout: 5000 * slow }).catch(() => {}); // a typed callsign is kept when the decoder has checked it
      const before = await page.evaluate(settings);
      if (offline) await acts.network({ on: true });
      await page.reload();
      await page.waitForFunction(() => window.__cw?.loaded || window.__cw?.loadFailed, null, { timeout: 60000 });
      await page.waitForFunction(() => window.__cw.catalogue.length > 0, null, { timeout: 10000 }).catch(() => {});
      const after = await page.evaluate(settings);
      if (refused || iq || pages.length > 1) return; // nothing was kept, an IQ file had changed the mode for itself, or the other tab wrote its own
      const lost = Object.keys(before).filter((k) => !NOT_KEPT.has(k) && !/^(tut|mark)-/.test(k) && k in after && String(before[k]).trim() !== String(after[k]).trim());
      if (lost.length > 0) fault('setting changed by a reload', lost.map((k) => `${k}: ${JSON.stringify(before[k])} -> ${JSON.stringify(after[k])}`).join('; '));
    },
    // Stop must end the session, and Start must begin one that hears: the check of the whole, now and then
    restart: async () => {
      for (let i = 0; i < 4; i++) await page.keyboard.press('Escape');
      const idle = () => page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.swapping, null, { timeout: 8000 * slow }).then(() => true, () => false);
      await page.waitForFunction(() => ['idle', 'running'].includes(window.__cw.state) && !window.__cw.swapping, null, { timeout: 60000 }).catch(() => {});
      // a file opened just before waits for the end of the last session and starts by itself after this Stop: it is stopped as well
      let ended = false;
      for (let i = 0; i < 4 && !ended; i++) {
        if ((await page.evaluate(() => window.__cw.state)) === 'running') await page.evaluate(() => window.__cwTest.stop());
        ended = await idle();
      }
      if (!ended) return fault('Stop does not end', JSON.stringify(await page.evaluate(look)));
      await sleep(300);
      const rest = await page.evaluate(look);
      if (rest.tracks > 0) fault('the microphone stays open after Stop', rest.tracks);
      if (rest.contexts > 2) fault('sound contexts stay open after Stop', rest.contexts); // the alarm and the replay may keep one each
      if (rest.failed) return;
      await page.evaluate(() => window.__cwTest.closeFile());
      if (await page.evaluate(() => Boolean(window.__cw.iq))) await page.evaluate(() => window.__cwTest.closeIq());
      if (await page.evaluate(() => document.getElementById('sdr-use').checked)) {
        const link = await page.evaluate(() => document.getElementById('sdr-bridge').value);
        if (link !== receiver?.url) return; // the receiver of a bridge that is not there
        await receiver.on();
        await page.evaluate(() => { document.getElementById('sdr-dial').value = ''; }); // a typed word that is no frequency is refused, and the page says so
      }
      // (a file that waited for the end of the last session may have started by itself; the promise of a file and of the receiver lasts as long as the session)
      let s;
      for (let i = 0; i < 3; i++) {
        await page.evaluate(() => void window.__cwTest.start());
        await page.waitForFunction(() => window.__cw.state === 'running' || (window.__cw.state === 'idle' && !document.getElementById('error-banner').hidden), null, { timeout: 30000 * slow }).catch(() => {});
        s = await page.evaluate(look);
        if (s.state === 'running' || s.error) break;
        await idle(); // a file of one sample that waited for its turn has started and ended meanwhile: once more
      }
      if (s.state !== 'running') return fault('Start does not start', `${s.state} ${s.error}`);
      const before = s.rows;
      const on = await page.waitForFunction((n) => (window.__cwTest.waterfallInfo()?.rows ?? 0) > n + 3, before, { timeout: 15000 * slow }).then(() => true, () => false);
      if (!on && !s.file) fault('no picture after Start', JSON.stringify(await page.evaluate(look)));
    },
  };
  const point = () => ({ x: r.below(page.viewportSize().width), y: r.below(page.viewportSize().height) });
  const kinds = [
    [34, async () => { const l = await of('button'); return l.length ? { act: 'click', sel: r.pick(l), n: r.chance(0.08) ? 2 : 1, right: r.chance(0.04) } : null; }],
    [16, async () => ({ act: 'key', key: r.pick(KEYS) })],
    [7, async () => { const l = await of('text'); return l.length ? { act: 'type', sel: r.pick(l), text: r.pick(TEXTS), end: r.pick(['Enter', 'blur']) } : null; }],
    [6, async () => { const l = await of('select'); return l.length ? { act: 'select', sel: r.pick(l), i: r.below(40) } : null; }],
    [4, async () => { const l = await of('range'); return l.length ? { act: 'range', sel: r.pick(l), at: r.next() } : null; }],
    [5, async () => { const l = await of('canvas'); if (!l.length) return null; const b = await page.locator(r.pick(l)).first().boundingBox({ timeout: 1000 }); if (!b) return null; const p = () => [b.x + r.next() * b.width, b.y + r.next() * b.height]; return r.chance(0.5) ? { act: 'drag', a: p(), b: p(), shift: r.chance(0.4) } : { act: 'at', x: p()[0], y: p()[1], right: r.chance(0.3) }; }],
    [3, async () => ({ act: 'at', ...point(), n: r.chance(0.2) ? 2 : 1, right: r.chance(0.2) })],
    [3, async () => { const [p, q] = [point(), point()]; return { act: 'drag', a: [p.x, p.y], b: [q.x, q.y] }; }],
    [3, async () => ({ act: 'wheel', ...point(), dy: r.between(-600, 600), ctrl: r.chance(0.2) })],
    [2, async () => { const [w, h] = r.pick(SIZES); return { act: 'size', w, h }; }],
    [1, async () => ({ act: 'media', dark: r.chance(0.5), forced: r.chance(0.3), still: r.chance(0.3) })],
    [1, async () => ({ act: 'lang', i: r.below(15) })],
    [5, async () => ({ act: 'wait', ms: r.pick([50, 200, 600, 1500]) })],
    [profile === 'files' ? 12 : 1, async () => ({ act: 'file', names: Array.from({ length: r.chance(0.12) ? 2 : 1 }, () => r.pick(files)), dropped: r.chance(0.4) })],
    [profile === 'files' ? 1 : 0.3, async () => ({ act: 'book', name: r.pick(files) })],
    [profile === 'hard' ? 3 : 0, async () => ({ act: 'hide', on: r.chance(0.5) })],
    [profile === 'hard' ? 2 : 0, async () => ({ act: 'network', on: r.chance(0.6) })],
    [profile === 'hard' ? 1 : 0, async () => ({ act: 'storage', on: r.chance(0.6) })],
    [profile === 'hard' ? 2 : 0, async () => ({ act: 'sound', on: r.chance(0.4) })],
    [profile === 'hard' ? 1 : 0, async () => ({ act: 'unplug' })],
    [profile === 'sdr' ? 2 : 0, async () => ({ act: 'bridge', on: r.chance(0.7) })],
    [profile === 'tabs' ? 6 : 0, async () => ({ act: 'tab', i: r.below(2) })],
    [0.8, async () => ({ act: 'reload' })],
    [1.2, async () => ({ act: 'restart' })],
  ];
  const total = kinds.reduce((n, [w]) => n + w, 0);
  const next = async () => {
    for (;;) {
      let x = r.next() * total;
      const made = await kinds.find(([w]) => (x -= w) < 0)[1]();
      if (made) return made;
    }
  };

  // ---- what must never happen, over the time of the run (one memory for each tab) ----
  const memory = new Map(pages.map((p) => [p, { moved: Date.now(), rows: -1, time: -1, changing: 0, was: 'idle', wide: 0 }]));
  const check = async () => {
    const s = await page.evaluate(look);
    const m = memory.get(page);
    const now = Date.now();
    for (const e of s.rejections) fault('unhandled rejection', e);
    if (s.injected) fault('typed text became a part of the page', '');
    if (s.bad.length) fault('a word nobody should see', s.bad.join(' | '));
    // a page that is still being laid out may be too wide for a frame: twice in a row counts
    m.wide = s.wide > 1 ? m.wide + 1 : 0;
    if (m.wide > 2) fault('wider than the window', `${s.wide} px at ${JSON.stringify(page.viewportSize())}: ${s.over.join(', ')}`);
    if (s.state === 'starting' || s.state === 'stopping' || s.swapping) m.changing ||= now;
    else m.changing = 0;
    if (m.changing && now - m.changing > 30000 * slow) {
      m.changing = now;
      fault('a state that does not end', JSON.stringify(s));
    }
    // the session works with what the page shows (the page may take a moment to tell it)
    const other = await page.evaluate(differs);
    if (!other || other !== m.other) Object.assign(m, { other, otherFrom: now });
    else if (now - m.otherFrom > 3000 * slow) fault('the session has another setting than the page shows', other);
    if (s.rows !== m.rows || s.time !== m.time || s.state !== 'running' || s.paused || s.iq || s.swapping || s.hidden) m.moved = now;
    if (now - m.moved > 10000 * slow && !s.error) {
      const says = s.ctx !== null && s.ctx !== 'running' ? `the sound context is ${s.ctx}` : 'the sound context runs';
      if (!m.told) fault('the session stands still without a word', `${says}; ${JSON.stringify(s)}`);
      m.told = true;
    } else if (now - m.moved < 1000) m.told = false;
    Object.assign(m, { rows: s.rows, time: s.time, was: s.state, file: s.file });
    return s;
  };

  const began = Date.now();
  const list = replay ?? null;
  const count = list ? list.length : steps;
  for (step = 0; step < count && Date.now() - began < budgetMs; step++) {
    let s;
    try {
      s = list ? list[step] : step === 0 ? { act: 'key', key: 'Control+Shift+Enter' } : await next();
    } catch (e) {
      if (page.isClosed()) { fault('the page closed', e.message); break; }
      continue;
    }
    log.push(s);
    if (verbose) console.log(step, JSON.stringify(s));
    const { act, ...args } = s;
    try {
      await acts[act](args);
    } catch (e) {
      // the target went away between the look and the click: that is the way of a live page
      if (/crash|closed/i.test(e.message)) { fault('the page closed', e.message); break; }
      if (['reload', 'restart'].includes(act)) fault(`${act} did not end`, `${e.message.slice(0, 300)} ${JSON.stringify(await page.evaluate(look).catch(() => null))}`);
    }
    try {
      await check();
    } catch (e) {
      if (/crash|closed/i.test(e.message)) { fault('the page closed', e.message); break; }
      await page.waitForFunction(() => window.__cw?.loaded || window.__cw?.loadFailed, null, { timeout: 60000 }).catch(() => fault('the page did not come back', e.message));
    }
  }
  // the end: everything can still be stopped and started, in every tab
  if (!list && !faults.some((f) => /closed|crash/.test(f.kind))) {
    for (const p of pages) {
      page = p;
      await page.bringToFront().catch(() => {});
      if (offline) await acts.network({ on: true });
      await acts.storage({ on: true }).catch(() => {});
      await acts.hide({ on: false }).catch(() => {});
      await acts.restart().catch((e) => fault('restart did not end', e.message));
      await check().catch(() => {});
    }
  }
  await ctx.close();
  if (profile === 'sdr') await receiver?.on();
  return { faults, log, steps: log.length, seconds: (Date.now() - began) / 1000 };
}

/** The simulated receiver of the bridge, or null without a `cw-cli` that has it. The bridge keeps its port when it is started again. */
async function startReceiver(origin) {
  const bin = ['release', 'debug'].flatMap((d) => [`target/${d}/cw-cli`, `target/${d}/cw-cli.exe`]).map((f) => path.join(repo, f)).find((f) => fs.existsSync(f));
  if (!bin || !/--sdr\b/.test(spawnSync(bin, ['bridge', '--help'], { encoding: 'utf8' }).stdout ?? '')) return null;
  let child = null;
  let port = 0;
  const on = async () => {
    if (child) return;
    child = spawn(bin, ['bridge', '--port', String(port), '--allow-origin', origin, '--sdr'], { stdio: ['ignore', 'pipe', 'ignore'] });
    let out = '';
    port = await new Promise((resolve, reject) => {
      child.stdout.on('data', (d) => {
        out += d;
        const found = /127\.0\.0\.1:(\d+)\/api\/rig/.exec(out);
        if (found) resolve(Number(found[1]));
      });
      child.on('exit', () => reject(new Error('the bridge did not start')));
    });
  };
  const off = () => new Promise((done) => {
    if (!child) return done();
    child.once('exit', done);
    child.kill();
    child = null;
  });
  process.on('exit', () => child?.kill());
  await on();
  return { on, off, url: `http://127.0.0.1:${port}` };
}

/** The browser, the server and the files for `run`. `root`: the directory with the page (another version can be measured too). */
export async function prepare(root = path.join(repo, 'web')) {
  const dir = tempDir('cw-monkey-');
  const { files, mic } = makeFiles(dir);
  const server = await startServer({ root });
  const browser = await chromium.launch({
    args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', `--use-file-for-fake-audio-capture=${mic}`, '--no-proxy-server', '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1', '--autoplay-policy=no-user-gesture-required'],
  });
  const receiver = await startReceiver(new URL(server.url).origin);
  return { browser, url: server.url, files, receiver, close: async () => { await browser.close(); await receiver?.off(); await server.close(); } };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const opt = (name, d) => (args.includes(name) ? args[args.indexOf(name) + 1] : d);
  const [from, to] = String(opt('--seeds', '1-7')).split('-').map(Number);
  const steps = Number(opt('--steps', 300));
  const profile = opt('--profile', 'all');
  const out = opt('--out', path.join(os.tmpdir(), 'cw-monkey'));
  const env = await prepare(path.resolve(opt('--root', path.join(repo, 'web'))));
  const file = opt('--replay', null);
  const kept = file ? JSON.parse(fs.readFileSync(file, 'utf8')) : null;
  let bad = 0;
  let made = 0;
  for (let seed = kept ? kept.seed : from; seed <= (kept ? kept.seed : to || from); seed++) {
    const p = kept ? kept.profile : profile === 'all' ? PROFILES[seed % PROFILES.length] : profile;
    const slow = Number(opt('--slow', p === 'slow' ? 4 : 1));
    const got = await run({ seed, steps, profile: p, ...env, replay: kept?.log ?? null, slow, verbose: args.includes('--verbose') });
    made += got.steps;
    console.log(`seed ${seed} ${p}: ${got.steps} steps, ${got.seconds.toFixed(0)} s, ${got.faults.length} faults`);
    for (const f of got.faults) console.log(`  FAULT step ${f.step}: ${f.kind}: ${f.detail.slice(0, 700)}`);
    if (got.faults.length > 0) {
      bad++;
      fs.mkdirSync(out, { recursive: true });
      fs.writeFileSync(path.join(out, `${p}-${seed}.json`), `${JSON.stringify({ seed, profile: p, faults: got.faults, log: got.log }, null, 1)}\n`);
    }
  }
  console.log(`${made} steps, ${bad} runs with faults`);
  await env.close();
  process.exit(bad ? 1 : 0);
}
