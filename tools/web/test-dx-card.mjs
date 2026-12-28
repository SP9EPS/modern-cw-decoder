// FUNC3.4: the measured listening place on the DX card, the switch there and the triangles on the waterfall (the program: `cards::show_measured`,
// `paint_dx_places`). The cards are made here: what the decoder says is tested in cw-lang and cw-web.
// usage: node tools/web/test-dx-card.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { measuredLine, offsetText } from '../../web/cards.js';
import { placeTriangle } from '../../web/waterfall.js';
import { setMode } from './ui.mjs';

const t = await start('dx-card');
const { check } = t;
try {
  // the rules, as the unit tests of the program have them
  const comma = (n) => n.toFixed(1).replace('.', ',');
  check('the offset in words', offsetText(1449, comma) === '+1,4\u00a0kHz' && offsetText(-620, (n) => n.toFixed(1)) === '\u22120.6\u00a0kHz' && offsetText(-100, comma) === 'simplex');
  const words = (k, ...a) => [k, ...a].join(' ');
  check('the line: nothing before an answer', measuredLine({ offset_hz: null, known: 0, recent: 0, trend: null }, words) === '');
  check('the line: the count and the direction', measuredLine({ offset_hz: 1400, known: 3, recent: 4, trend: 'up' }, words) === 'card_dx_count 3 4 · card_dx_up');
  check('the line: no count beside an old place', measuredLine({ offset_hz: null, known: 2, recent: 4, trend: null }, words) === '');
  check('a triangle points at the axis; only the newest shows outside', placeTriangle(0.5, 200, false)[0].join() === '100,0' && placeTriangle(1.2, 200, true)[0][0] === 200 && placeTriangle(1.2, 200, false) === null);

  const page = await t.open({ width: 1280, height: 800, lang: 'en', storage: { ws: 'dx' } });
  const seen = () => page.evaluate(() => {
    const shown = (id) => { const e = document.getElementById(id); return e.getClientRects().length > 0; };
    return { block: shown('dx-measured'), value: document.getElementById('dx-measured-val').textContent, line: document.getElementById('dx-measured-line').textContent, off: shown('dx-read-off'),
      stale: Boolean(document.querySelector('#dx-measured-val .stale')), worked: [...document.querySelectorAll('#dx-worked li')].map((x) => x.textContent), places: window.__cw.wf.places, fresh: window.__cw.wf.placesFresh };
  });
  await page.feed('dxup', { config: { mode: 'fixed', freq_hz: 600, workspace: 'dx', dx_call: 'ZL7DX', dx_listen: true } });
  const cards = (at, listening = undefined) => page.evaluate(([a, l]) => {
    const c = structuredClone(window.__cw.lastCards);
    c.dx.listens_at = a;
    if (l !== undefined) c.dx.listening = l;
    c.dx.worked = [{ clock: '12:00', call: 'SP9XYZ', country: 'Poland', mine: false, partial: false, offset_hz: 1400 }, { clock: '12:01', call: 'DL1ABC', country: null, mine: false, partial: false }];
    window.__cwTest.cardsJson(JSON.stringify(c));
  }, [at, listening]);
  const at = { offset_hz: 1400, t: 0, places: [1400, 1200], known: 3, recent: 4, trend: 'up', moved: false };
  await cards(at);
  let s = await seen();
  check('the switch off: nothing measured is shown', !s.block && s.places.length === 0 && !s.worked.join().includes('kHz'), JSON.stringify(s));
  // T67.46a: "call now" keeps its room, so nothing under it moves for the four seconds it shows
  const free = (on) => page.evaluate((f) => {
    const c = structuredClone(window.__cw.lastCards);
    c.dx.free = f;
    window.__cwTest.cardsJson(JSON.stringify(c));
    const e = document.getElementById('dx-free');
    return { high: document.getElementById('dx-now').getBoundingClientRect().height, next: document.getElementById('dx-worked').getBoundingClientRect().top, shown: getComputedStyle(e).visibility === 'visible' && e.textContent };
  }, on);
  const [off, on] = [await free(false), await free(true)];
  check('T67.46a: "call now" does not move the card', !off.shown && on.shown === 'call now' && off.high === on.high && off.next === on.next, JSON.stringify([off, on]));
  // T67.46d, T67.50: no callsign typed, with one signal and with many: the place of "call now" asks for the callsign, and the card does not move for that either
  const sign = () => page.evaluate(() => {
    const seen = (id) => { const e = document.getElementById(id); return e.getClientRects().length > 0 && getComputedStyle(e).visibility === 'visible' ? e.textContent : ''; };
    return { ask: seen('dx-enter'), free: seen('dx-free'), high: document.getElementById('dx-now').getBoundingClientRect().height };
  });
  const type = (v) => page.locator('#dx-call-input').fill(v);
  await free(false);
  await type('ZL7DX');
  const one = await sign();
  await type('');
  const alone = await sign();
  check('T67.50: one signal and an empty field: the callsign is asked for', !one.ask && alone.ask === 'Enter the DX callsign' && !alone.free && alone.high === one.high, JSON.stringify([one, alone]));
  await setMode(page, 'multi');
  const asks = await sign();
  check('T67.46d: many signals and an empty field: the callsign is asked for', !one.ask && asks.ask === 'Enter the DX callsign' && !asks.free && asks.high === one.high, JSON.stringify([one, asks]));
  await type('Z');
  check('... until the first letter', !(await sign()).ask);
  await type('');
  await free(true);
  const calls = await sign();
  check('... and "call now" is above it', !calls.ask && calls.free === 'call now' && calls.high === one.high, JSON.stringify(calls));
  await free(false);
  await setMode(page, 'fixed');
  await cards(at);
  await page.check('#dx-read-check');
  s = await seen();
  check('the switch of the card is the switch of the settings', await page.evaluate(() => document.getElementById('dx-listen-check').checked && localStorage.getItem('cw.dx_listen') === '1'));
  check('on: the place, its age, the count and the direction', s.block && s.value.startsWith('+1.4\u00a0kHz') && s.line === 'found: 3 of 4 · moving up', JSON.stringify(s));
  check('on: the place of every answer that has one', s.worked[0].includes('SP9XYZ  +1.4\u00a0kHz') && !s.worked[1].includes('kHz'), s.worked.join('|'));
  check('on: the triangles are counted from the DX tone', s.places.join() === '2000,1800' && s.fresh && !s.stale, s.places.join());
  await cards({ ...at, t: -100 });
  s = await seen();
  check('after 120 s: the value and the newest triangle are dimmed', s.stale && !s.fresh && s.places.length === 2, JSON.stringify(s));
  await cards({ ...at, places: [], moved: true });
  s = await seen();
  check('another tone: the old value is dimmed and has no triangle', s.stale && s.places.length === 0 && s.value.startsWith('+1.4'), JSON.stringify(s));
  await cards({ offset_hz: null, t: null, places: [], known: 0, recent: 2, trend: null });
  s = await seen();
  check('no reading: not known, and no triangle', s.value === 'not known' && s.line === 'found: 0 of 2' && s.places.length === 0, JSON.stringify(s));
  await cards(at, { text: 'QRX 5', t: 0 });
  check('QRX: the station does not listen, nothing measured is shown', !(await seen()).block);
  await cards(at, null);
  await setMode(page, 'multi');
  s = await seen();
  check('many signals: the reason instead of the place, no triangle', !s.block && s.off && s.places.length === 0, JSON.stringify(s));
  await setMode(page, 'fixed');
  s = await seen();
  check('... and back: what was measured is forgotten', s.block && !s.off && s.value === 'not known' && s.places.length === 0 && !s.worked.join().includes('kHz'), JSON.stringify(s));
  await page.click('#mode-rtty-btn');
  s = await seen();
  check('RTTY: the reason at once', !s.block && s.off, JSON.stringify(s));
  await page.click('button[data-channel-mode]:not(#mode-rtty-btn)');
  s = await seen();
  check('... and it goes', s.block && !s.off, JSON.stringify(s));
  await cards(at);
  // T67.30: the card says beside its title that it shows the first reading, in every language whole and clear of the button at the right end
  const first = (on) => page.evaluate((x) => {
    const c = structuredClone(window.__cw.lastCards);
    c.dx.unjudged = x || undefined;
    window.__cwTest.cardsJson(JSON.stringify(c));
    const [mark, title, btn] = ['#dx-first', '#card-dx h2', '#dx-replay-btn'].map((q) => document.querySelector(q));
    btn.hidden = false;
    const [m, h, b] = [mark.firstElementChild, title, btn].map((e) => e.getBoundingClientRect());
    return { shown: mark.getClientRects().length > 0, text: mark.textContent, beside: m.left >= h.right && m.left - h.right < 20 && m.right <= b.left && Math.abs((m.top + m.bottom - h.top - h.bottom) / 2) < 6 };
  }, on);
  check('no mark without a second opinion, or when it has judged the card', !(await first(false)).shown);
  let mark = await first(true);
  check('the card shows the first reading: the mark of the exchange card beside the title', mark.shown && mark.text === '1st reading' && mark.beside, JSON.stringify(mark));
  for (const lang of await page.evaluate(() => [...document.getElementById('lang-select').options].map((o) => o.value))) {
    await page.setLang(lang);
    mark = await first(true);
    check(`${lang}: the mark is whole beside the title`, mark.shown && mark.beside, JSON.stringify(mark));
  }
  await page.setLang('en');
  await first(false);
  await page.click('button[data-ws="contest"]');
  check('another area has no triangles', (await seen()).places.length === 0);
  check('no errors of the page', page.errors.length === 0, page.errors.join('; '));

  // the card in every language on a small laptop: nothing runs out of it
  const small = await t.open({ width: 1000, height: 620, lang: 'en', storage: { ws: 'dx', dx_listen: '1' } });
  await small.feed('dxup', { config: { mode: 'fixed', freq_hz: 600, workspace: 'dx', dx_listen: true } });
  await small.evaluate((a) => { const c = structuredClone(window.__cw.lastCards); c.dx.listens_at = a; window.__cwTest.cardsJson(JSON.stringify(c)); }, at);
  for (const lang of await small.evaluate(() => [...document.getElementById('lang-select').options].map((o) => o.value))) {
    await small.setLang(lang);
    const wide = await small.evaluate(() => [...document.querySelectorAll('#dx-now, #dx-now *')].filter((e) => e.scrollWidth > e.clientWidth + 1 && e.clientWidth > 0 && getComputedStyle(e).display !== 'inline').map((e) => e.id || e.className));
    await small.evaluate(() => { document.getElementById('dx-enter').hidden = false; document.getElementById('dx-free').hidden = true; });
    const ask = await small.evaluate(() => { const e = document.querySelector('#dx-enter span'); return e.getClientRects().length === 1 && e.getBoundingClientRect().right <= document.getElementById('dx-now').getBoundingClientRect().right; });
    check(`${lang}: the request for the callsign is one line of the card`, ask);
    const rows = await small.evaluate(() => { const v = document.getElementById('dx-measured-val'); return v.getBoundingClientRect().height < 48; });
    check(`${lang}: the card holds its texts, the age beside the value`, wide.length === 0 && rows, wide.join());
  }

  // T67.46d: the line of the folded cards says "call now" too, and nothing under it moves
  const phone = await t.open({ width: 390, height: 844, lang: 'pl', storage: { ws: 'dx', dxcall: 'ZL7DX' } });
  await phone.feed('dxup', { config: { mode: 'fixed', freq_hz: 600, workspace: 'dx', dx_call: 'ZL7DX' } });
  await phone.evaluate(() => { document.querySelector('.side').dataset.collapsed = '1'; });
  const line = (on) => phone.evaluate((f) => {
    const c = structuredClone(window.__cw.lastCards);
    c.dx.free = f;
    window.__cwTest.cardsJson(JSON.stringify(c));
    const [l, w] = ['dx-line', 'dx-line-free'].map((id) => document.getElementById(id));
    return { high: l.getBoundingClientRect().height, shown: w.getClientRects().length === 1 && getComputedStyle(w).visibility === 'visible' && w.textContent, right: w.getBoundingClientRect().right };
  }, on);
  const [dark, lit] = [await line(false), await line(true)];
  check('T67.46d: the line of the folded cards says "call now"', !dark.shown && lit.shown === 'wołaj teraz' && lit.right <= 390 && dark.high > 0 && dark.high === lit.high, JSON.stringify([dark, lit]));
  // ... nor when the age has two digits; and beside a lit "call now" nothing says that the station did not say where it listens
  const ages = await phone.evaluate(() => {
    const show = (listening, free) => {
      const c = structuredClone(window.__cw.lastCards);
      Object.assign(c.dx, { listening, free, rate_per_hour: 40 });
      window.__cwTest.cardsJson(JSON.stringify(c));
    };
    const now = window.__cw.lastCards.dx.listening.t;
    const high = [3, 23].map((s) => { show({ text: 'UP', t: now - s }, true); return document.getElementById('dx-line').getBoundingClientRect().height; });
    const none = [true, false].map((free) => { show(null, free); return document.getElementById('dx-listens').style.visibility; });
    return { high, none };
  });
  check('... one row whatever the age', ages.high[0] === ages.high[1] && ages.high[0] < 30, JSON.stringify(ages));
  check('... "did not say where" is not beside "call now"', ages.none.join() === 'hidden,', JSON.stringify(ages));
  // T67.46d: many signals on a phone: the callsigns are one row that scrolls sideways, and the text ends above the status bar, which is on the screen
  await setMode(phone, 'multi');
  const room = await phone.evaluate(() => {
    const list = document.getElementById('calls-list');
    const chip = '<button class="chip"><span class="chip-call">DL1ABC</span></button>';
    list.innerHTML = Array.from({ length: 12 }, () => `<div class="chip-wrap">${chip}</div>`).join('');
    const box = (id) => document.getElementById(id).getBoundingClientRect();
    list.scrollLeft = 200;
    return { rows: new Set([...list.children].map((e) => Math.round(e.getBoundingClientRect().top))).size, scrolled: list.scrollLeft, wide: document.documentElement.scrollWidth,
      text: [box('decoded-text').top, box('decoded-text').bottom].map(Math.round), bar: [box('status').top, box('status').bottom].map(Math.round), line: box('dx-line').height };
  });
  check('... many signals: one row of callsigns, and the whole text is on the screen', room.rows === 1 && room.scrolled === 200 && room.wide <= 390 && room.text[1] <= room.bar[0] && room.bar[1] <= 844 && room.text[1] - room.text[0] > 110 && room.line < 60, JSON.stringify(room));
  // ... with the field of the DX callsign empty the line asks for it, as the card does, and stops as it is typed
  const lineAsks = (call) => phone.evaluate((c) => {
    const i = document.getElementById('dx-call-input');
    i.value = c;
    i.dispatchEvent(new Event('input'));
    return document.getElementById('dx-line-enter').getClientRects().length;
  }, call);
  check('... and the line asks for the callsign of the DX station', (await lineAsks('')) === 1 && (await lineAsks('ZL7DX')) === 0);

  // T67.50: a small phone, one signal, no callsign typed, the bar of an alarm open: the button of the proposed callsign says all, so the request is not
  // beside it, the line is one row and the newest row of the text is on the screen; without a proposal the request stands there
  const tiny = await t.open({ width: 360, height: 640, lang: 'pl', touch: true, defaults: true, storage: { ws: 'dx', mode: 'single', dxcall: '', mycall: 'SP9ABC' } });
  await tiny.feed('dx', { config: { mode: 'fixed', freq_hz: 600, workspace: 'dx' } });
  for (const lang of await tiny.evaluate(() => [...document.getElementById('lang-select').options].map((o) => o.value))) {
    await tiny.setLang(lang);
    const lineOf = (suggest, free) => tiny.evaluate(async ([s, f]) => {
      window.__cwTest.inject([{ type: 'mycall', kind: 'exact', channel: 0, t_start: 1, t_end: 2, heard: 'SP9ABC', freq_hz: 600 }]);
      const c = structuredClone(window.__cw.lastCards);
      Object.assign(c.dx, { station: null, suggest: s, free: f });
      window.__cwTest.cardsJson(JSON.stringify(c));
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const seen = (id) => { const e = document.getElementById(id); return e.getClientRects().length > 0 && getComputedStyle(e).visibility === 'visible'; };
      const row = [...document.querySelectorAll('#decoded-text .row')].filter((e) => e.getClientRects().length).at(-1).getBoundingClientRect();
      const bar = document.getElementById('status').getBoundingClientRect().top;
      return { ask: seen('dx-line-enter'), button: seen('dx-line-btn'), free: seen('dx-line-free'), high: document.getElementById('dx-line').getBoundingClientRect().height, alarm: seen('alert-banner'), end: row.bottom, room: Math.min(innerHeight, bar) };
    }, [suggest, free]);
    const [offered, bare] = [await lineOf('ZL7DX', false), await lineOf(null, false)];
    check(`T67.50 ${lang}: 360x640, a proposed callsign: the button alone, in one row, and the newest text is on the screen`, offered.button && !offered.ask && !offered.free && offered.high > 0 && offered.high < 40 && offered.alarm && offered.end <= offered.room + 1, JSON.stringify(offered));
    check(`T67.50 ${lang}: ... without a proposal the request`, bare.ask && !bare.button, JSON.stringify(bare));
  }
  const both = await tiny.evaluate(() => {
    const c = structuredClone(window.__cw.lastCards);
    Object.assign(c.dx, { station: null, suggest: 'ZL7DX', free: true });
    window.__cwTest.cardsJson(JSON.stringify(c));
    return ['dx-line-free', 'dx-line-btn', 'dx-line-enter'].map((id) => document.getElementById(id).getClientRects().length > 0).join();
  });
  check('T67.50: a lit "call now" stands beside the button', both === 'true,true,false', both);
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
