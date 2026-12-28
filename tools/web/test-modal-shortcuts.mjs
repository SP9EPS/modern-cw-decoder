// T61.1, T61.2, T59.2: a modal window blocks the shortcuts of the page behind it (Settings, the tutorial, the window of
// Ctrl+Shift+B), Tab stays in the window and the focus comes back, and the mark of Ctrl+Shift+B has the time the window was
// opened. usage: node tools/web/test-modal-shortcuts.mjs
import fs from 'node:fs';
import { start } from './harness.mjs';
import { openSettings, closeSettings } from './ui.mjs';

const t = await start('modal-shortcuts', { fakeAudio: true });
const { check } = t;
const press = (page, key, opts = {}) =>
  page.evaluate(
    ([k, o]) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    },
    [key, opts],
  );
// the groups of the shortcuts that must do nothing under a modal window
const GROUPS = {
  tuning: [['ArrowRight'], ['ArrowLeft'], ['ArrowRight', { shiftKey: true }], ['PageUp']],
  area: [['2', { altKey: true }], ['3', { ctrlKey: true }]],
  mode: [['m', { ctrlKey: true }], ['y', { ctrlKey: true }]],
  clearAndMark: [['Backspace', { ctrlKey: true }], ['b', { ctrlKey: true }], ['B', { ctrlKey: true, shiftKey: true }], ['c', { ctrlKey: true, shiftKey: true }]],
  startStop: [['Enter', { ctrlKey: true, shiftKey: true }]],
  contestKeys: [['n'], ['f'], ['k'], ['h'], ['b'], ['x'], ['z']],
  learnKeys: [['p'], ['l'], ['w'], ['o'], ['r'], [','], ['s'], ['1']],
  view: [['+'], ['-'], ['End'], ['.', { ctrlKey: true }], ['=', { ctrlKey: true }], ['0', { ctrlKey: true }]],
};
const snapshot = (page) =>
  page.evaluate(() => ({
    freq: document.getElementById('freq-input').value,
    ws: window.__cw.ws,
    state: window.__cw.state,
    mode: document.getElementById('mode-select').value,
    marks: window.__cw.transcript.marks.length,
    text: window.__cw.transcript.plainText(),
    size: window.__cw.textSize,
    log: window.__cw.shortcutLog.length,
    compact: document.getElementById('compact-bar') ? document.getElementById('compact-bar').hidden : null,
  }));
