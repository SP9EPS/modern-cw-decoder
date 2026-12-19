// The fixes of the fifth review loop on the page: the cards stay when a file is opened over a
// capture, the end of a long run in the compact bar, the rate field with the decimal mark of the language, the status time,
// the rules of a contest in the language of the operator in the Context tab, the number of Portuguese languages, the focus in
// a window, the Settings button on a phone, the CJK font that survives an update of the service worker.
// usage: node tools/web/test-loop5.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { start, root } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced } from './ui.mjs';

const t = await start('loop5', { fakeAudio: true });
const { check } = t;
const wav = (name) => path.join(root, 'testdata/web', name);
try {
  const page = await t.open({ width: 1200, height: 700 });
  const wait = (fn, arg, timeout = 20000) => page.waitForFunction(fn, arg, { timeout });

  // L5-7: a last word wider than the bar: the plain end with an ellipsis, not an empty bar
  const tails = await page.evaluate(async () => {
    const m = await import('./app.js');
    const chars = [...'RYRYRYRYRYRYRYRYRYRYRYRYRYRYRY'].map((c) => ({ shown: c, span: { className: 'k' } }));
    const words = [...'CQ TEST SP9XYZ K'].map((c) => ({ shown: c, span: { className: 'k' } }));
    const join = (a) => a.map((c) => c.shown).join('');
    return { run: join(m.tailOf(chars, 20)), word: join(m.tailOf(words, 9)), all: join(m.tailOf(words, 40)) };
  });
  check('L5-7: a run wider than the bar shows its end with "…" in front, 20 characters', tails.run.startsWith('…') && tails.run.length === 20 && tails.run.endsWith('RY'), tails.run);
  check('L5-7: ... and a cut between words is as before (no half word)', tails.word.trim() === 'SP9XYZ K', JSON.stringify(tails.word));

  // the whole path: a capture whose cards are there, a file over it
  await page.evaluate(() => window.__cwTest.start());
  await wait(() => window.__cw.state === 'running');
  await page.evaluate(() => {
    // the capture's own cards arrive all the time: hold them back so that the cards of this test are the ones that were there
    const cards = window.__cw.sideCards;
    const real = cards.update.bind(cards);
    window.__realUpdate = real;
    cards.update = (d) => (window.__holdCards ? undefined : real(d));
    window.__holdCards = true;
    const chip = (call, t) => ({ call, count: 2, exact: false, partial: false, country: null, prefix: null, alts: [], min_conf: 0.9, t_last: t });
    real({ workspace: 'ragchew', calls: [chip('DL1ABC', 1)], exchange: { caption: 'zone', call: 'DL1ABC', report: '5NN', field: '15', field_display: '15', times: 2, alts: [], zone_ok: null, zone_note: null, sender: true, run: { call: 'DL1ABC', to: null, report: '5NN', field: '15', field_display: '15', times: 2, alts: [], zone_ok: null, zone_note: null }, caller: { call: null, to: null, report: null, field: null, field_display: null, times: 0, alts: [], zone_ok: null, zone_note: null }, previous: [] }, dx: null, notes: null });
  });
  await page.setInputFiles('#open-wav-input', wav('cq-sp9abc-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun && window.__cw.inputLabel === 'cq-sp9abc-8k.wav', null, 30000);
  await page.evaluate(() => { window.__holdCards = false; });
  await page.waitForTimeout(2500);
  const kept = await page.evaluate(() => ({ calls: (window.__cw.sideCards.data?.calls ?? []).map((c) => c.call), exch: window.__cw.sideCards.data?.exchange ?? null }));
  check('R4-A3: a file over a capture: the chip of the capture is NOT in the list (the cards start fresh, the text stays)', !kept.calls.includes('DL1ABC'), JSON.stringify(kept.calls));
  check('R4-A3: ... and the exchange of the capture is on no card and in no list', !kept.exch || (kept.exch.call !== 'DL1ABC' && !kept.exch.previous.some((p) => p.call === 'DL1ABC')), JSON.stringify(kept.exch));
  // a second file over the first: the text stays and the cards start fresh again
  await page.setInputFiles('#open-wav-input', wav('scene-ragchew-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun && window.__cw.inputLabel === 'scene-ragchew-8k.wav', null, 30000);
  await page.waitForTimeout(1500);
  const second = await page.evaluate(() => ({ calls: (window.__cw.sideCards.data?.calls ?? []).map((c) => c.call), text: window.__cwTest.text() }));
  check('L5-4: a second file over the first keeps the text (with its line) and starts fresh cards', !second.calls.includes('DL1ABC') && /plik: scene-ragchew-8k\.wav/.test(second.text), JSON.stringify(second));
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);
  // Clear forgets that the text was kept
  await page.click('#clear-btn');
  check('Clear: the text is no longer a kept one', await page.evaluate(() => window.__cw.textKept === false));

  // L5-B5: the rate field and the time of the status bar have the decimal mark of the language (Polish: a comma)
  await page.click('#mode-rtty-btn');
  await openSettings(page, 'decoder');
  await openAdvanced(page, 'rtty');
  const baud = await page.evaluate(() => document.getElementById('rtty-baud').value);
  check('L5-B5: the rate field says 45,45 in Polish', baud === '45,45', baud);
  await page.fill('#rtty-baud', '50');
  await page.dispatchEvent('#rtty-baud', 'change');
  const typed = await page.evaluate(() => ({ v: document.getElementById('rtty-baud').value, stored: localStorage.getItem('cw.rtty-baud'), status: document.getElementById('status-model').textContent }));
  check('L5-B5: a rate typed with a comma or a point is taken, stored with a point and shown with the language\'s mark', typed.v === '50' && typed.stored === '50', JSON.stringify(typed));
  await page.fill('#rtty-baud', '45,45');
  await page.dispatchEvent('#rtty-baud', 'change');
  const comma = await page.evaluate(() => ({ v: document.getElementById('rtty-baud').value, stored: localStorage.getItem('cw.rtty-baud'), status: document.getElementById('status-model').textContent }));
  check('L5-B5: "45,45" is 45.45', comma.v === '45,45' && comma.stored === '45.45' && comma.status.includes('45,45'), JSON.stringify(comma));
  await closeSettings(page);
  await page.click('#mode-one-btn');
  await page.setInputFiles('#open-wav-input', wav('cq-sp9abc-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun, null, 30000);
  await page.waitForTimeout(1500);
  const time = await page.textContent('#status-time');
  check('L5-12: the time in the status bar has a comma in Polish', /^Czas: \d+,\d s$/.test(time), time);
  await page.evaluate(() => window.__cwTest.stop());
  await wait(() => window.__cw.state === 'idle', null, 30000);

  // L5-B3 and P4: the rule of the contest is in the Context tab, in the language of the page, without the date inside the link
  const de = await t.open({ width: 1200, height: 700, lang: 'de' });
  await de.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); });
  await de.reload();
  await de.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await openSettings(de, 'context');
  await de.selectOption('#contest-select', 'cqww-cw');
  const rule = await de.evaluate(() => ({ inTab: !!document.getElementById('tab-context').querySelector('#contest-rule'), inCard: !!document.getElementById('card-exchange').querySelector('#contest-rule'), text: document.getElementById('rule-text').textContent, source: document.getElementById('rule-source').textContent, stamp: document.getElementById('rule-stamp').textContent }));
  check('L5-P4: the rule is in the Context tab, not in the card', rule.inTab && !rule.inCard, JSON.stringify(rule));
  // (L6-U3: the sentence does not repeat the name of the contest, which is the heading of the block)
  check('L5-B3: the sentence is German and does not repeat the name of the contest', !rule.text.includes('CQ World Wide') && rule.text.includes('Assisted') && rule.text.includes('Hilfsmittel'), rule.text);
  check('L5-B3: the link has no date after it, the date is in its own line', !rule.source.includes('sprawdzono') && rule.source.includes('https://cqww.com/rules/') && /2026-11-21/.test(rule.stamp), JSON.stringify(rule));
  await de.selectOption('#contest-select', 'cqwpx-cw');
  check('L5-B3: another kind of rule is another German sentence', (await de.textContent('#rule-text')).includes('Classic'), await de.textContent('#rule-text'));

  // L5-14: a click inside the open window leaves the focus where it is (Tab goes on from there)
  await de.click('#tab-btn-text');
  const seg = de.locator('#tab-text .segmented:not(#wf-plane) button').first(); // (the plane of an IQ file is inactive without a file)
  // (L6-9: the check is not inside an `if`: a selector that finds nothing fails the test)
  check('L5-14: the group of buttons of the Text tab is there', (await seg.count()) > 0);
  await seg.click();
  check('L5-14: after a click on a group button in the window the focus stays on it', await de.evaluate(() => !!document.activeElement?.closest('.segmented')));

  // Portuguese in both forms
  const br = await t.open({ width: 1200, height: 700, lang: 'pt-BR' });
  check('Portuguese of Brazil: the page is in it', (await br.evaluate(() => window.__cw.lang)) === 'pt-BR' && (await br.evaluate(() => document.documentElement.lang)) === 'pt-BR', await br.evaluate(() => window.__cw.lang));
  const names = await br.locator('#lang-select option').allTextContents();
  check('both Portuguese are in the list, in their own names', names.includes('Português (Brasil)') && names.includes('Português (Portugal)'), names.join());
  const comma2 = await br.evaluate(async () => (await import('./app.js')).number(45.45));
  check('pt-BR writes the decimal comma', comma2 === '45,45', comma2);

  // L5-U6: a phone, Czech, RTTY: the Settings button is a gear when the bar would be four rows
  // (T51.6: the rows of the phone bar are 44 px, the touch target; three rows = 3 x 44 px + 2 gaps of 4 px + 8 px of padding. The earlier limit, 3 x 26 px rows, had
  // been out of date since the bar was four rows high (133 px before T51.4, 123 px after it); the layout now is three rows, which is what the test is about)
  const phone = await t.open({ width: 375, height: 760, lang: 'cs' });
  await phone.click('#mode-rtty-btn');
  await phone.waitForTimeout(300);
  const bar = await phone.evaluate(() => { const bar = document.getElementById('topbar'); const b = document.getElementById('settings-btn'); return { text: b.textContent, label: b.getAttribute('aria-label'), h: bar.offsetHeight, scroll: document.documentElement.scrollWidth > innerWidth }; });
  check('L5-U6: a phone in Czech: the Settings button is a gear with its name for the reader, the bar is not taller than 3 rows, no scrolling sideways', bar.text === '⚙' && bar.label === 'Nastavení' && bar.h <= 3 * 44 + 2 * 4 + 8 + 1 && !bar.scroll, JSON.stringify(bar));

  // L5-U3: the status bar of a phone has a second row, nothing is cut off
  const status = await phone.evaluate(() => { const s = document.querySelector('.statusbar'); return { wrap: getComputedStyle(s).flexWrap, cut: s.scrollWidth > s.clientWidth + 1 }; });
  check('L5-U3: the status bar of a phone wraps and loses nothing at the right', status.wrap === 'wrap' && !status.cut, JSON.stringify(status));

  // L5-U4: the preview lines are two pixels wide (L6-9: measured on the picture, not only that the function exists)
  const pv = await t.open({ width: 1200, height: 700, lang: 'en' });
  await pv.click('#mode-rtty-btn');
  await pv.evaluate(() => window.__cwTest.start());
  await pv.waitForFunction(() => window.__cw.state === 'running' && window.__cw.wf, null, { timeout: 30000 });
  const pbox = await pv.locator('#waterfall').boundingBox();
  await pv.mouse.move(pbox.x + pbox.width * 0.4, pbox.y + 40);
  const lines = await pv.evaluate(() => {
    const w = window.__cw.wf;
    const c = document.getElementById('waterfall');
    const dpr = window.devicePixelRatio || 1;
    w.off.getContext('2d').fillStyle = '#000';
    w.off.getContext('2d').fillRect(0, 0, w.off.width, w.off.height); // a black picture, no tone markers: only the preview is lit
    w.setMarkers([], null);
    w.draw();
    const d = c.getContext('2d').getImageData(0, 0, c.width, c.height - 18 * dpr).data;
    const y = Math.floor(40 * dpr);
    const runs = [];
    let run = 0;
    for (let x = 0; x <= c.width; x++) {
      const i = (y * c.width + x) * 4;
      const lit = x < c.width && d[i] + d[i + 1] + d[i + 2] > 240;
      if (lit) run++;
      else if (run > 0) {
        runs.push(run);
        run = 0;
      }
    }
    return { runs, dpr };
  });
  check('L5-U4: the preview of the pair is two lines, each two pixels wide', lines.runs.length === 2 && lines.runs.every((n) => n === 2 * lines.dpr), JSON.stringify(lines));
  await pv.evaluate(() => window.__cwTest.stop());

  // L5-11: the CJK font of an older build is kept by the service worker when the new build takes over
  const sw = fs.readFileSync(path.join(root, 'web/sw.js'), 'utf8').replace("importScripts('./dist/build-id.js');", "self.CW_BUILD = 'new'; self.CW_MODEL = 'm';");
  const stores = new Map();
  const fakeCaches = {
    async open(name) {
      if (!stores.has(name)) stores.set(name, new Map());
      const m = stores.get(name);
      return { put: async (r, resp) => m.set(typeof r === 'string' ? r : r.url, resp), match: async (r) => m.get(typeof r === 'string' ? r : r.url), keys: async () => [...m.keys()].map((url) => ({ url })), add: async () => {} };
    },
    async keys() { return [...stores.keys()]; },
    async delete(name) { return stores.delete(name); },
  };
  const listeners = {};
  const ctx = vm.createContext({ self: { addEventListener: (type, fn) => (listeners[type] = fn), clients: { claim: async () => {} }, location: { origin: 'http://x' } }, caches: fakeCaches, importScripts: () => {}, URL, Request: class {}, Response, Headers, fetch: async () => { throw new Error('offline'); }, WebAssembly: { validate: () => true }, Uint8Array });
  vm.runInContext(sw, ctx);
  const old = await fakeCaches.open('cw-old');
  await old.put('http://x/fonts/NotoSansCJK-ja.woff2', new Response('FONT-JA'));
  await old.put('http://x/app.js', new Response('OLD-APP'));
  await fakeCaches.open('cw-new');
  let done;
  listeners.activate({ waitUntil: (p) => (done = p) });
  await done;
  const fresh = await fakeCaches.open('cw-new');
  check('L5-11: the CJK font of the old build is in the new cache, the old cache is gone, other old files are not copied', (await (await fresh.match('http://x/fonts/NotoSansCJK-ja.woff2')).text()) === 'FONT-JA' && !(await fresh.match('http://x/app.js')) && !stores.has('cw-old'), [...stores.keys()].join());

  // L6-8: the kept font is renewed from the network (not the HTTP cache) once; a font of this build is not fetched again
  const fetched = [];
  const ctx2 = vm.createContext({
    self: { addEventListener: (type, fn) => (listeners[type] = fn), clients: { claim: async () => {} }, location: { origin: 'http://x' } },
    caches: fakeCaches,
    importScripts: () => {},
    URL,
    Request: class { constructor(r, init) { this.url = r.url ?? r; this.method = r.method ?? 'GET'; this.mode = r.mode ?? 'cors'; this.cache = init?.cache; } },
    Response,
    Headers,
    fetch: async (r) => { fetched.push(r.cache); return new Response('FRESH'); },
    WebAssembly: { validate: () => true },
    Uint8Array,
  });
  vm.runInContext(sw, ctx2);
  const hit = async (url) => {
    const waits = [];
    let answered;
    listeners.fetch({ request: { method: 'GET', url, mode: 'cors' }, respondWith: (p) => (answered = p), waitUntil: (p) => waits.push(p) });
    await answered;
    await Promise.all(waits);
  };
  const ja = 'http://x/fonts/NotoSansCJK-ja.woff2';
  await hit(ja);
  check('L6-8: the font kept from an older build is fetched again with `cache: reload`', fetched.length === 1 && fetched[0] === 'reload', JSON.stringify(fetched));
  const renewed = await fresh.match(ja);
  check('L6-8: the renewed font is the new one and no longer marked as kept', (await renewed.text()) === 'FRESH' && !renewed.headers.get('x-cw-kept'));
  await hit(ja);
  await hit(ja);
  check('L6-8: a font of this build is not fetched on every load', fetched.length === 1, JSON.stringify(fetched));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
