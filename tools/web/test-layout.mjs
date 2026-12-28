// The layout of the page follows the desktop window: one top bar in the
// order of the desktop bar, RTTY as a channel-mode button, the waterfall right under the bar, the
// callsigns above the text, the status bar, the settings as a dialog with the tabs of the desktop,
// phone widths without a horizontal scroll. usage: node tools/web/test-layout.mjs (after build.sh)
import { start } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced } from './ui.mjs';

const t = await start('layout');
const { check } = t;
const box = async (page, sel) => (await page.locator(sel).boundingBox()) || { x: -1, y: -1, width: 0, height: 0 };
const noScroll = (page) => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);
try {
  const page = await t.open({ width: 1200, height: 700 });

  // ---- the bar: the order of the desktop bar, nothing above it ----
  const order = ['#run-btn', '#record-btn', '#ws-ragchew-btn', '#ws-contest-btn', '#ws-dx-btn', '#mode-one-btn', '#mode-many-btn', '#mode-rtty-btn', '#freq-input', '#wpm-readout', '#level-meter', '#bar-call', '#compact-btn', '#settings-btn'];
  const xs = [];
  for (const sel of order) xs.push((await box(page, sel)).x);
  check('the bar order: Start, record, areas, modes, frequency, WPM, level, callsign, bar, settings', xs.every((x, i) => i === 0 || x >= xs[i - 1]), JSON.stringify(xs.map(Math.round)));
  const ys = [];
  for (const sel of order) ys.push((await box(page, sel)).y);
  check('the whole bar is one row at this width', Math.max(...ys) - Math.min(...ys) < 12, JSON.stringify(ys.map(Math.round)));
  // O4: nothing fades or is cut half under the chips: the text pane has no mask and starts below their border
  check('O4: the text pane has no fade mask', (await page.evaluate(() => getComputedStyle(document.getElementById('decoded-text')).maskImage || getComputedStyle(document.getElementById('decoded-text')).webkitMaskImage)) === 'none');
  // M6: the status bar is one row, also in the contrast theme at a narrow width
  const night = await t.open({ width: 1000, height: 700, theme: 'contrast' });
  check('M6: the status bar does not wrap in the contrast theme at 1000 px', (await night.evaluate(() => document.getElementById('status').offsetHeight)) < 40);
  await night.context().close();
  // B15 (T67.46c): from the width where the sentence about privacy is shown it is whole in every language; the full one is its tooltip
  const foot = await t.open({ width: 1100, height: 700 });
  const cut = [];
  for (const code of await foot.$$eval('#lang-select option', (os) => os.map((o) => o.value))) {
    await foot.evaluate((c) => { const l = document.getElementById('lang-select'); l.value = c; l.dispatchEvent(new Event('change', { bubbles: true })); }, code);
    await foot.waitForFunction((c) => window.__cw.lang === c && document.fonts.status !== 'loading', code, { timeout: 15000 });
    const f = await foot.evaluate(() => { const e = document.getElementById('status-privacy'); return { text: e.textContent, title: e.title, whole: e.offsetWidth > 0 && e.scrollWidth <= e.clientWidth }; });
    if (!f.whole || f.title.length <= f.text.length) cut.push([code, f]);
  }
  check('B15: the sentence about privacy in the footer is whole at 1100 px in every language', cut.length === 0, JSON.stringify(cut));
  await foot.context().close();
  // O1: the bar is one row from 1000 px up, with a long callsign, in each work area and in both languages
  for (const lang of ['pl', 'en']) {
    const narrow = await t.open({ width: 1280, height: 700, lang, init: () => { try { localStorage.setItem('cw.mycall', 'SP9XYZ/QRP'); } catch {} } });
    const heights = [];
    for (const ws of ['ragchew', 'contest', 'dx']) {
      await narrow.click(`[data-ws="${ws}"]`);
      for (const w of [1000, 1100, 1150, 1200, 1279]) {
        await narrow.setViewportSize({ width: w, height: 700 });
        // the resize event and the fit of the optional "Open WAV..." come with the next frames
        heights.push([ws, w, await narrow.evaluate(async () => { await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame); return document.getElementById('topbar').offsetHeight; })]);
      }
    }
    check(`O1: the bar is one row at 1000..1279 px (${lang}, every area, a long callsign)`, heights.every(([, , h]) => h < 50), JSON.stringify(heights.filter(([, , h]) => h >= 50)));
    await narrow.setViewportSize({ width: 1150, height: 700 });
    check(`O1: the dBFS number gives way first, the meter stays (${lang})`, (await narrow.isHidden('#level-db')) && (await narrow.isVisible('#level-meter')));
    await narrow.context().close();
  }
  check('there is no title header: the bar is the first thing on the page', (await box(page, '#topbar')).y === 0 && (await page.$('h1')) === null);
  const bar = await box(page, '#topbar');
  const wf = await box(page, '#waterfall');
  check('the waterfall is directly under the bar', Math.abs(wf.y - (bar.y + bar.height)) <= 2 && wf.width >= 1190, JSON.stringify({ bar, wf }));
  const calls = await box(page, '#calls-card');
  const text = await box(page, '#decoded-text');
  const clear = await box(page, '#clear-btn');
  check('under the waterfall: the buttons, the callsigns, then the text', clear.y >= wf.y + wf.height && calls.y > clear.y && text.y > calls.y, JSON.stringify({ clear: clear.y, calls: calls.y, text: text.y }));
  const status = await box(page, '#status');
  check('the status bar is at the bottom', status.y + status.height >= 695, JSON.stringify(status));

  // ---- RTTY is a mode button, like on the desktop ----
  check('the channel mode has three buttons: One, All, RTTY', (await page.locator('#channel-mode button').allTextContents()).map((s) => s.trim()).join('|') === 'Jeden|Wiele|RTTY');
  check('there is no RTTY entry among the decoders', !(await page.$$eval('#decoder-select option', (os) => os.map((o) => o.value))).includes('rtty'));
  check('One is pressed at the start', (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'true' && (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'false');
  const status1 = await page.textContent('#status');
  check('the status bar: time, model, mode', /Czas: 0,0 s/.test(status1) && /Model: cw-v1-s-v7/.test(status1) && /Sygnały: Jeden/.test(status1), status1.replace(/\s+/g, ' '));

  await page.click('#mode-many-btn');
  check('All switches the mode (and disables the frequency field)', (await page.inputValue('#mode-select')) === 'multi' && (await page.getAttribute('#mode-many-btn', 'aria-pressed')) === 'true' && (await page.isDisabled('#freq-input')));
  check('... and the status bar says so', (await page.textContent('#status-mode')) === 'Sygnały: Wiele');
  await page.keyboard.press('Control+m');
  check('Ctrl+M goes back to one signal (it never passes through RTTY)', (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'true' && !(await page.isDisabled('#freq-input')));
  await page.keyboard.press('Control+y');
  check('Ctrl+Y goes to RTTY', (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'true');
  await page.keyboard.press('Control+y');
  check('Ctrl+Y goes back to CW', (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'true');

  await page.click('#mode-rtty-btn');
  check('RTTY: the button is pressed, One and All are not', (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'true' && (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'false' && (await page.getAttribute('#mode-many-btn', 'aria-pressed')) === 'false');
  check('RTTY: the bar field is the mark tone (the lower one for NOR)', (await page.inputValue('#freq-input')) === '2125' && (await page.textContent('#freq-label')) === 'Mark');
  check('I13: RTTY: the status bar shows the baud rate, the shift, the polarity, the mark tone and the mode', (await page.textContent('#status-model')) === '45,45 Bd · 170 Hz · NOR · Mark 2125 Hz' && (await page.textContent('#status-mode')) === 'Sygnały: RTTY');
  await page.keyboard.press('Control+.');
  await page.waitForFunction(() => window.__cwTest.compact().mode !== 'off', null, { timeout: 5000 });
  const compactBar = await page.evaluate(() => window.__cwTest.compact());
  check('L3/B3: the bar in RTTY says rate, shift, polarity and mark tone, not "-- WPM"', compactBar.speedText === '45,45 Bd · 170 Hz · NOR · Mark 2125 Hz' && compactBar.unitHidden, JSON.stringify(compactBar));
  await page.keyboard.press('Control+.');
  await page.waitForFunction(() => window.__cwTest.compact().mode === 'off', null, { timeout: 5000 });
  await page.click('[data-ws="contest"]');
  check('RTTY: the side panel stays (as in the program), the speed readout is gone', (await page.isVisible('#side')) && (await page.isHidden('#speed-readout')));
  await page.click('[data-ws="ragchew"]');
  const marks = await page.evaluate(() => window.__cw.wf.markers.map((m) => ({ hz: m.hz, label: m.label, plain: Boolean(m.plain) })));
  check('RTTY waterfall: the mark tone with its label (M) and a thin line with the label S at the space tone', marks.length === 2 && marks[0].label === 'M 2125 Hz' && marks[0].hz === 2125 && !marks[0].plain && marks[1].plain && marks[1].hz === 2295 && marks[1].label === 'S', JSON.stringify(marks));
  await page.fill('#freq-input', '2000');
  await page.dispatchEvent('#freq-input', 'change');
  check('RTTY: the bar field is the mark tone and sets the pair in the settings (NOR: centre = mark + 85)', (await page.inputValue('#rtty-center')) === '2085' && (await page.inputValue('#rtty-mark')) === '2000');
  await openSettings(page, 'decoder');
  check('RTTY: the Decoder tab shows the mark, the rate and shift choices', (await page.isVisible('#rtty-mark')) && (await page.isVisible('#rtty-shift-preset-seg')) && (await page.isVisible('#rtty-baud-preset-seg')) && (await page.isVisible('#rtty-reverse')) && (await page.isHidden('#decoder-select-seg')));
  check('RTTY: the free shift and rate fields are in Advanced', (await page.isHidden('#rtty-shift')) && (await page.isHidden('#rtty-baud')));
  await openAdvanced(page, 'rtty');
  check('RTTY: ... and visible once it is open', (await page.isVisible('#rtty-shift')) && (await page.isVisible('#rtty-baud')));
  await closeSettings(page);
  check('RTTY: no horizontal scroll on the desktop width', await noScroll(page));
  await page.click('#mode-one-btn');
  check('One leaves RTTY and brings the frequency back', (await page.inputValue('#freq-input')) === '600' && (await page.getAttribute('#mode-rtty-btn', 'aria-pressed')) === 'false');

  // ---- the settings: a dialog with the tabs of the desktop ----
  check('the settings are closed at the start', await page.isHidden('#settings-dialog'));
  await page.click('#settings-btn');
  check('the Settings button opens the dialog', await page.isVisible('#settings-dialog'));
  const tabs = (await page.locator('#settings-tabs button').allTextContents()).map((s) => s.trim());
  check('the tabs are those of the desktop, in its order', tabs.join('|') === 'Dźwięk|Dekoder|Kontekst|Wygląd|Mój znak i alarm|Sesja|N1MM|Radio|O programie', tabs.join('|'));
  // T39.11: on a 1024x600 window the dialog stays inside it, keeps one height on every tab, and its heading, tabs and close
  // button are in view (the tab body scrolls); back to the test size afterwards
  await page.setViewportSize({ width: 1024, height: 600 });
  const heights = [];
  for (const tab of ['audio', 'text', 'about']) {
    await page.click(`#tab-btn-${tab}`);
    heights.push(Math.round((await box(page, '#settings-dialog .dialog-box')).height));
  }
  const dlgBox = await box(page, '#settings-dialog .dialog-box');
  const close = await box(page, '#settings-close');
  const tabBox = await box(page, '#settings-tabs');
  const inView = (b) => b.y >= 0 && b.y + b.height <= 600;
  const scrolls = await page.evaluate(() => { const el = document.querySelector('#settings-dialog .dialog-body'); return Boolean(el) && getComputedStyle(el).overflowY === 'auto'; });
  check('T39.11: 1024x600: the dialog fits the window, the same height on every tab, the close button and the tabs in view, the body scrolls',
    dlgBox.y >= 0 && dlgBox.y + dlgBox.height <= 600 && heights.every((h) => h === heights[0]) && inView(close) && inView(tabBox) && scrolls, JSON.stringify({ dlgBox, heights, close: close.y, tabs: tabBox.y }));
  // T38.15: the close button is in the top right corner of the dialog (on the small window too), not on the heading's middle
  check('T38.15: the close button is in the top right corner of the settings dialog (1024x600)',
    close.x + close.width >= dlgBox.x + dlgBox.width - 16 && close.y - dlgBox.y <= 14, JSON.stringify({ dlgBox, close }));
  await page.setViewportSize({ width: 1200, height: 700 });
  await page.click('#tab-btn-audio');
  const where = {
    audio: ['#device-select', '#afc-check', '#wav-open-btn'],
    decoder: ['#decoder-select'],
    context: ['#context-check'],
    text: ['#text-size', '#text-time', '#alt-select', '#contrast-range', '#theme-select', '#lang-select', '#shortcuts-text'],
    mycall: ['#my-call-input', '#alert-near', '#alert-partial', '#alert-sound', '#alert-volume'],
    session: ['#journal-btn'],
    n1mm: ['#tnc-connect-btn'],
  };
  for (const [tab, ids] of Object.entries(where)) {
    await page.click(`#tab-btn-${tab}`);
    const seen = [];
    // a choice list that the page shows as a group of buttons is checked by its group
    for (const id of ids) seen.push(await page.isVisible(['#decoder-select', '#input-channel', '#marking-select', '#alt-select', '#theme-select'].includes(id) ? `${id}-seg` : id));
    check(`the ${tab} tab holds ${ids.join(', ')}`, seen.every(Boolean), JSON.stringify(seen));
  }
  // the expert controls are in a collapsed "Zaawansowane" section of their tab
  const advanced = { decoder: ['#track-check', '#capture-input', '#maxch-input'], context: ['#scp-file'], text: ['#unc-input', '#unr-input', '#altmin-input', '#altmax-input'] };
  await page.click('#tab-btn-decoder');
  check('Advanced is collapsed at first (the decoder tab)', !(await page.isVisible('#track-check')) && (await page.textContent('#adv-decoder summary')).trim() === 'Zaawansowane');
  for (const [tab, ids] of Object.entries(advanced)) {
    await page.click(`#tab-btn-${tab}`);
    await openAdvanced(page, tab);
    const shown = [];
    for (const id of ids) shown.push(await page.evaluate((i) => document.getElementById(i.slice(1)) !== null && document.getElementById(i.slice(1)).closest('details').open, id));
    check(`the ${tab} tab holds ${ids.join(', ')} in Advanced`, shown.every(Boolean), JSON.stringify(shown));
  }
  await page.keyboard.press('Escape');
  check('Escape closes the dialog', await page.isHidden('#settings-dialog'));
  await page.keyboard.press('Control+,');
  check('Ctrl+, opens it again', await page.isVisible('#settings-dialog'));
  await page.click('#settings-close');
  check('the close button closes it', await page.isHidden('#settings-dialog'));
  await page.click('#bar-call');
  check('a click on the callsign opens the My call tab', (await page.isVisible('#my-call-input')));
  await closeSettings(page);

  // ---- a phone ----
  const phone = await t.open({ width: 390, height: 844 });
  check('phone: no horizontal scroll', await noScroll(phone));
  const ph = await phone.evaluate(() => [...document.querySelectorAll('#topbar button, #topbar input')].every((el) => el.getBoundingClientRect().right <= window.innerWidth + 1));
  check('phone: every control of the bar is inside the screen (the bar wraps)', ph);
  // I11: on a phone there is no "Pasek", the cards come before the text and can be folded, the time is HH:MM
  check('I11: phone: no Pasek button', await phone.isHidden('#compact-btn'));
  // O3: the cards start folded on a phone, the switch is the first thing of the cards (above them, away from Wyczyść)
  check('O3: phone: the cards are folded at the start (the text comes first)', await phone.isHidden('#side'));
  const toggleY = (await box(phone, '#side-toggle')).y;
  const clearY = (await box(phone, '#clear-btn')).y;
  const textY = (await box(phone, '#decoded-text')).y;
  check('O3: phone: the Karty switch is above the text and apart from Wyczyść', toggleY < clearY - 20 && toggleY < textY, JSON.stringify({ toggleY, clearY, textY }));
  await phone.click('#side-toggle');
  const sideBox = await box(phone, '#side');
  check('O3: phone: unfolded, the cards are under the switch and above the text', sideBox.y > toggleY && sideBox.y < textY, JSON.stringify({ toggleY, side: sideBox.y, textY }));
  await phone.click('#side-toggle');
  await phone.click('[data-ws="contest"]');
  await phone.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  check('O3: phone: folded, the exchange stays as a line', await phone.isVisible('#exchange-line'));
  await phone.click('#side-toggle');
  const above = await phone.evaluate(() => ({ side: document.getElementById('side').getBoundingClientRect().top, text: document.getElementById('decoded-text').getBoundingClientRect().top }));
  check("I11: phone: the exchange card is above the text", above.side < above.text, JSON.stringify(above));
  await phone.click('#side-toggle');
  check('I11: phone: the cards can be folded away', await phone.isHidden('#side'));
  await phone.click('#side-toggle');
  check('I11: phone: and unfolded', await phone.isVisible('#side'));
  const shown = await phone.evaluate(() => {
    const el = document.querySelector('#decoded-text .row .time');
    return { content: getComputedStyle(el, '::before').content, full: el.textContent, width: el.getBoundingClientRect().width };
  });
  check('I11: phone: the time is HH:MM (the copy has the full time)', /^"\d\d:\d\d"$/.test(shown.content) && /^\d\d:\d\d:\d\d$/.test(shown.full) && shown.width < 50, JSON.stringify(shown));
  check('I11: desktop: no side toggle', await page.isHidden('#side-toggle'));
  await phone.click('[data-ws="ragchew"]');
  await phone.click('#settings-btn');
  const dlg = await box(phone, '#settings-dialog .dialog-box');
  check('phone: the dialog fills the screen', dlg.width >= 389 && dlg.height >= 843, JSON.stringify(dlg));
  check('phone: no horizontal scroll with the dialog open', await noScroll(phone));
  for (const tab of ['audio', 'decoder', 'context', 'text', 'mycall', 'session', 'n1mm', 'about']) {
    await phone.click(`#tab-btn-${tab}`);
    if (!(await noScroll(phone))) check(`phone: the ${tab} tab does not scroll sideways`, false);
  }
  await closeSettings(phone);
  await phone.click('#mode-rtty-btn');
  check('phone: RTTY has no horizontal scroll', await noScroll(phone));
  // U10 / O4: the text has an edge under the cards and no fade mask (a half-faded line under the chips looked like a fault)
  const edge = await page.evaluate(() => {
    const cs = getComputedStyle(document.getElementById('decoded-text'));
    return { mask: cs.maskImage || cs.webkitMaskImage, border: cs.borderTopWidth };
  });
  check('U10/O4: the top of the text has an edge under the cards and no fade', (edge.mask === 'none' || edge.mask === '') && edge.border !== '0px', JSON.stringify(edge));
  check('no page errors', page.errors.length === 0 && phone.errors.length === 0, [...page.errors, ...phone.errors].join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
