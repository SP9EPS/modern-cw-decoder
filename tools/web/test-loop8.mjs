// The fixes of the eighth review loop on the page: the bar gives way in one order at every width, while
// receiving, recording and with an overload, and takes back what it dropped; the label of the recording button; the hint beside the
// card; Esc in the callsign field; the zone sign on the card; the same alarm list as the program.
// usage: node tools/web/test-loop8.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('loop8', { fakeAudio: true });
const { check } = t;
const CODES = ['pl', 'en', 'de', 'es', 'fr', 'it', 'pt-BR', 'pt', 'ru', 'uk', 'cs', 'nl', 'sv', 'ja', 'zh', 'ko'];
/** What the bar shows now: the rows, the form of the file button, the meter, the word of the recording button and the speed. */
const signature = (p) =>
  p.evaluate(() => {
    const shown = (sel) => {
      const el = document.querySelector(sel);
      return !!el && el.getClientRects().length > 0 && getComputedStyle(el).display !== 'none' && getComputedStyle(el).visibility !== 'hidden';
    };
    const bar = document.getElementById('topbar');
    const left = document.getElementById('bar-main').getBoundingClientRect();
    const right = document.getElementById('bar-end').getBoundingClientRect();
    return [
      right.top > left.top + 12 ? '2rows' : '1row',
      document.getElementById('open-wav-btn').dataset.form || '-',
      shown('#level-meter') ? 'meter' : '-',
      bar.classList.contains('fit-rec-dot') ? 'dot' : 'word',
      shown('#speed-readout') ? 'speed' : '-',
    ].join(' ');
  });
