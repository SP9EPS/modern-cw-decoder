// The fixes of the sixth review loop on the page: callsigns in the monospace font in Japanese,
// Chinese and Korean, the zone sign in the text, the manual exchange hidden when a contest is chosen, the same order of what the
// bar drops as the program, the state while a file plays and after it, the narrow forms of the exchange with the sender and a
// colon, the card pinned to the CQ station (S&P) and the run of the operator who is the CQ station.
// usage: node tools/web/test-loop6.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';
import path from 'node:path';
import { root } from './harness.mjs';

const t = await start('loop6', { fakeAudio: true });
const { check } = t;
const wav = (name) => path.join(root, 'testdata/web', name);
const CODES = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
try {
  const page = await t.open({ width: 1200, height: 700, lang: 'en' });
  const wait = (fn, arg, timeout = 20000) => page.waitForFunction(fn, arg, { timeout });

  // L6-B2: callsigns in the chips, the big card and the notes are monospace in every language (the CJK rules were more specific)
  const fonts = await page.evaluate((codes) => {
    const out = {};
    for (const code of codes) {
      document.documentElement.lang = code === 'zh' ? 'zh-Hans' : code;
      const make = (tag, cls) => {
        const el = document.createElement(tag);
        el.className = cls;
        document.body.append(el);
        const f = getComputedStyle(el).fontFamily;
        el.remove();
        return /monospace/.test(f);
      };
      out[code] = [make('button', 'chip'), make('button', 'big'), make('input', 'note-input'), make('span', 'mono')];
    }
    document.documentElement.lang = 'en';
    return out;
  }, CODES);
  const bad = Object.entries(fonts).filter(([, v]) => v.some((x) => !x)).map(([k]) => k);
  check('L6-B2: chips, big card, notes and .mono are monospace in all 16 languages', bad.length === 0, bad.join());

  // L6-P1: the zone warning is a red sign after the last character of its transmission, and stays after a revision
  const mark = await page.evaluate(() => {
    const ev = (type, o) => ({ type, ...o });
    const chars = [...'S52AB 5NN 15'].map((c, i) => ev('char', { channel: 0, time_s: 10 + i * 0.1, text: c, conf: 1, alt: null, alt_prob: 0 }));
    window.__cwTest.inject([ev('opened', { channel: 0, freq_hz: 600, time_s: 0 }), ev('paragraph', { channel: 0, t_start: 10, clock: '12:00:10' }), ...chars]);
    window.__cwTest.inject([ev('zone', { channel: 0, t_end: 11.2, warnings: [{ call: 'DL1ABC', zone: 15, allowed: [14] }] })]);
    const body = () => document.querySelector('#decoded-text .row .txt');
    const lastIsMark = () => body().lastElementChild?.classList.contains('zone-mark');
    const before = { last: lastIsMark(), title: body().querySelector('.zone-mark')?.title, count: body().querySelectorAll('.zone-mark').length };
    window.__cwTest.inject([ev('revision', { channel: 0, t_start: 10, t_end: 11.2, raw: 'S52AB 5NN 15', ctx: 'S52AB 5NN 15', alternatives: [] })]);
    return { before, after: lastIsMark(), count: body().querySelectorAll('.zone-mark').length, text: window.__cwTest.text() };
  });
  check('L6-P1: a sign after the last character, with the warning in its title', mark.before.last && mark.before.count === 1 && /15.*DL1ABC.*14/.test(mark.before.title ?? ''), JSON.stringify(mark.before));
  check('L6-P1: ... still after the last character when a revision replaced them, once, and not in the copied text', mark.after && mark.count === 1 && !mark.text.includes('⚠'), JSON.stringify(mark));

  // L6-P4: the manual exchange is chosen only when no contest is
  await page.click('#ws-contest-btn').catch(async () => page.evaluate(() => document.getElementById('ws-contest-btn')?.click()));
  await openSettings(page, 'context');
  await page.selectOption('#contest-select', 'cqww-cw');
  check('L6-P4: with a contest chosen the manual exchange is not there', await page.isHidden('#exchange-field'));
  const rule = await page.evaluate(() => ({ text: document.getElementById('rule-text').textContent, name: document.getElementById('rule-name').textContent }));
  check('L6-U3: the name of the contest is once in the block (its heading), not in the sentence', rule.name.includes('CQ World Wide') && !rule.text.includes('CQ World Wide'), JSON.stringify(rule));
  await page.selectOption('#contest-select', '');
  check('L6-P4: with the manual exchange the choice is there', await page.isVisible('#exchange-field'));
  await closeSettings(page);

  // L6-P5 and the decision after loop 6: the button for a file is never dropped from 760 px (whole, "WAV…" or the folder icon),
  // the speed stays at 1000 px, and the bar does not scroll
  const orderBad = [];
  const seen = {};
  for (const code of CODES) {
    const p = await t.open({ width: 1000, height: 700, lang: code });
    const r = await p.evaluate(() => {
      const vis = (id) => {
        const el = document.getElementById(id) ?? document.querySelector(id);
        return !!el && el.getClientRects().length > 0 && getComputedStyle(el).display !== 'none';
      };
      const b = document.getElementById('open-wav-btn');
      return { wav: vis('open-wav-btn'), form: b.dataset.form, speed: vis('.speed-readout'), hs: document.documentElement.scrollWidth - innerWidth };
    });
    seen[code] = r.wav ? r.form : '-';
    if (!r.wav) orderBad.push(`${code}:no-button`);
    // the speed is in the bar in every language at 1000 px
    if (!r.speed) orderBad.push(`${code}:no-speed`);
    if (r.hs > 0) orderBad.push(`${code}:scrolls`);
  }
  check('L6-P5: at 1000 px the button for a file (whole, short or the icon) and the speed are in the bar in every language, no scrolling', orderBad.length === 0, `${orderBad.join()} ${JSON.stringify(seen)}`);
  console.log('INFO the form of the button for a file at 1000 px:', JSON.stringify(seen));

  // L6-U6: the state while a file plays is not "Listening"; after it, over a stopped capture, the status says the capture is stopped
  const text = (key) => page.evaluate(async (k) => (await import('./strings.js')).text('en', k), key);
  await page.evaluate(() => window.__cwTest.start());
  await wait(() => window.__cw.state === 'running');
  check('L6-U6: a capture says "Listening"', (await page.textContent('#status-state')) === (await text('state_running')));
  await page.setInputFiles('#open-wav-input', wav('cq-sp9abc-8k.wav'));
  await wait(() => window.__cw.state === 'running' && window.__cw.wavRun, null, 30000);
  check('L6-U6: a file that plays says so, not "Listening"', (await page.textContent('#status-state')) === (await text('state_file')), await page.textContent('#status-state'));
  await wait(() => window.__cw.state === 'idle', null, 60000);
  check('L6-U6: after the file the status says that the capture is stopped', (await page.textContent('#status-state')) === (await text('state_capture_stopped')), await page.textContent('#status-state'));
  await page.click('#clear-btn');

  // decision 4 and 1 on the page: the card of S&P is the CQ station's; the operator who runs sees the callers
  const sp = await t.open({ width: 1200, height: 700, lang: 'en' });
  await sp.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.setItem('cw.mycall', 'SP9XYZ'); });
  await sp.reload();
  await sp.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await sp.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const callOf = async (p, area = 'run') => p.$$eval(`#exchange-fields .xarea.${area} .big`, (els) => els.map((e) => e.textContent));
  check('S&P: the card is the CQ station (DL1ABC)', (await callOf(sp)).join() === 'DL1ABC,5NN,15', (await callOf(sp)).join());
  const prev = await sp.$$eval('#exchange-previous li', (els) => els.map((e) => e.textContent));
  check('S&P: the answers of the other stations are in the list, with the sender and a colon', prev.length >= 2 && prev.every((l) => /^\d\d:\d\d:\d\d {2}[A-Z0-9?]+: 5NN \d+$/.test(l)) && prev.some((l) => /OK1ABC: 5NN 15/.test(l)), prev.join(' | '));
  const run = await t.open({ width: 1200, height: 700, lang: 'en' });
  await run.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.setItem('cw.mycall', 'DL1ABC'); });
  await run.reload();
  await run.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await run.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  check('a run (the own callsign is the CQ station): the card is the last caller (S52AB)', (await callOf(run, 'caller'))[0] === 'S52AB', (await callOf(run, 'caller')).join());

  // decision after loop 6 (item 1): with no callsign of the own the card stays pinned to the CQ station and a hint beside it says
  // where to enter the callsign; the hint is gone as soon as one is set, in every language
  const hintOf = (p) => p.evaluate(() => { const h = document.getElementById('exchange-call-hint'); return { shown: h.getClientRects().length > 0 && getComputedStyle(h).display !== 'none', text: h.textContent }; });
  check('hint: hidden while a callsign is set (S&P)', !(await hintOf(sp)).shown && !(await hintOf(run)).shown);
  const { STRINGS } = await import('../../web/strings.js');
  const anon = await t.open({ width: 1200, height: 700, lang: 'en' });
  await anon.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.removeItem('cw.mycall'); });
  await anon.reload();
  await anon.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await anon.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  let h = await hintOf(anon);
  check('hint: with no callsign the card is the CQ station\'s as before and the hint is beside it', h.shown && h.text === 'Enter your callsign' && (await callOf(anon)).join() === 'DL1ABC,5NN,15', JSON.stringify([h, await callOf(anon)]));
  await openSettings(anon, 'mycall');
  await anon.fill('#my-call-input', 'SP9XYZ');
  await anon.dispatchEvent('#my-call-input', 'change');
  await anon.waitForFunction(() => window.__cw.myCall === 'SP9XYZ');
  await closeSettings(anon);
  check('hint: hidden as soon as a callsign is set', !(await hintOf(anon)).shown);
  await anon.evaluate(() => localStorage.removeItem('cw.mycall'));
  await openSettings(anon, 'mycall');
  await anon.fill('#my-call-input', '');
  await anon.dispatchEvent('#my-call-input', 'change');
  await anon.waitForFunction(() => window.__cw.myCall === '');
  await closeSettings(anon);
  check('hint: and back when the callsign is cleared', (await hintOf(anon)).shown);
  const hintBad = [];
  for (const code of CODES) {
    const table = code === 'pl' || code === 'en' ? STRINGS[code] : (await import(`../../web/lang/${code}.js`)).default;
    const p = await t.open({ width: 1200, height: 700, lang: code });
    await p.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.removeItem('cw.mycall'); });
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    const r = await hintOf(p);
    if (!(r.shown && r.text === table.card_exchange_call_hint && r.text.length > 5)) hintBad.push(`${code}:${JSON.stringify(r)}`);
    await p.context().close();
  }
  check('hint: in all 16 languages, in the language of the page', hintBad.length === 0, hintBad.join(' '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
