// T51.6, the phone (up to 600 px): the buttons used most are at least 44 x 44 px (360 x 740 and 390 x 844, 16 languages), the bar is three rows,
// the rows stand on one left margin, nothing scrolls sideways, and the scroll position survives a change of the settings tab and the folding of the cards.
// usage: node tools/web/test-phone.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const t = await start('phone', { fakeAudio: true });
const { check } = t;
const LANGS = ['pl', 'en', 'cs', 'de', 'es', 'fr', 'it', 'ja', 'ko', 'nl', 'pt', 'pt-BR', 'ru', 'sv', 'uk', 'zh'];
const SIZES = [[360, 740], [390, 844]];
const MARGIN = 12;
// the most used buttons: Start/Stop, Record, the areas, the modes, Settings, the ranges of the waterfall and its panel, Cards, Clear, Copy, Download, Mark (T59.4)
const TARGETS = ['#run-btn', '#record-btn', '#ws-ragchew-btn', '#ws-contest-btn', '#ws-dx-btn', '#ws-learn-btn', '#mode-one-btn', '#mode-many-btn', '#mode-rtty-btn', '#settings-btn', '#bar-call',
  '#freq-input', '#wf-quick button', '#wf-panel-btn', '#side-toggle', '#clear-btn', '#copy-btn', '#download-btn', '#mark-btn', '#calls-card > summary', '#calls-sort'];
