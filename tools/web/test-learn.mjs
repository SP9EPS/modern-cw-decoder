// M49 T49.3: the Learn area: hidden letters are dots, the delay and the unit change what is hidden, "show all" (the button and R)
// reveals everything, the transcript keeps the full text. usage: node tools/web/test-learn.mjs
import { start } from './harness.mjs';

const t = await start('learn', { fakeAudio: true });
const { check } = t;
const { rowRuns, MASK, glossaryText, LEARN_LOW_H, panelMark, minRowsPx } = await import('../../web/learn.js');

// pure: dots for hidden letters, spaces stay, a revealed doubtful letter keeps its marks
const item = (text, confidence, revealed) => ({ text, confidence, revealed });
const runs = rowRuns([item('C', 0.9, true), item(' ', 1, true), item('D', 0.9, false), item('E', 0.9, false)]);
check('hidden letters are dots, the space stays', runs.map((r) => r.text).join('') === `C ${MASK}${MASK}`, JSON.stringify(runs));
check('hidden letters carry the class m', runs.some((r) => r.cls === 'm'));
const q = rowRuns([item('K', 0.1, true)], 0.7, 0.3);
check('an unreadable revealed letter is a ?', q[0].text === '?' && q[0].cls === 'q', JSON.stringify(q));

// T49.7: the words of the glossary are runs of their own with the term; a word drawn with a ? or a hidden one has none
const word = (text, revealed, confidence = 0.9) => [...text].map((c) => item(c, confidence, revealed));
const g1 = [...word('CQ', true), item(' ', 1, true), ...word('QTH', true)];
const gruns = rowRuns(g1, 0.7, 0.3, [{ from: 0, to: 2, term: 'CQ' }, { from: 3, to: 6, term: 'QTH' }]);
check('a term is a run of its own', gruns.filter((r) => r.term).map((r) => `${r.term}:${r.text}`).join(',') === 'CQ:CQ,QTH:QTH', JSON.stringify(gruns));
const g2 = [...word('Q', true), item('T', 0.1, true), item('H', 0.9, true)];
check('a word with a ? has no term', rowRuns(g2, 0.7, 0.3, [{ from: 0, to: 3, term: 'QTH' }]).every((r) => !r.term));
check('the glossary line of a term', glossaryText('AR|end\nQTH|location', 'QTH') === 'location' && glossaryText('AR|end', 'QTH') === null);

// T56.7: the panels "Hints" and "Sound" are folded by default (the vectors of `the_panels_are_folded_by_default_and_their_marks_follow_the_state` in crates/cw-app/src/learn_ui.rs; the limit of the title is the program's)
check('the limit is 720, as in the program', LEARN_LOW_H === 720 && /pub const LEARN_LOW_H: f32 = 720\.0;/.test((await import('node:fs')).readFileSync(new URL('../../crates/cw-app/src/learn_ui.rs', import.meta.url), 'utf8')));
check('the marks as the program has them', panelMark(false)[0] === '▸' && panelMark(true)[0] === '▾' && panelMark(false)[1] !== panelMark(true)[1]);
// T56.1: the least height of the rows for the lines under them, as the program's `MIN_ROWS_H`, `MIN_ROWS_H_LOW` and `LOW_H` (64 px below 640 px, T57.1 D2)
const progSrc = (await import('node:fs')).readFileSync(new URL('../../crates/cw-app/src/learn_ui.rs', import.meta.url), 'utf8');
check('the least height of the rows is the program\'s', minRowsPx(600) === 64 && minRowsPx(639) === 64 && minRowsPx(640) === 120 && minRowsPx(900) === 120 && /pub const MIN_ROWS_H: f32 = 120\.0;/.test(progSrc) && /pub const MIN_ROWS_H_LOW: f32 = 64\.0;/.test(progSrc) && /pub const LOW_H: f32 = 640\.0;/.test(progSrc));

