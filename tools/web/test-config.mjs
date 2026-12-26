// The configurable items of the page (review of 2026-11-29, K1 to K9): input channel, waterfall
// span, RTTY presets, watched callsigns, text history, callsign list, colours.
// usage: node tools/web/test-config.mjs
import { start } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced, setMode, choose } from './ui.mjs';

const t = await start('config');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });

  // AFC is live: no "next start" note, and the checkbox is not locked while a session runs
  await openSettings(page, 'decoder');
  check('AFC: the checkbox has no "applies at the next start" title', (await page.getAttribute('#afc-field label', 'title')) === null && !(await page.evaluate(() => document.getElementById('afc-field').innerHTML.includes('afc_tip'))));
  await closeSettings(page);

  // K1: the input channel
  await openSettings(page, 'audio');
  check('K1: the input channel choice is on the Audio tab, left by default', (await page.inputValue('#input-channel')) === 'left' && (await page.locator('#input-channel option').count()) === 3);
  await choose(page, '#input-channel', 'mix');
  check('K1: the choice is remembered', (await page.evaluate(() => localStorage.getItem('cw.inch'))) === 'mix');
  await choose(page, '#input-channel', 'left');
  await closeSettings(page);

  // K2: the span of the waterfall
  await openSettings(page, 'text');
  await choose(page, '#wf-span', 'cw');
  await closeSettings(page);
  const cw = await page.evaluate(() => {
    const w = window.__cw.wf;
    return { span: w.span, v700: w.viewFracOfHz(700), back: w.toImageFrac(w.viewFracOfHz(700)) - w.fracOfHz(700), v2000: w.viewFracOfHz(2000), ticks: w.ticks().map((x) => x.label) };
  });
  check('K2: the narrow CW span crops the picture', cw.span === 'cw' && cw.v700 > 0 && cw.v700 < 1 && cw.v2000 > 1, JSON.stringify(cw));
  check('K2: the position maps back to the same frequency', Math.abs(cw.back) < 1e-9);
  check('K2: the axis has its own ticks (300 ... 1200 Hz)', cw.ticks[0] === '300' && cw.ticks.at(-1) === '1200 Hz' && cw.ticks.length === 10, cw.ticks.join());
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded && window.__cw.wf, null, { timeout: 30000 });
  check('K2: the span is remembered', (await page.evaluate(() => window.__cw.wf.span)) === 'cw');
  // C9: RTTY with the narrow span: the span widens, the tones and the centre are in view; CW is as chosen
  await page.click('#mode-rtty-btn');
  const rtty = await page.evaluate(() => {
    const w = window.__cw.wf;
    const m = w.markers.map((x) => w.viewFracOfHz(x.hz));
    return { chosen: w.span, shown: w.shownSpan(), n: m.length, all: m.every((v) => v > 0 && v < 1) };
  });
  check('C9: RTTY widens the narrow span so that both tones are in view', rtty.chosen === 'cw' && rtty.shown === 'full' && rtty.n === 2 && rtty.all, JSON.stringify(rtty));
  await page.click('#mode-one-btn');
  check('C9: back in CW the chosen span is drawn again', (await page.evaluate(() => window.__cw.wf.shownSpan())) === 'cw');
  await openSettings(page, 'text');
  await choose(page, '#wf-span', 'full');
  await closeSettings(page);
  const full = await page.evaluate(() => ({ cols: window.__cw.wf.g.cols, top: window.__cw.wf.g.hz_at_left + window.__cw.wf.g.hz_span, ticks: window.__cw.wf.ticks().length }));
  check('K2: the whole band reaches the RTTY tones above 3400 Hz', full.top > 3900, JSON.stringify(full));

  // an old or odd stored pair: the centre is fitted, shift, rate and polarity stay (the program does the same)
  {
    const stored = await t.open({ width: 1100, height: 700, init: () => {
      try {
        const set = (k, v) => localStorage.setItem(`cw.${k}`, v);
        set('rtty-center', '3800'); set('rtty-shift', '850'); set('rtty-baud', '50'); set('rtty-reverse', '1'); set('rtty', '1');
      } catch {}
    } });
    const got = await stored.evaluate(() => ['rtty-center', 'rtty-shift', 'rtty-baud'].map((id) => document.getElementById(id).value).concat(document.getElementById('rtty-reverse').checked));
    check('L3: a stored pair out of band keeps the shift, the rate and the polarity and fits the centre', got.join() === '3475,850,50,true', got.join());
    const old = await t.open({ width: 1100, height: 700, init: () => { try { localStorage.setItem('cw.rtty-center', '2210'); localStorage.setItem('cw.rtty-shift', '170'); } catch {} } });
    check('L3: a stored centre of an old page loads as it was (the mark shows 2125)', (await old.evaluate(() => document.getElementById('rtty-center').value)) === '2210' && (await old.evaluate(() => document.getElementById('rtty-mark').value)) === '2125');
    await stored.context().close(); await old.context().close();
  }

  // U1: the status bar says whether the AFC is on in CW (not in RTTY, checked below)
  {
    const afc = () => page.textContent('#status-afc');
    const before = await afc();
    await openSettings(page, 'audio');
    await page.click('#afc-check');
    const flipped = await afc();
    await page.click('#afc-check');
    check('U1: the status bar says "AFC wł." / "AFC wył." and follows the switch', new Set([before, flipped]).size === 2 && [before, flipped].every((x) => x === 'AFC wł.' || x === 'AFC wył.') && (await afc()) === before, `${before} ${flipped}`);
    await closeSettings(page);
  }

  // K3: RTTY presets, the free fields are in Advanced
  await page.click('#mode-rtty-btn');
  await page.waitForFunction(() => document.getElementById('status-mode').textContent.includes('RTTY'));
  check('U1: in RTTY the status bar says nothing about the AFC (the RTTY receiver has none)', (await page.textContent('#status-afc')) === '');
  await openSettings(page, 'decoder');
  const rttyShiftOptions = await page.locator('#rtty-shift-preset option').allTextContents();
  await choose(page, '#rtty-baud-preset', '50');
  await choose(page, '#rtty-shift-preset', '200');
  check('K3: a preset sets the rate and the shift', (await page.inputValue('#rtty-baud')) === '50' && (await page.inputValue('#rtty-shift')) === '200');
  await openAdvanced(page, 'rtty');
  await page.fill('#rtty-baud', '46');
  await page.dispatchEvent('#rtty-baud', 'change');
  check('K3: a typed rate that is no preset is "own"', (await page.inputValue('#rtty-baud-preset')) === 'own');
  check('K3: the wide shifts of 425 and 850 Hz are offered (the receiver supports 50-900 Hz)', ['425 Hz', '850 Hz'].every((x) => rttyShiftOptions.includes(x)));
  await page.evaluate(() => { const c = document.getElementById('rtty-center'); c.value = '3800'; });
  await choose(page, '#rtty-shift-preset', '850');
  check('K3: a wide shift preset moves the centre so that both tones fit', (await page.inputValue('#rtty-shift')) === '850' && Number(await page.inputValue('#rtty-center')) <= 3475);
  check('K3: ... and the status line says where the mark went', (await page.textContent('#status-note')).includes('Mark przesunięty do'), await page.textContent('#status-note'));
  // the free shift field and the mark field reject what would put a tone out of band (nothing is fitted)
  await page.fill('#rtty-mark', '3700');
  await page.dispatchEvent('#rtty-mark', 'change');
  check('L3: a mark that puts the space tone out of band is rejected (850 Hz, mark 3700)', Number(await page.inputValue('#rtty-mark')) === 3050 && (await page.textContent('#status-note')) === 'ton poza pasmem', `${await page.inputValue('#rtty-mark')} ${await page.textContent('#status-note')}`);
  await page.fill('#rtty-mark', '1000');
  await page.dispatchEvent('#rtty-mark', 'change');
  check('L3: a mark in band is taken, the centre follows (NOR: centre = mark + shift/2)', (await page.inputValue('#rtty-center')) === '1425' && (await page.textContent('#status-model')).endsWith('Mark 1000 Hz'));
  await openAdvanced(page, 'rtty');
  await page.fill('#rtty-shift', '900');
  await page.dispatchEvent('#rtty-shift', 'change');
  // decision 3 of review loop 8: the shift change keeps the mark (1000 Hz), so the centre is mark + shift/2 (it was kept at 1425 before)
  check('L3: a free shift that fits is taken and the mark stays', (await page.inputValue('#rtty-shift')) === '900' && (await page.inputValue('#rtty-center')) === '1450' && (await page.inputValue('#rtty-mark')) === '1000');
  await choose(page, '#rtty-shift-preset', '200');
  await page.fill('#rtty-mark', '3700');
  await page.dispatchEvent('#rtty-mark', 'change');
  check('L3: the highest mark for a 200 Hz shift is 3700 Hz (the space tone at 3900 Hz)', (await page.inputValue('#rtty-center')) === '3800' && (await page.textContent('#status-model')).endsWith('Mark 3700 Hz'));
  await page.fill('#rtty-shift', '300');
  await page.dispatchEvent('#rtty-shift', 'change');
  check('L3: a free shift that would put a tone out of band is rejected, the field shows the shift in force', (await page.inputValue('#rtty-shift')) === '200' && (await page.inputValue('#rtty-center')) === '3800' && (await page.textContent('#status-note')) === 'ton poza pasmem', `${await page.inputValue('#rtty-shift')} ${await page.textContent('#status-note')}`);
  // NOR/REV keeps the pair (the centre), only mark and space swap
  await page.check('#rtty-reverse');
  check('L3: REV swaps mark and space, the centre stays', (await page.inputValue('#rtty-center')) === '3800' && (await page.inputValue('#rtty-mark')) === '3900');
  await page.uncheck('#rtty-reverse');
  await choose(page, '#rtty-shift-preset', '170');
  await choose(page, '#rtty-baud-preset', '45.45');
  await closeSettings(page);
  await page.click('#mode-one-btn');

  // K5 and K7: the text history and the callsign list
  await openSettings(page, 'text');
  await openAdvanced(page, 'text');
  check('K5/K7: the history, the number of callsigns and the fading time are in Advanced', (await page.isVisible('#history-input')) && (await page.isVisible('#chips-input')) && (await page.isVisible('#fade-input')));
  check('K5: the history is 4000 characters by default on the page, as in the program', (await page.inputValue('#history-input')) === '4000');
  await page.fill('#chips-input', '99');
  await page.dispatchEvent('#chips-input', 'change');
  check('K7: the number of callsigns is limited to 40', (await page.inputValue('#chips-input')) === '40');
  await page.fill('#chips-input', '12');
  await page.dispatchEvent('#chips-input', 'change');
  await closeSettings(page);
  // the history cuts old rows
  const kept = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    for (let r = 0; r < 20; r++) {
      tr.startParagraph({ channel: 0, t_start: r * 10, clock: '00:00:00' });
      for (let i = 0; i < 100; i++) tr.addChar({ channel: 0, text: 'E', conf: 0.9, time_s: r * 10 + i * 0.05 });
    }
    const before = tr.rows.length;
    tr.setHistory(500);
    return { before, after: tr.rows.length, chars: tr.rows.reduce((n, row) => n + row.text.length, 0) };
  });
  check('K5: a history of 500 characters keeps the newest rows only', kept.before === 20 && kept.after <= 6 && kept.after >= 1 && kept.chars <= 500, JSON.stringify(kept));
  // C8: the limit works while text arrives (it used to fire only after several times the limit), per channel
  const live = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.setHistory(500);
    const max = { 0: 0, 1: 0 };
    for (let r = 0; r < 60; r++) {
      for (const ch of [0, 1]) {
        tr.startParagraph({ channel: ch, t_start: 1000 + r * 10, clock: '00:00:00' });
        for (let i = 0; i < 100; i++) tr.addChar({ channel: ch, text: 'E', conf: 0.9, time_s: 1000 + r * 10 + i * 0.05 });
        max[ch] = Math.max(max[ch], tr.rows.filter((x) => x.channel === ch).reduce((n, x) => n + x.text.length, 0));
      }
    }
    const per = (ch) => tr.rows.filter((x) => x.channel === ch).reduce((n, x) => n + x.text.length, 0);
    return { max, c0: per(0), c1: per(1) };
  });
  check('C8: a 500-character history stays near its length while text arrives, for each channel', live.max[0] <= 500 + 1000 + 150 && live.max[1] <= 500 + 1000 + 150 && live.c0 > 0 && live.c1 > 0, JSON.stringify(live));
  const silent = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.setHistory(0);
    tr.rows.splice(0).forEach((r) => r.el.remove());
    tr.last.clear();
    tr.setHistory(500);
    tr.startParagraph({ channel: 7, t_start: 0, clock: '00:00:00' }); // one early row, then nothing more
    for (let i = 0; i < 100; i++) tr.addChar({ channel: 7, text: 'T', conf: 0.9, time_s: i * 0.05 });
    for (let r = 0; r < 40; r++) {
      tr.startParagraph({ channel: 8, t_start: 100 + r * 10, clock: '00:00:00' });
      for (let i = 0; i < 100; i++) tr.addChar({ channel: 8, text: 'E', conf: 0.9, time_s: 100 + r * 10 + i * 0.05 });
    }
    const per = (ch) => tr.rows.filter((x) => x.channel === ch).reduce((n, x) => n + x.text.length, 0);
    return { silent: per(7), busy: per(8) };
  });
  check('C8: a silent channel (its newest row is the oldest row of all) does not stop the others from being cut', silent.silent === 100 && silent.busy <= 1650, JSON.stringify(silent));
  await page.evaluate(() => window.__cw.transcript.setHistory(0));

  // K4: watched callsigns
  await openSettings(page, 'mycall');
  await page.fill('#watch-input', 'sp9xyz, HELLO, 3y0j');
  await page.dispatchEvent('#watch-input', 'change');
  await page.waitForFunction(() => window.__cw.watchValid.length === 2, null, { timeout: 5000 }).catch(() => {});
  const watch = await page.evaluate(() => ({ valid: window.__cw.watchValid, err: document.getElementById('watch-error').textContent, shown: !document.getElementById('watch-error').hidden }));
  check('K4: valid entries are kept in upper case, the invalid one is named', watch.valid.join() === 'SP9XYZ,3Y0J' && watch.shown && watch.err.includes('HELLO'), JSON.stringify(watch));
  check('K4: the list is remembered', (await page.evaluate(() => localStorage.getItem('cw.watch'))) === 'SP9XYZ, HELLO, 3Y0J');
  await closeSettings(page);
  await setMode(page, 'fixed');
  await page.feed('dx', { config: { mode: 'fixed', freq_hz: 600 } });
  const alerts = await page.evaluate(() => window.__cwTest.alerts().map((a) => ({ kind: a.kind, heard: a.heard, watched: a.watched })));
  check('K4: a watched callsign in the band gives an alarm that names it', alerts.some((a) => a.kind === 'exact' && a.watched === 'SP9XYZ'), JSON.stringify(alerts));
  const title = await page.textContent('#alert-banner-title');
  check('K4: the banner says it is a watched callsign', title.includes('Obserwowany') && title.includes('SP9XYZ'), title);
  const rows = await page.$$eval('#alert-list li', (els) => els.map((e) => e.textContent));
  check('K4: the history lists it', rows.some((r) => r.includes('SP9XYZ')), JSON.stringify(rows));
  check('K4: the own-callsign alarm is untouched (none set)', alerts.every((a) => a.watched));

  // K9: high contrast and the colour-blind-safe colours
  await openSettings(page, 'text');
  await choose(page, '#theme-select', 'contrast');
  const colors = async () => page.evaluate(() => {
    const cs = getComputedStyle(document.documentElement);
    return { theme: document.documentElement.dataset.theme, bg: cs.getPropertyValue('--bg-window').trim(), text: cs.getPropertyValue('--text').trim(), ok: cs.getPropertyValue('--ok').trim(), error: cs.getPropertyValue('--error').trim() };
  });
  const c1 = await colors();
  check('K9: the high-contrast palette is black and white', c1.theme === 'contrast' && c1.bg === '#000000' && c1.text === '#ffffff', JSON.stringify(c1));
  await page.check('#safe-colors');
  const c2 = await colors();
  check('K9: the safe colours change the state colours (good is blue)', c2.ok === '#56b4e9' && c2.error !== c1.error, JSON.stringify(c2));
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  const c3 = await colors();
  check('K9: both are remembered', c3.theme === 'contrast' && c3.ok === '#56b4e9', JSON.stringify(c3));
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
  await page.context().close();

  // K5: a stored 0 of the old page becomes 4000 once; another stored value stays;
  // a 0 typed afterwards stays; a first visit gets 4000 and stores no history until the person types one
  {
    const old = await t.open({ width: 1200, height: 700, init: `try { localStorage.setItem('cw.history', '0'); } catch {}` });
    await openSettings(old, 'text');
    await openAdvanced(old, 'text');
    check('K5: a stored history of 0 (the old page) becomes 4000 once', (await old.inputValue('#history-input')) === '4000' && (await old.evaluate(() => localStorage.getItem('cw.history'))) === '4000');
    await old.fill('#history-input', '0');
    await old.dispatchEvent('#history-input', 'change');
    await old.reload();
    await openSettings(old, 'text');
    await openAdvanced(old, 'text');
    check('K5: a 0 typed afterwards survives a reload (the migration runs once)', (await old.inputValue('#history-input')) === '0');
    await old.close();
    const keep = await t.open({ width: 1200, height: 700, init: `try { localStorage.setItem('cw.history', '2500'); } catch {}` });
    await openSettings(keep, 'text');
    await openAdvanced(keep, 'text');
    check('K5: a stored history of 2500 stays', (await keep.inputValue('#history-input')) === '2500');
    await keep.close();
  }
  const fresh = await t.open({ width: 1200, height: 700 });
  check('K5: a first visit stores no history until the person types one', (await fresh.evaluate(() => localStorage.getItem('cw.history'))) === null);
  await openSettings(fresh, 'text');
  await openAdvanced(fresh, 'text');
  await fresh.fill('#history-input', '3000');
  await fresh.dispatchEvent('#history-input', 'change');
  check('K5: a typed value is stored', (await fresh.evaluate(() => localStorage.getItem('cw.history'))) === '3000');
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