try {
  // one page for a size: it is opened and decodes once, in the first language, and goes through the others (page.setLang)
  await t.each(SIZES, async ([w, h], check) => {
    const bad = [];
    const rowsBad = [];
    const marginBad = [];
    const scrollBad = [];
    const page = await t.open({ width: w, height: h, lang: LANGS[0], touch: true, init: () => { try { localStorage.setItem('cw.mycall', 'SP9XYZ/QRP'); } catch {} } });
    await page.click('[data-ws="contest"]');
    await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    for (const lang of LANGS) {
      if (lang !== LANGS[0]) await page.setLang(lang);
      await page.waitForTimeout(250);
      const r = await page.evaluate(({ targets, margin }) => {
        const out = { small: [], bar: 0, rows: 0, left: [], scrollX: document.documentElement.scrollWidth > innerWidth };
        for (const sel of targets) {
          for (const el of document.querySelectorAll(sel)) {
            const b = el.getBoundingClientRect();
            if (!b.width || !b.height) continue;
            if (b.width < 43.5 || b.height < 43.5) out.small.push(`${sel}:${Math.round(b.width)}x${Math.round(b.height)}`);
          }
        }
        const bar = document.getElementById('topbar');
        out.bar = bar.offsetHeight;
        out.rows = new Set([...bar.querySelectorAll('button, input')].filter((e) => e.getBoundingClientRect().height).map((e) => Math.round(e.getBoundingClientRect().top / 20))).size;
        const left = (sel, text) => {
          const el = document.querySelector(sel);
          if (!el) return null;
          if (text) { const rg = document.createRange(); rg.selectNodeContents(el); return Math.round(rg.getBoundingClientRect().left); }
          return Math.round(el.getBoundingClientRect().left);
        };
        out.left = [['run', left('#run-btn')], ['areas', left('#ws-group')], ['ranges', left('#wf-quick')], ['cards', left('#side-toggle')], ['clear label', left('#clear-btn', true)], ['calls', left('#calls-card')], ['text', left('#decoded-text')]];
        return out;
      }, { targets: TARGETS, margin: MARGIN });
      if (r.small.length) bad.push(`${lang}: ${[...new Set(r.small)].join(' ')}`);
      // three rows of 44 px, the gaps and the padding of the bar
      if (r.bar > 3 * 44 + 2 * 4 + 8 + 1 || r.rows > 3) rowsBad.push(`${lang}: ${r.bar} px, ${r.rows} rows`);
      for (const [name, x] of r.left) if (x === null || Math.abs(x - MARGIN) > 1.5) marginBad.push(`${lang} ${name}: ${x}`);
      if (r.scrollX) scrollBad.push(lang);
    }
    await page.close();
    const tag = `${w} x ${h}`;
    check(`T51.6 ${tag}: the most used buttons are at least 44 x 44 px in all 16 languages`, bad.length === 0, bad.join(' | '));
    check(`T51.6 ${tag}: the bar is three rows of 44 px (with a long callsign) in all 16 languages`, rowsBad.length === 0, rowsBad.join(' | '));
    check(`T51.6 ${tag}: the rows (bar, waterfall strip, Cards, Clear, callsigns, text) start on the common margin of ${MARGIN} px`, marginBad.length === 0, marginBad.join(' | '));
    check(`T51.6 ${tag}: no sideways scrolling in 16 languages`, scrollBad.length === 0, scrollBad.join(','));
  });

  // the text has more of the width than before (the time column and the margins): the text column of a row is at least 270 px at 360 px
  {
    const page = await t.open({ width: 360, height: 740, lang: 'en', touch: true });
    await page.click('[data-ws="contest"]');
    await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    const txt = await page.evaluate(() => { const e = document.querySelector('.row .txt'); return e ? Math.round(e.getBoundingClientRect().width) : 0; });
    check('T51.6: the text column of a row is at least 270 px wide at 360 px (it was 250)', txt >= 270, String(txt));
    const room = await page.evaluate(() => Math.round(document.getElementById('decoded-text').getBoundingClientRect().height));
    check('T51.6: the text pane is at least 45% of the screen high', room >= 0.45 * 740 - 1, String(room));
    await page.close();
  }

  // the settings, full screen: tabs and the close button are 44 px, a tab keeps its scroll position
  {
    const page = await t.open({ width: 390, height: 844, lang: 'en', touch: true });
    await openSettings(page, 'text');
    const small = await page.evaluate(() => [...document.querySelectorAll('#settings-tabs button, #settings-close')].filter((e) => { const b = e.getBoundingClientRect(); return b.width < 43.5 || b.height < 43.5; }).map((e) => `${e.id}:${Math.round(e.getBoundingClientRect().width)}x${Math.round(e.getBoundingClientRect().height)}`));
    check('T51.6: the tabs and the close button of the settings are at least 44 x 44 px', small.length === 0, small.join(' '));
    const setScroll = (y) => page.evaluate((v) => { const b = document.querySelector('#settings-dialog .dialog-body'); b.scrollTop = v; return b.scrollTop; }, y);
    const getScroll = () => page.evaluate(() => document.querySelector('#settings-dialog .dialog-body').scrollTop);
    const got = await setScroll(300);
    check('T51.6: the Appearance tab is long enough to scroll (test set-up)', got > 100, String(got));
    await page.click('#tab-btn-audio');
    check('T51.6: another tab starts at its own place (the top)', (await getScroll()) === 0, String(await getScroll()));
    const audio = await setScroll(40);
    await page.click('#tab-btn-text');
    check('T51.6: back on the first tab, its scroll position is as it was left', Math.abs((await getScroll()) - got) <= 1, `${await getScroll()} vs ${got}`);
    await page.click('#tab-btn-audio');
    check('T51.6: and the other tab keeps its own', Math.abs((await getScroll()) - audio) <= 1, `${await getScroll()} vs ${audio}`);
    await page.click('#tab-btn-text');
    await closeSettings(page);
    await page.click('#settings-btn');
    await page.waitForSelector('#tab-text', { state: 'visible' });
    check('T51.6: after the window is closed and opened again the tab is where it was', Math.abs((await getScroll()) - got) <= 1, `${await getScroll()} vs ${got}`);
    await page.close();
  }

  // the text keeps its place when the cards are folded and opened, and the switch does not jump under the finger
  {
    const page = await t.open({ width: 390, height: 844, lang: 'en', touch: true });
    await page.click('[data-ws="contest"]');
    await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
    await page.waitForTimeout(300);
    const st = await page.evaluate(() => {
      const tr = document.getElementById('decoded-text');
      // more rows than the pane shows (copies of a decoded row: only the scroll position is looked at)
      const row = tr.querySelector('.row');
      for (let i = 0; i < 40; i++) tr.appendChild(row.cloneNode(true));
      tr.scrollTop = Math.max(0, (tr.scrollHeight - tr.clientHeight) / 2);
      return { top: tr.scrollTop, max: tr.scrollHeight - tr.clientHeight };
    });
    check('T51.6: the text is long enough to scroll (test set-up)', st.max > 50, JSON.stringify(st));
    const state = () => page.evaluate(() => ({ text: document.getElementById('decoded-text').scrollTop, toggle: Math.round(document.getElementById('side-toggle').getBoundingClientRect().top), page: window.scrollY }));
    await page.evaluate(() => window.scrollTo(0, 60));
    const a = await state();
    for (const _ of [0, 1]) {
      await page.click('#side-toggle');
      await page.waitForTimeout(150);
    }
    const b = await state();
    check('T51.6: after folding and opening the cards the text is at the same place', Math.abs(a.text - b.text) <= 1, `${a.text} vs ${b.text}`);
    check('T51.6: the Cards switch is at the same place on the screen', Math.abs(a.toggle - b.toggle) <= 2, `${a.toggle} vs ${b.toggle}`);
    await page.click('#calls-card > summary');
    await page.click('#calls-card > summary');
    check('T51.6: after folding and opening the list of callsigns the text is at the same place', Math.abs((await state()).text - a.text) <= 1, `${(await state()).text} vs ${a.text}`);
    await page.close();
  }
} catch (e) {
  console.log('FAIL', e.message);
  process.exitCode = 1;
} finally {
  await t.finish();
}