const settle = (p) => p.waitForTimeout(260);
try {
  const bad = [];
  const widths = [900, 1000, 1100, 1280];
  for (const code of process.env.L8_QUICK ? ['en', 'uk'] : CODES) {
    for (const width of widths) {
      const p = await t.open({ width, height: 700, lang: code, permissions: ['microphone'] });
      await p.evaluate(() => localStorage.setItem('cw.mycall', 'SP9XYZ'));
      await p.reload();
      await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
      await settle(p);
      const tag = `${code}@${width}`;
      const idle = await signature(p);
      await p.click('#run-btn');
      await p.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 20000 });
      await settle(p);
      const running = await signature(p);
      // the signal: the speed and the level change all the time and an overload comes and goes; the plan must not
      await p.evaluate(() => {
        window.__cw.wpm = 25;
        window.__cw.clipUntil = performance.now() + 60000;
      });
      await settle(p);
      const clipping = await signature(p);
      const word = await p.evaluate(() => {
        const el = document.getElementById('clip-indicator');
        const r = el.getBoundingClientRect();
        return { shown: el.getClientRects().length > 0, inside: r.right <= innerWidth && r.left >= 0 };
      });
      await p.evaluate(() => { window.__cw.clipUntil = 0; });
      await settle(p);
      const quiet = await signature(p);
      await p.click('#record-btn');
      await p.waitForTimeout(1500);
      const recording = await signature(p);
      const label = await p.evaluate(() => document.getElementById('record-btn').getAttribute('aria-label'));
      await p.click('#record-btn');
      await p.waitForTimeout(800);
      await p.click('#run-btn');
      await p.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 20000 });
      await settle(p);
      const after = await signature(p);
      if (running !== idle && !(width <= 1000 && recording)) {
        // the word "Start" and "Stop" differ in width: only the rows may not change
        if (running.split(' ')[0] !== idle.split(' ')[0]) bad.push(`${tag}: rows ${idle} -> ${running}`);
      }
      if (clipping !== quiet) bad.push(`${tag}: the overload changes the bar: ${quiet} -> ${clipping}`);
      // the word is part of the meter: where the meter was given up for room (the program has the same order) it goes with it
      if (clipping.includes('meter') && (!word.shown || !word.inside)) bad.push(`${tag}: the overload word is not seen (${JSON.stringify(word)})`);
      if (after !== idle) bad.push(`${tag}: the bar did not come back: ${idle} -> ${after}`);
      if (label !== null) bad.push(`${tag}: stale aria-label ${label}`);
      if (recording.split(' ')[0] !== '1row' && idle.split(' ')[0] === '1row' && width >= 1000) {
        // two rows are allowed only when even the smallest form does not fit
        if (!recording.includes('dot') || !recording.includes('icon')) bad.push(`${tag}: two rows with room to give: ${recording}`);
      }
      await p.context().close();
    }
  }
  check('the bar is one plan at every width while receiving, recording and with an overload, and comes back', bad.length === 0, bad.slice(0, 12).join(' | '));

  // L8-d7: the sign of a wrong zone takes no width, the field keeps its row
  {
    const p = await t.open({ width: 1000, height: 700, lang: 'en' });
    await p.evaluate(() => { localStorage.setItem('cw.ws', 'contest'); localStorage.setItem('cw.mycall', 'SP9XYZ'); });
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await p.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    const tops = () => p.$$eval('#exchange-fields .xarea.run .xf', (els) => els.map((e) => Math.round(e.getBoundingClientRect().top)));
    const before = await tops();
    await p.evaluate(() => {
      const x = window.__cw.sideCards.data.exchange;
      x.run.zone_ok = false;
      x.run.zone_note = { zone: 15, call: 'DL1ABC', allowed: [14] };
      window.__cw.sideCards.render();
    });
    const after = await tops();
    check('L8-d7: the wrong-zone sign does not move the fields to another row', before.length >= 3 && JSON.stringify(before) === JSON.stringify(after), `${before} -> ${after}`);
    const colour = await p.evaluate(() => {
      const s = document.querySelector('.warn-mark');
      return s && getComputedStyle(s).position;
    });
    check('R5 RU-12 (was L8-d7): the sign stands beside the number, in the row, not over the caption', colour === 'static', String(colour));
    await p.context().close();
  }

  // L8-d5, L8-d6: one list of alarms as the program's, one row per transmission and kind
  {
    const p = await t.open({ width: 1200, height: 700, lang: 'en' });
    await p.evaluate(() => localStorage.setItem('cw.mycall', 'SP9XYZ'));
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await p.evaluate(() => {
      const ev = (t0, t_para, kind) => ({ type: 'mycall', kind, channel: 0, t_start: t0, t_end: t0 + 1, t_para, heard: 'SP9XYZ', freq_hz: 600 });
      window.__cwTest.inject([{ type: 'opened', channel: 0, freq_hz: 600, time_s: 0 }, ev(14, 10, 'exact'), ev(20, 10, 'exact'), ev(50, 45, 'exact'), ev(51, 45, 'partial')]);
    });
    const rows = await p.$$eval('#alert-list li', (els) => els.map((e) => ({ text: e.textContent, title: e.title })));
    check('L8-d6: two hits in one transmission are one row; another kind or transmission is its own', rows.length === 3, JSON.stringify(rows.map((r) => r.text)));
    check('L8-d5: a row is one line: sign, the sentence of the banner with the quotation marks of the language, kind in the tooltip', rows.every((r) => /^[●◐○] "SP9XYZ" +\d\d:\d\d:\d\d +600 Hz$/.test(r.text) && /YOUR CALLSIGN|Part of your callsign|Possibly/.test(r.title)), JSON.stringify(rows));
    await p.context().close();
  }

  // L8-e3: at night the sliders have the colour of the page, not the browser's blue
  {
    const p = await t.open({ width: 1200, height: 700, lang: 'en', theme: 'night' });
    const c = await p.evaluate(() => {
      const slider = document.querySelector('input[type="range"]');
      return { accent: getComputedStyle(slider).accentColor, call: getComputedStyle(document.documentElement).getPropertyValue('--call').trim() };
    });
    check('L8-e3: the sliders take the accent of the page at night', c.accent !== 'auto' && /rgb\(220, 162, 80\)|#dca250/i.test(c.accent), JSON.stringify(c));
    await p.context().close();
  }

  // L8-C13: Esc in the Settings puts away the callsign being typed
  {
    const p = await t.open({ width: 1200, height: 700, lang: 'en' });
    await p.evaluate(() => localStorage.removeItem('cw.mycall'));
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    await p.click('#settings-btn');
    await p.click('#my-call-input').catch(() => p.evaluate(() => document.getElementById('my-call-input').focus()));
    await p.evaluate(() => document.getElementById('my-call-input').focus());
    await p.keyboard.type('dl1abc');
    await p.keyboard.press('Escape');
    await p.waitForTimeout(300);
    const saved = await p.evaluate(() => ({ my: window.__cw.myCall, stored: localStorage.getItem('cw.mycall') }));
    check('L8-C13: Esc in the Settings does not save the callsign being typed', !saved.my && !saved.stored, JSON.stringify(saved));
    await p.context().close();
  }

  // decision 3: a shift change keeps the mark tone
  {
    const p = await t.open({ width: 1200, height: 700, lang: 'en' });
    await p.evaluate(() => { localStorage.setItem('cw.rtty', '1'); localStorage.setItem('cw.rtty-center', '2210'); localStorage.setItem('cw.rtty-shift', '170'); });
    await p.reload();
    await p.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
    const mark = () => p.evaluate(() => Number(document.getElementById('freq-input').value));
    const m0 = await mark();
    await p.evaluate(() => { const s = document.getElementById('rtty-shift-preset'); s.value = '425'; s.dispatchEvent(new Event('change')); });
    const m1 = await mark();
    await p.evaluate(() => { const s = document.getElementById('rtty-shift'); s.value = '200'; s.dispatchEvent(new Event('change')); });
    const m2 = await mark();
    check('a shift button and the free shift field keep the mark tone', m0 === 2125 && m1 === m0 && m2 === m0, `${m0} ${m1} ${m2}`);
    await p.context().close();
  }
} finally {
  await t.finish();
}
