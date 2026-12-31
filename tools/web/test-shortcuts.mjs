// T18.7: keyboard shortcuts, the mark of Ctrl+B, the bar (in a Document Picture-in-Picture window
// when the browser has one, else folded in place). usage: node tools/web/test-shortcuts.mjs
import fs from 'node:fs/promises';
import path from 'node:path';
import { start, root } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings, openAdvanced } from './ui.mjs';

const t = await start('shortcuts', { fakeAudio: true });
const { check } = t;
// T39.45: which callsign Ctrl+Shift+C copies (as `newest_callable` of the program)
const { newestCallable } = await import('../../web/cards.js');
const chips = [
  { call: 'DL1ABC', t_last: 10, count: 1, min_conf: 0.9 },
  { call: 'S5?B', t_last: 50, count: 1, min_conf: 0.4 },
  { call: 'G3XYZ', t_last: 30, count: 1, min_conf: 0.9 },
];
check('Ctrl+Shift+C copies the newest complete chip', newestCallable(chips, null) === 'G3XYZ');
check('Ctrl+Shift+C takes the contest station first when it is complete', newestCallable(chips, 'S52AB') === 'S52AB');
check('Ctrl+Shift+C skips an unfinished contest station', newestCallable(chips, 'S5?B') === 'G3XYZ');
check('Ctrl+Shift+C has nothing to copy without chips', newestCallable([], null) === null);
// S-2 (T39.60): our own callsign is never copied, in any case; the one before it is
const mine = [...chips, { call: 'sp9xyz', t_last: 90, count: 1, min_conf: 0.9 }];
check('Ctrl+Shift+C skips our own callsign (the newest chip)', newestCallable(mine, null, 'SP9XYZ') === 'G3XYZ');
check('Ctrl+Shift+C skips our own callsign also as the contest station', newestCallable(chips, 'SP9XYZ', 'SP9XYZ') === 'G3XYZ');
const press = (page, key, opts = {}) =>
  page.evaluate(
    ([k, o]) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    },
    [key, opts],
  );