const downloadJournal = async (page) => {
  await openSettings(page, 'session');
  const [dl] = await Promise.all([page.waitForEvent('download', { timeout: 60000 }), page.click('#journal-btn')]);
  await closeSettings(page);
  return fs
    .readFileSync(await dl.path(), 'utf8')
    .split('\n')
    .filter(Boolean)
    .map((l) => JSON.parse(l));
};
try {
  const page = await t.open({ width: 1200, height: 700 });
  await page.keyboard.press('Control+Shift+Enter');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 60000 });
  // the shortcuts must leave the text alone, so there has to be one, and the reception must not add to it meanwhile: the beeps of the fake microphone
  // give an `E` now and then, in some runs every second. After the first one the microphone is silent; the receiver runs on
  const text = () => page.evaluate(() => window.__cw.transcript.plainText());
  await page.waitForFunction(() => window.__cw.transcript.plainText() !== '', null, { timeout: 60000 });
  await page.evaluate(() => (window.__cw.stream.getAudioTracks()[0].enabled = false));
  // (1.5 s of the sound that was decoded, not of the clock: on a busy computer the receiver is behind)
  const heard = (s) => page.evaluate(() => window.__cw.stats.streamTime).then((t0) => page.waitForFunction(([t, s]) => window.__cw.stats.streamTime > t + s, [t0, s], { timeout: 60000 }));
  for (let last = null; last !== (last = await text()); ) await heard(1.5);
  check('there is a text for the shortcuts to leave alone, and the receiver runs on', (await text()) !== '' && (await page.evaluate(() => window.__cw.state)) === 'running', await text());

  const modals = {
    settings: {
      open: () => page.keyboard.press('Control+,'),
      isOpen: () => page.isVisible('#settings-dialog'),
      close: () => page.keyboard.press('Escape'),
    },
    'window of Ctrl+Shift+B': {
      open: () => press(page, 'B', { ctrlKey: true, shiftKey: true }),
      isOpen: () => page.isVisible('#mark-dialog'),
      close: () => page.keyboard.press('Escape'),
    },
    tutorial: {
      open: async () => {
        await openSettings(page, 'about');
        await page.click('#tutorial-btn');
      },
      isOpen: () => page.isVisible('#tutorial-dialog'),
      close: () => page.keyboard.press('Escape'),
    },
  };
  for (const [name, m] of Object.entries(modals)) {
    await m.open();
    check(`${name}: the window is open`, await m.isOpen());
    for (const [group, keys] of Object.entries(GROUPS)) {
      const before = await snapshot(page);
      const prevented = [];
      for (const [key, opts] of keys) prevented.push(await press(page, key, opts ?? {}));
      const after = await snapshot(page);
      check(`T61.1 ${name}: the ${group} shortcuts do nothing under the window`, JSON.stringify(before) === JSON.stringify(after) && !prevented.some(Boolean), `${JSON.stringify(prevented)} ${JSON.stringify(before).slice(0, 200)} -> ${JSON.stringify(after).slice(0, 200)}`);
    }
    check(`T61.1 ${name}: the receiver still runs`, (await page.evaluate(() => window.__cw.state)) === 'running');
    check(`T61.1 ${name}: the window is still the only one open`, await m.isOpen());
    await m.close();
    check(`${name}: Esc closes the window`, !(await m.isOpen()));
    // after the window the shortcuts work again
    const f0 = Number(await page.inputValue('#freq-input'));
    await press(page, 'ArrowRight');
    check(`T61.1 ${name}: after Esc the arrow tunes again`, Number(await page.inputValue('#freq-input')) !== f0);
    await press(page, 'ArrowLeft');
  }

  // the Settings keep their own keys: Ctrl+, closes them (and Ctrl+F1 goes to About)
  await page.keyboard.press('Control+,');
  check('the Settings open with Ctrl+,', await page.isVisible('#settings-dialog'));
  await page.click('#tab-btn-audio');
  await press(page, 'F1', { ctrlKey: true });
  check('Ctrl+F1 still shows the About tab under the Settings', (await page.evaluate(() => window.__cw.tab)) === 'about' && (await page.isVisible('#settings-dialog')));
  await press(page, ',', { ctrlKey: true });
  check('Ctrl+, closes the Settings', !(await page.isVisible('#settings-dialog')));

  // T61.2: the window of Ctrl+Shift+B keeps Tab, and the focus comes back to what opened it
  await page.focus('#settings-btn');
  await press(page, 'B', { ctrlKey: true, shiftKey: true });
  const inside = [];
  for (let i = 0; i < 8; i++) {
    await page.keyboard.press(i % 2 ? 'Shift+Tab' : 'Tab');
    inside.push(await page.evaluate(() => Boolean(document.activeElement && document.activeElement.closest('#mark-dialog'))));
  }
  for (let i = 0; i < 6; i++) {
    await page.keyboard.press('Tab');
    inside.push(await page.evaluate(() => Boolean(document.activeElement && document.activeElement.closest('#mark-dialog'))));
  }
  check('T61.2: Tab and Shift+Tab stay inside the window of Ctrl+Shift+B', inside.every(Boolean), JSON.stringify(inside));
  const order = [];
  await page.focus('#mark-input');
  for (let i = 0; i < 3; i++) {
    await page.keyboard.press('Tab');
    order.push(await page.evaluate(() => document.activeElement.id));
  }
  check('T61.2: Tab goes field, Save, the cross and round', JSON.stringify(order) === JSON.stringify(['mark-ok', 'mark-close', 'mark-input']), JSON.stringify(order));
  await page.keyboard.press('Shift+Tab');
  check('T61.2: Shift+Tab goes back from the field to the cross', (await page.evaluate(() => document.activeElement.id)) === 'mark-close');
  await page.focus('#mark-input');
  await page.keyboard.press('Escape');
  check('T61.2: the focus returns to the control that opened the window', (await page.evaluate(() => document.activeElement.id)) === 'settings-btn');

  // T61.2: Tab through every card of the Settings never leaves the window (also past the last collapsible header)
  await page.keyboard.press('Control+,');
  for (const tab of await page.$$eval('#settings-tabs [data-tab]', (els) => els.map((e) => e.dataset.tab))) {
    await page.click(`#tab-btn-${tab}`);
    // open the collapsible parts too: their headers are stops of Tab
    await page.evaluate((id) => document.querySelectorAll(`#tab-${id} details`).forEach((d) => (d.open = false)), tab);
    const stops = [];
    for (let i = 0; i < 90; i++) {
      await page.keyboard.press('Tab');
      stops.push(await page.evaluate(() => (document.activeElement && document.activeElement !== document.body && document.activeElement.closest('#settings-dialog') ? 'in' : 'OUT')));
    }
    check(`T61.2: Tab in the Settings tab "${tab}" never drops the focus out of the window (90 presses)`, !stops.includes('OUT'), `${stops.indexOf('OUT')}`);
  }
  await page.keyboard.press('Escape');

  // T59.2: the mark has the time the window was opened; the typed text goes to the journal
  // (the time is read in the same task as the key: on a busy computer seconds pass between two calls from here; and the mark is saved when the sound,
  // not the clock of the test, is far enough past it)
  const opened = await page.evaluate(() => {
    const { streamTime } = window.__cw.stats;
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'B', ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    return streamTime;
  });
  await heard(4.5);
  await page.fill('#mark-input', 'CQ DE SP9ABC');
  const marksBefore = await page.evaluate(() => window.__cw.transcript.marks.length);
  await page.keyboard.press('Enter');
  const mk = await page.evaluate(() => window.__cw.transcript.marks.at(-1).t);
  const nowT = await page.evaluate(() => window.__cw.stats.streamTime);
  check('T59.2: the mark in the text has the time the window was opened', Math.abs(mk - opened) < 1.5 && nowT - mk > 2.5, `opened ${opened} mark ${mk} now ${nowT}`);
  check('T59.2: Enter saved: one mark more, the window is closed', (await page.evaluate(() => window.__cw.transcript.marks.length)) === marksBefore + 1 && !(await page.isVisible('#mark-dialog')));
  const lines = await downloadJournal(page);
  const jm = lines.filter((l) => l.ev === 'mark' && l.text === 'CQ DE SP9ABC');
  check('T59.2: the journal has the mark with the typed text at the opening time', jm.length === 1 && Math.abs(jm[0].t - opened) < 1.5, JSON.stringify(jm));
  const plain = await page.evaluate(() => window.__cw.transcript.plainText());
  check('T59.2: the typed text is not in the copy (only the journal has it)', !plain.includes('CQ DE SP9ABC'));

  // T59.2: a window left open when the run ends is saved, not lost
  const nMarks = await page.evaluate(() => window.__cw.transcript.marks.length);
  await press(page, 'B', { ctrlKey: true, shiftKey: true });
  await page.fill('#mark-input', 'LEFT OPEN');
  await page.evaluate(() => document.getElementById('run-btn').click());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 60000 });
  check('T59.2: the window left open at the end of the run is closed and its mark saved', !(await page.isVisible('#mark-dialog')) && (await page.evaluate(() => window.__cw.transcript.marks.length)) === nMarks + 1);
  const after = await downloadJournal(page);
  check('T59.2: the journal of the ended run has the text typed in that window', after.some((l) => l.ev === 'mark' && l.text === 'LEFT OPEN'));

  // T61.2: Esc in the tutorial of the first visit puts the focus on a control, not on the body
  const first = await t.open({ width: 1200, height: 700, tutorial: true });
  check('the first visit opens the tutorial', await first.isVisible('#tutorial-dialog'));
  await first.keyboard.press('Escape');
  const active = await first.evaluate(() => document.activeElement && document.activeElement.id);
  check('T61.2: Esc in the tutorial leaves the focus on the Start button, not on the body', active === 'run-btn', String(active));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