try {
  // T56.7 on the page, in three languages and a low window: the panels are folded, their buttons open them from the mouse and the keyboard, the choice is kept,
  // the text area keeps its height (T56.1: the field of the rows is never lower than 120 px; T51.9 measured 140 px at 900 x 600 with the rows folded and the card of the stations open) and the keys of the area work with the panels folded
  for (const lang of ['de', 'en', 'pl']) {
    const low = await t.open({ width: 900, height: 600, lang, panelsDefault: true });
    await low.click('#ws-learn-btn');
    await low.waitForTimeout(250);
    const state = () => low.evaluate(() => ({ rows: document.getElementById('learn-rows').getBoundingClientRect().height, aids: document.getElementById('learn-aids').getBoundingClientRect().height, sound: document.getElementById('learn-sound').getBoundingClientRect().height, aexp: document.getElementById('learn-aids-btn').getAttribute('aria-expanded'), sexp: document.getElementById('learn-sound-btn').getAttribute('aria-expanded'), title: document.getElementById('learn-aids-btn').title, stations: document.getElementById('learn-stations').classList.contains('folded') }));
    const m = await state();
    check(`${lang} 900 x 600: both panels and the stations card are folded, the field of the rows keeps its minimal height (64 px below 640 px of window height, T57.1 D2; it was 120 px and covered the status bar)`, m.aexp === 'false' && m.sexp === 'false' && m.aids === 0 && m.sound === 0 && m.stations && m.rows >= 64 && m.title.length > 10, JSON.stringify(m));
    check(`${lang}: the buttons are named after the panels`, (await low.textContent('#learn-aids-btn')).includes((await low.textContent('#learn-aids-label'))) && (await low.textContent('#learn-sound-btn')).trim().length > 2);
    await low.click('#learn-aids-btn');
    await low.waitForTimeout(100);
    const o1 = await state();
    check(`${lang}: the button opens the aids, the mark turns, the choice is stored, the other panel stays`, o1.aexp === 'true' && o1.aids > 0 && o1.sound === 0 && (await low.textContent('#learn-aids-btn')).includes('▾') && (await low.evaluate(() => localStorage.getItem('cw.learn_aids_open'))) === '1', JSON.stringify(o1));
    // the keyboard: focus the button of the sound panel, Enter opens, Space folds
    await low.focus('#learn-sound-btn');
    await low.keyboard.press('Enter');
    await low.waitForTimeout(100);
    check(`${lang}: Enter on the button opens the sound panel (aria-expanded)`, (await low.getAttribute('#learn-sound-btn', 'aria-expanded')) === 'true' && (await state()).sound > 0);
    // T56.7 review: a window lower than 720 px has room for one panel, opening the sound panel folds the aids (and the choice is stored so)
    check(`${lang} 900 x 600: opening the second panel folds the first (accordion)`, (await low.getAttribute('#learn-aids-btn', 'aria-expanded')) === 'false' && (await state()).aids === 0 && (await low.evaluate(() => localStorage.getItem('cw.learn_aids_open'))) === '0');
    check(`${lang}: the tooltip of a panel button lists what the panel holds`, await low.evaluate(() => {
      const txt = (sel) => document.querySelector(sel).textContent.trim();
      const a = document.getElementById('learn-aids-btn').title;
      const so = document.getElementById('learn-sound-btn').title;
      return a.includes(txt('#learn-quiz-on + span')) && a.includes(txt('#learn-hand-on + span')) && so.includes(txt('#learn-farns-label')) && so.includes(txt('#learn-tone-on + span')) && so.includes(document.getElementById('learn-volume').closest('label').firstElementChild.textContent.trim());
    }));
    // the switch that makes the replays audible is in the replay row (T56.7 review), with the panel folded or open
    check(`${lang}: the checkbox Listen stands in the replay row, before the replay buttons, outside the panel`, await low.evaluate(() => { const m = document.getElementById('learn-monitor-on'); const r = document.querySelector('.learn-replay'); return m.closest('.learn-bar') === r.closest('.learn-bar') && !m.closest('#learn-sound') && !!(m.compareDocumentPosition(r) & Node.DOCUMENT_POSITION_FOLLOWING); }));
    await low.keyboard.press('Space');
    await low.waitForTimeout(100);
    check(`${lang}: Space folds it again`, (await low.getAttribute('#learn-sound-btn', 'aria-expanded')) === 'false' && (await state()).sound === 0);
    await low.click('#learn-aids-btn');
    // the focus order: the buttons come right after the first row, the panel under its button
    const order = await low.evaluate(() => {
      const idx = (id) => [...document.querySelectorAll('#learn-panel button, #learn-panel input, #learn-panel [tabindex]')].findIndex((e) => e.id === id);
      return [idx('learn-show-btn'), idx('learn-aids-btn'), idx('learn-sound-btn'), idx('learn-keybar-on'), idx('learn-word-btn')];
    });
    check(`${lang}: the focus order is: Show all, the two buttons, the aids, then the replay row`, order.every((x, i) => x >= 0 && (i === 0 || x > order[i - 1])), JSON.stringify(order));
    if (lang === 'en') {
      await low.reload();
      await low.click('#ws-learn-btn');
      check('after a reload the aids are still open and the sound panel folded', (await low.getAttribute('#learn-aids-btn', 'aria-expanded')) === 'true' && (await low.getAttribute('#learn-sound-btn', 'aria-expanded')) === 'false');
      // the keys of the area work with a panel folded: the delay is stepped by the key, the checkbox "Listen" is not needed
      const press = (key) => low.evaluate((k) => { const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }); document.body.dispatchEvent(e); return e.defaultPrevented; }, key);
      check('with the panels folded ] and [ still step the delay', (await press(']')) === true && (await low.textContent('#learn-lag-out')) === '2' && (await press('[')) === true && (await low.textContent('#learn-lag-out')) === '1');
      await low.click('#learn-aids-btn');
      // the warning about the feedback stays while the sound panel is folded
      await low.evaluate(() => { document.getElementById('learn-monitor-note').hidden = false; });
      check('the feedback warning is shown with the sound panel folded, and so is the switch Listen (in the replay row)', (await low.isVisible('#learn-monitor-note')) && !(await low.isVisible('#learn-sound')) && (await low.isVisible('#learn-monitor-on')));
    }
    await low.close();
  }
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the Learn panel is shown', await page.isVisible('#learn-panel'));
  check('the plain text area is hidden', !(await page.isVisible('#decoded-text')));
  // the warning of the listening stands in the column of the panel: it takes its own lines and no more of the room of the text
  const heights = (shown) => page.evaluate((on) => {
    const note = document.getElementById('learn-monitor-note');
    note.hidden = !on;
    return ['learn-rows', 'learn-monitor-note'].map((id) => document.getElementById(id).getBoundingClientRect().height);
  }, shown);
  const [free] = await heights(false);
  const [beside, warning] = await heights(true);
  await heights(false);
  check('the warning of the listening takes only its own lines from the text', warning > 10 && warning < 60 && Math.abs(free - warning - beside) <= 1, `${free} px without it, ${beside} px beside ${warning} px`);
  check('the delay is 1 by default', (await page.textContent('#learn-lag-out')) === '1');
  await page.click('#learn-unit-chars');
  check('characters allow up to 20', (await page.getAttribute('#learn-lag', 'max')) === '20');
  await page.click('#learn-unit-words');
  check('words allow up to 5', (await page.getAttribute('#learn-lag', 'max')) === '5');

  await page.feed('ragchew');
  await page.waitForTimeout(500);
  const text = await page.evaluate(() => window.__cwTest.text());
  const rows = async () => page.$$eval('#learn-rows .learn-row', (els) => els.map((e) => e.textContent));
  check('the transcript keeps the full text (no dots)', text.length > 10 && !text.includes('•'), JSON.stringify(text.slice(0, 60)));
  const ended = await rows();
  check('the end of the session reveals the tail (no dots left)', ended.length > 0 && !ended.join('').includes(MASK), JSON.stringify(ended));
  // the feed ends the session, which reveals the tail; so check the dots with injected snapshots
  const snap = {
    channel: 0,
    rows: [{ t_start: 0, raw: [...'CQ DE'].map((c, i) => item(c, 0.9, i < 2)) }],
  };
  await page.evaluate((s) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s) }), snap);
  const r = await rows();
  check('a snapshot with hidden letters shows dots in the raw row', r.length === 1 && r[0].endsWith(`CQ ${MASK}${MASK}`), JSON.stringify(r));
  check('the page holds no letter of the hidden part', !r[0].includes('DE'), JSON.stringify(r));

  // T61.3: End goes to the newest row of the field of the rows (it used to scroll the hidden transcript), also with the focus in the field
  {
    const long = { channel: 0, rows: Array.from({ length: 3 }, (_, k) => ({ t_start: k * 100, raw: [...'CQ CQ DE SP9XYZ '.repeat(40)].map((c) => item(c, 0.9, false)) })) };
    await page.evaluate((s2) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) }), long);
    const fromEnd = () => page.evaluate(() => { const e = document.getElementById('learn-rows'); return { over: e.scrollHeight > e.clientHeight + 20, away: e.scrollHeight - e.scrollTop - e.clientHeight }; });
    const toTop = () => page.evaluate(() => { document.getElementById('learn-rows').scrollTop = 0; });
    const endKey = () => page.evaluate(() => { const e = new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }); (document.activeElement || document.body).dispatchEvent(e); return e.defaultPrevented; });
    await toTop();
    await page.waitForTimeout(100);
    const a0 = await fromEnd();
    check('T61.3: the rows overflow their field and sit at the top', a0.over && a0.away > 20, JSON.stringify(a0));
    await endKey();
    await page.waitForTimeout(100);
    check('T61.3: End scrolls the rows to the newest row', (await fromEnd()).away < 2);
    await toTop();
    await page.evaluate(() => document.getElementById('learn-rows').focus());
    await page.waitForTimeout(100);
    check('T61.3: End with the focus in the field of the rows scrolls it too', (await endKey()) === true && (await fromEnd()).away < 2);
    await toTop();
    await page.waitForTimeout(100);
    await page.evaluate((s2) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) }), long);
    check('T61.3: after scrolling up the drawing keeps the place', (await fromEnd()).away > 20);
    await endKey();
    await page.waitForTimeout(100);
    await page.evaluate((s2) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) }), snap);
    await page.evaluate((s2) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) }), long);
    check('T61.3: and after End the field follows the newest row again', (await fromEnd()).away < 2);
    // a line comes under the field right after our own scroll to the end, before the event of that scroll: the learner did not scroll, so the field follows on
    await page.evaluate((s2) => {
      window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) });
      document.getElementById('learn-monitor-note').hidden = false;
    }, { channel: 0, rows: [...long.rows, { ...long.rows[0], t_start: 300 }] });
    await page.waitForTimeout(100);
    const f0 = await fromEnd();
    check('the field follows the newest row when a line under it takes its height', f0.over && f0.away < 2, JSON.stringify(f0));
    await page.evaluate(() => { document.getElementById('learn-monitor-note').hidden = true; });
    // a slow move up, a pixel a frame, is the learner's as well: the next row does not pull the text back
    await endKey();
    await page.waitForTimeout(100);
    await page.evaluate(async () => {
      const e = document.getElementById('learn-rows');
      for (let i = 0; i < 40; i++) {
        e.scrollTop -= 1;
        await new Promise((r) => requestAnimationFrame(r));
      }
    });
    const slow = await fromEnd();
    await page.evaluate((s2) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) }), { channel: 0, rows: [...long.rows, { ...long.rows[0], t_start: 300 }, { ...long.rows[0], t_start: 400 }] });
    check('a slow scroll up, a pixel at a time, keeps the place', slow.away > 30 && slow.away < 50 && (await fromEnd()).away > 50, `${JSON.stringify(slow)} then ${JSON.stringify(await fromEnd())}`);
    await page.evaluate((s2) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s2) }), snap);
  }

  // T49.7: a revealed term has its explanation on the pointer and on the keyboard focus; a hidden word has none
  const gsnap = {
    channel: 0,
    rows: [{ t_start: 0, raw: [...word('QTH', true), item(' ', 1, true), ...word('QRZ', false)], terms: [{ from: 0, to: 3, term: 'QTH' }] }],
  };
  await page.evaluate((s) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify(s) }), gsnap);
  check('only the revealed term is focusable', (await page.$$('#learn-rows .gl')).length === 1);
  await page.hover('#learn-rows .gl');
  const tip = await page.textContent('.learn-gloss');
  check('the pointer shows the explanation', tip.startsWith('QTH: ') && tip.length > 8, tip);
  await page.mouse.move(0, 0);
  check('it goes away with the pointer', (await page.$$('.learn-gloss')).length === 0);
  await page.focus('#learn-rows .gl');
  check('the keyboard focus shows it too', (await page.$$('.learn-gloss')).length === 1);
  await page.keyboard.press('Escape');
  check('Escape hides it', (await page.$$('.learn-gloss')).length === 0);
  check('the hidden word has no explanation in the page', !(await page.textContent('#learn-rows')).includes('QRZ'));

  // keys: R and the button are taken in the area only
  const press = (key) =>
    page.evaluate((k) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    }, key);
  check('] raises the delay', (await press(']')) === true && (await page.textContent('#learn-lag-out')) === '2');
  check('[ lowers the delay', (await press('[')) === true && (await page.textContent('#learn-lag-out')) === '1');
  await page.click('#learn-mask');
  check('the mask off disables the slider', await page.isDisabled('#learn-lag'));
  await page.click('#learn-mask');
  // T49.9: the blind mode has no delay and no mask; going back to words keeps the delay chosen before
  await page.click('#learn-unit-blind');
  check('blind: the slider and the mask are off and the delay reads as unlimited', (await page.isDisabled('#learn-lag')) && (await page.isDisabled('#learn-mask')) && (await page.textContent('#learn-lag-out')) === '\u221e');
  check('blind: [ and ] have nothing to change', (await press(']')) === true && (await page.textContent('#learn-lag-out')) === '\u221e' && (await page.evaluate(() => localStorage.getItem('cw.learn_lag'))) !== '0');
  await page.click('#learn-unit-words');
  check('back to words: the delay is the one of before (limited to 5)', !(await page.isDisabled('#learn-lag')) && Number(await page.textContent('#learn-lag-out')) >= 1);
  // T49.4: the sound row is there; without a running sound-card capture it is disabled and its keys pass
  check('the sound controls are disabled without a capture', (await page.isDisabled('#learn-pause-btn')) && (await page.isDisabled('#learn-live-btn')));
  // T56.6: the switch "Monitor" can be set before Start (it is read when the monitor starts), so it is not disabled
  check('the switch of the monitor can be set before Start', !(await page.isDisabled('#learn-monitor-on')));
  check('the sound keys pass without a monitor', (await press(',')) === false && (await press('w')) === false && (await press('p')) === false && (await press('l')) === false);
  await page.click('#ws-ragchew-btn');
  check('in another area R is left alone', (await press('r')) === false && (await press(']')) === false);
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