try {
  const page = await t.open({ width: 1200, height: 700 });
  const state = () => page.evaluate(() => window.__cw.state);
  const freq = async () => Number(await page.inputValue('#freq-input'));

  // U1: F1 and F5 are the contest logger's (N1MM: CQ and the other callsign): the page leaves them alone
  check('F5 is left alone (default not prevented, nothing starts)', (await press(page, 'F5')) === false && (await state()) === 'idle');
  check('F1 is left alone', (await press(page, 'F1')) === false && !(await page.isVisible('#settings-dialog')));
  // V5: Ctrl+Enter is N1MM's "log without sending": it must not start or stop the decoder; Ctrl+Shift+Enter does
  check('Ctrl+Enter alone does nothing (left to N1MM)', (await press(page, 'Enter', { ctrlKey: true })) === false && (await state()) === 'idle');
  check('Ctrl+L and Ctrl+K are left to the browser and N1MM', (await press(page, 'l', { ctrlKey: true })) === false && (await press(page, 'k', { ctrlKey: true })) === false);
  check('Ctrl+Shift+Enter is taken over (default prevented)', (await press(page, 'Enter', { ctrlKey: true, shiftKey: true })) === true);
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  check('Ctrl+Shift+Enter starts the decoder', (await state()) === 'running');
  check('Ctrl+Enter alone does not stop it either', (await press(page, 'Enter', { ctrlKey: true })) === false && (await state()) === 'running');
  await page.waitForTimeout(800);

  // Ctrl+B: a mark while running
  await press(page, 'b', { ctrlKey: true });
  const marks = await page.$$eval('#decoded-text .mark-line', (els) => els.map((e) => e.textContent));
  check('Ctrl+B puts a mark with the UTC time into the text', marks.length === 1 && /^⚑ źle zdekodowane \d\d:\d\d:\d\d$/.test(marks[0]), JSON.stringify(marks));
  const plain = await page.evaluate(() => window.__cw.transcript.plainText());
  check('the mark is in the text for copying and downloading', plain.includes('⚑ źle zdekodowane'), JSON.stringify(plain));
  check('the status line says it was marked', (await page.textContent('#status-state')) === 'oznaczono (Ctrl+B)');

  // Ctrl+Shift+B: the same, with the real text typed in a small window
  check('Ctrl+Shift+B opens the window', (await press(page, 'B', { ctrlKey: true, shiftKey: true })) === true && (await page.isVisible('#mark-dialog')));
  await page.fill('#mark-input', 'CQ DE SP9ABC');
  await page.keyboard.press('Enter');
  const marks2 = await page.$$eval('#decoded-text .mark-line', (els) => els.length);
  check('Enter saves: the window closes and there is a second mark', !(await page.isVisible('#mark-dialog')) && marks2 === 2, `${marks2}`);
  await press(page, 'B', { ctrlKey: true, shiftKey: true });
  await page.keyboard.press('Escape');
  check('Esc closes the window without a mark', !(await page.isVisible('#mark-dialog')) && (await page.$$eval('#decoded-text .mark-line', (els) => els.length)) === 2);

  // arrows while running change the frequency (and are sent to the session)
  const f0 = await freq();
  await press(page, 'ArrowRight');
  check('Right: +10 Hz', (await freq()) === f0 + 10, `${await freq()}`);
  await press(page, 'ArrowLeft', { shiftKey: true });
  check('Shift+Left: -50 Hz', (await freq()) === f0 - 40, `${await freq()}`);
  await page.focus('#freq-input');
  const before = await freq();
  await page.keyboard.press('ArrowLeft');
  check('arrows do nothing while a field is edited', (await freq()) === before);
  await page.evaluate(() => document.activeElement.blur());
  await setMode(page, 'multi');
  const m0 = await freq();
  await press(page, 'ArrowRight');
  check('no arrows in the many-signals mode', (await freq()) === m0);
  await setMode(page, 'fixed');

  // work areas
  for (const [key, area, opts] of [
    ['2', 'contest', { ctrlKey: true }],
    ['3', 'dx', { ctrlKey: true }],
    ['1', 'ragchew', { ctrlKey: true }],
    ['2', 'contest', { altKey: true }],
  ]) {
    const prevented = await press(page, key, opts);
    check(`${opts.ctrlKey ? 'Ctrl' : 'Alt'}+${key} switches to ${area}`, prevented && (await page.evaluate(() => window.__cw.ws)) === area);
  }
  check('the work area can change while running (the cards follow)', (await state()) === 'running' && (await page.isVisible('#card-exchange')));

  // Ctrl+Shift+Enter again stops; Ctrl+Backspace clears (and can be undone)
  await press(page, 'Enter', { ctrlKey: true, shiftKey: true });
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  check('Ctrl+Shift+Enter stops the decoder', (await state()) === 'idle');
  await page.waitForFunction(() => document.getElementById('status-state').textContent === 'Zatrzymany', null, { timeout: 10000 }).catch(() => {});
  check('the status says it is stopped', (await page.textContent('#status-state')) === 'Zatrzymany', await page.textContent('#status-state'));
  await page.evaluate(() => window.__cw.transcript.newRow(0, 1, '12:00:00'));
  check('there is text to clear', (await page.$$('#decoded-text .row')).length > 0);
  check('Ctrl+Backspace is taken over', (await press(page, 'Backspace', { ctrlKey: true })) === true);
  check('Ctrl+Backspace clears the text and the marks', (await page.$$('#decoded-text .row')).length === 0 && (await page.$$('#decoded-text .mark-line')).length === 0);
  // V1: the clear can be taken back for ten seconds
  check('"Wyczyszczono · Cofnij" is offered', (await page.isVisible('#clear-notice')) && (await page.textContent('#clear-notice')).replace(/\s+/g, ' ').trim() === 'Wyczyszczono · Cofnij');
  await page.click('#undo-clear-btn');
  check('Undo brings the text back and the notice goes', (await page.$$('#decoded-text .row')).length > 0 && !(await page.isVisible('#clear-notice')));
  await press(page, 'Backspace', { ctrlKey: true });
  await page.evaluate(() => (window.__cw.clearUndo.until = Date.now() - 1));
  await page.evaluate(() => document.getElementById('undo-clear-btn').click());
  check('after ten seconds Undo brings nothing back', (await page.$$('#decoded-text .row')).length === 0);
  check('the list of shortcuts is in the settings', (await page.textContent('#shortcuts-text')).includes('Ctrl+B'));

  // U8: the list is made from the table, with the tuning step; every line has a handler and every handler a line
  const listed = await page.evaluate(() => ({ ids: window.__cwTest.shortcutIds(), table: window.__cwTest.shortcutTable() }));
  check('every shortcut of the table has a handler and every handler is in the table', JSON.stringify([...listed.ids].sort()) === JSON.stringify([...listed.table].sort()), JSON.stringify(listed));
  for (const lang of ['pl', 'en']) {
    await page.evaluate((l) => (document.getElementById('lang-select').value = l) && document.getElementById('lang-select').dispatchEvent(new Event('change')), lang);
    const shown = (await page.textContent('#shortcuts-text')).trim();
    const want = (await fs.readFile(path.join(root, `testdata/shortcuts-${lang}.txt`), 'utf8')).trim();
    check(`the list (${lang}) is the one the program shows`, shown === want, shown);
  }
  await page.evaluate(() => (document.getElementById('lang-select').value = 'pl') && document.getElementById('lang-select').dispatchEvent(new Event('change')));
  await openSettings(page, 'decoder');
  await openAdvanced(page, 'decoder');
  await page.fill('#tune-step', '5');
  await page.dispatchEvent('#tune-step', 'change');
  await closeSettings(page);
  check('the list names the tuning step of the settings', (await page.textContent('#shortcuts-text')).includes('-/+ 5 Hz') && (await page.textContent('#shortcuts-text')).includes('-/+ 25 Hz'));
  check('so does the label of the waterfall', (await page.getAttribute('#waterfall', 'aria-label')).includes('o 5 Hz') && (await page.getAttribute('#waterfall', 'aria-label')).includes('o 25 Hz'));
  await openSettings(page, 'decoder');
  await openAdvanced(page, 'decoder');
  await page.fill('#tune-step', '10');
  await page.dispatchEvent('#tune-step', 'change');
  await closeSettings(page);

  // R8: every shortcut of the table does something when its key is pressed (the log of the handlers), and
  // none of them does anything while a text field has the focus (R5: Ctrl+Y in the watch list, Ctrl+Enter in the callsign)
  const KEYS = {
    start: ['Enter', { ctrlKey: true, shiftKey: true }],
    about: ['F1', { ctrlKey: true }],
    clear: ['Backspace', { ctrlKey: true }],
    settings: [',', { ctrlKey: true }],
    area: ['2', { altKey: true }],
    bar: ['.', { ctrlKey: true }],
    mode: ['m', { ctrlKey: true }],
    rtty: ['y', { ctrlKey: true }],
    mark: ['b', { ctrlKey: true }],
    markText: ['B', { ctrlKey: true, shiftKey: true }],
    copyNewest: ['C', { ctrlKey: true, shiftKey: true }],
    swap: ['x', {}],
    cqPlace: ['q', {}],
    tune: ['ArrowRight', {}],
    tuneBig: ['ArrowRight', { shiftKey: true }],
    sdrDial: ['PageUp', {}],
    end: ['End', {}],
    textSize: ['+', { ctrlKey: true }],
    wfSpeed: ['+', {}],
    wfZoom: ['ArrowUp', { ctrlKey: true }],
    wfMove: ['ArrowRight', { ctrlKey: true }],
    wfBack: ['Home', { ctrlKey: true }],
    wfStop: ['t', {}],
    wfStep: ['ArrowUp', { shiftKey: true }],
    learnLag: [']', {}],
    learnShow: ['r', {}],
    learnReplay: [',', {}],
    learnWord: ['w', {}],
    learnPause: ['p', {}],
    learnLive: ['l', {}],
    learnLoop: ['o', {}],
    learnQuiz: ['1', {}],
    learnSpeed: ['s', {}],
    sapNext: ['n', {}],
    sapPin: ['f', {}],
    sapSkip: ['k', {}],
    sapListen: ['h', {}],
    sapBack: ['b', {}],
    magnify: ['z', {}],
    replay: ['v', {}],
    filePause: [' ', {}],
  };
  const ids = (await page.evaluate(() => window.__cwTest.shortcutTable())).filter((id) => id !== 'wideKeys'); // wideKeys is only listed: the keys of an open IQ file are handled by the wide-band view (test-wide-view.mjs)
  check('the test knows a key for every shortcut of the table', JSON.stringify([...ids].sort()) === JSON.stringify(Object.keys(KEYS).sort()), JSON.stringify(ids));
  const putBack = async () => {
    // put the page back after a shortcut: dialogs, bar, mode, receiver
    await page.evaluate(() => {
      for (const id of ['settings-dialog', 'mark-dialog']) document.getElementById(id).hidden = true;
      window.__cw.rtty = false;
      window.__cw?.replay?.close(); // "Replay of the DX" (V) leaves its window open
      window.__cwTest.magnify()?.close(); // "Magic selection" (Z) leaves its panel open
    });
    if (await page.evaluate(() => window.__cwTest.compact().mode !== 'off')) await press(page, '.', { ctrlKey: true });
    await page.waitForFunction(() => window.__cwTest.compact().mode === 'off', null, { timeout: 5000 });
    await setMode(page, 'fixed');
  };
  // X (swap) needs the contest card on the screen: test-exchange-swap.mjs does it there; the Learn keys need the Learn area: test-learn.mjs (the quiz keys: test-quiz.mjs) (the sound keys need a running capture too: test-monitor.mjs checks their logic); PgUp/PgDn need a received SDR: test-sdr-page.mjs
  for (const id of ids.filter((i) => !['start', 'swap', 'sdrDial', 'learnLag', 'learnShow', 'learnReplay', 'learnWord', 'learnPause', 'learnLive', 'learnLoop', 'learnQuiz', 'learnSpeed', 'sapNext', 'sapPin', 'sapSkip', 'sapListen', 'sapBack', 'filePause'].includes(i))) {
    const [key, opts] = KEYS[id];
    const log0 = await page.evaluate(() => window.__cw.shortcutLog.length);
    await page.evaluate(() => document.activeElement && document.activeElement.blur());
    const prevented = await press(page, key, opts);
    const log = await page.evaluate((n) => window.__cw.shortcutLog.slice(n), log0);
    check(`shortcut "${id}" (${key}) does something`, prevented && log.includes(id), JSON.stringify(log));
    await page.waitForTimeout(150);
    await putBack();
  }
  const ignored = [];
  for (const id of ids) {
    const [key, opts] = KEYS[id];
    for (const field of ['#my-call-input', '#watch-input', '#freq-input']) {
      const log0 = await page.evaluate(() => window.__cw.shortcutLog.length);
      const prevented = await page.evaluate(
        ([sel, k, o]) => {
          const el = document.querySelector(sel);
          el.focus();
          const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o });
          el.dispatchEvent(e);
          return e.defaultPrevented;
        },
        [field, key, opts],
      );
      const log = await page.evaluate((n) => window.__cw.shortcutLog.slice(n), log0);
      // (the frequency field takes ↑ and ↓ for itself, with Shift too: it cancels the event, and no shortcut runs)
      const theFields = field === '#freq-input' && key === 'ArrowUp' && !opts.ctrlKey;
      if ((prevented && !theFields) || log.length) ignored.push(`${id} in ${field}`);
    }
  }
  check('no shortcut does anything inside the text fields', ignored.length === 0, JSON.stringify(ignored));
  check('the decoder was not started or switched to RTTY from a field', (await state()) === 'idle' && !(await page.evaluate(() => window.__cw.rtty)));

  // I4: Ctrl+M toggles one / many only, Ctrl+Y toggles CW / RTTY
  const kind = () => page.evaluate(() => (window.__cw.rtty ? 'rtty' : document.getElementById('mode-select').value === 'multi' ? 'many' : 'one'));
  check('start: one signal', (await kind()) === 'one');
  await press(page, 'm', { ctrlKey: true });
  check('Ctrl+M: many signals', (await kind()) === 'many');
  await press(page, 'm', { ctrlKey: true });
  check('Ctrl+M again: one signal (never through RTTY)', (await kind()) === 'one');
  await press(page, 'y', { ctrlKey: true });
  check('Ctrl+Y: RTTY', (await kind()) === 'rtty');
  // in RTTY the work areas and the bar still work (they used to do nothing)
  await press(page, '3', { altKey: true });
  check('Alt+3 in RTTY switches the area', (await page.evaluate(() => window.__cw.ws)) === 'dx');
  await press(page, '1', { altKey: true });
  await press(page, '.', { ctrlKey: true });
  await page.waitForFunction(() => window.__cwTest.compact().mode !== 'off', null, { timeout: 5000 });
  check('Ctrl+. in RTTY opens the bar', (await page.evaluate(() => window.__cwTest.compact().mode)) !== 'off');
  await press(page, '.', { ctrlKey: true });
  await press(page, 'm', { ctrlKey: true });
  check('Ctrl+M from RTTY: one signal', (await kind()) === 'one');
  await press(page, 'y', { ctrlKey: true });
  await press(page, 'y', { ctrlKey: true });
  check('Ctrl+Y twice: back to CW', (await kind()) === 'one');

  // the bar in the real Document Picture-in-Picture window, where the browser has one
  const hasPip = await page.evaluate(() => 'documentPictureInPicture' in window && !!window.documentPictureInPicture);
  console.log('INFO this Chromium has documentPictureInPicture:', hasPip);
  if (hasPip) {
    await press(page, '.', { ctrlKey: true });
    await page.waitForFunction(() => window.__cwTest.compact().mode !== 'off', null, { timeout: 5000 });
    const mode = await page.evaluate(() => window.__cwTest.compact().mode);
    const other = await page.evaluate(() => !window.__cwTest.compact().inMain);
    check('with the real API the bar goes to the Picture-in-Picture window', mode === 'pip' && other, mode);
    await press(page, '.', { ctrlKey: true });
    check('Ctrl+. closes it and the bar is back in the page', (await page.evaluate(() => window.__cwTest.compact().mode)) === 'off');
  }

  // the bar folded in place (the browser has no Document Picture-in-Picture)
  await page.evaluate(() => {
    Object.defineProperty(window, 'documentPictureInPicture', { configurable: true, value: undefined });
    const tr = window.__cw.transcript;
    tr.newRow(0, 1, '12:00:00');
    for (const [i, ch] of [...'CQ DE SP9ABC'].entries()) tr.addChar({ channel: 0, time_s: 1 + i * 0.1, text: ch, conf: 0.97, alt: null, alt_prob: 0 });
    tr.applyWords([{ channel: 0, t_start: 1.6, t_end: 2.1, text: 'SP9ABC', kind: 'call' }]);
    window.__cw.wpm = 24; // what the bar shows is the state of the page
    window.__cw.level = -18;
  });
  await press(page, '.', { ctrlKey: true });
  await page.waitForFunction(() => window.__cwTest.compact().mode === 'inline');
  check('Ctrl+. folds the page into the bar', (await page.isVisible('#compact-bar')) && (await page.isHidden('.topbar')));
  await page.setViewportSize({ width: 900, height: 110 });
  await page.waitForTimeout(300);
  const bar = await page.evaluate(() => ({
    text: document.getElementById('cb-text').textContent,
    h: document.documentElement.scrollHeight,
    call: document.querySelectorAll('#cb-text .k-call').length,
  }));
  check('the bar shows the end of the paragraph, the callsign keeps its colour', bar.text.trim().endsWith('CQ DE SP9ABC') && bar.call === 6, JSON.stringify(bar));
  check('the bar fits in 110 px', bar.h <= 110, `${bar.h}`);
  await page.shot('t187-compact.png');
  await press(page, '.', { ctrlKey: true });
  check('Ctrl+. again brings the page back', (await page.isVisible('.topbar')) && (await page.isHidden('#compact-bar')));
  await page.setViewportSize({ width: 1200, height: 700 });

  // with a Picture-in-Picture window (a stand-in made from a frame: the same document API)
  await page.evaluate(() => {
    Object.defineProperty(window, 'documentPictureInPicture', { configurable: true, value: {
      requestWindow: async (opts) => {
        const f = document.createElement('iframe');
        f.id = 'fake-pip';
        f.style.cssText = `position:fixed;right:0;bottom:0;width:${opts.width}px;height:${opts.height}px`;
        document.body.append(f);
        window.__pipOpts = opts;
        return f.contentWindow;
      },
    } });
  });
  await page.click('#compact-btn');
  await page.waitForFunction(() => window.__cwTest.compact().mode === 'pip');
  const pip = await page.evaluate(() => ({
    inFrame: document.getElementById('fake-pip').contentDocument.getElementById('compact-bar') !== null && !window.__cwTest.compact().inMain,
    size: window.__pipOpts,
    pageKept: !document.body.classList.contains('compact'),
  }));
  check('the bar moves to the Picture-in-Picture window (900 x 110) and the page stays', pip.inFrame && pip.size.width === 900 && pip.size.height === 110 && pip.pageKept, JSON.stringify(pip));
  check(
    'Ctrl+. inside the window closes it and the bar comes back',
    await page.evaluate(() => {
      const d = document.getElementById('fake-pip').contentDocument;
      d.dispatchEvent(new KeyboardEvent('keydown', { key: '.', ctrlKey: true, bubbles: true, cancelable: true }));
      return window.__cwTest.compact().mode === 'off' && window.__cwTest.compact().inMain;
    }),
  );
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
