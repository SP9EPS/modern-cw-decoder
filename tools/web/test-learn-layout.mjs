// T56.1 / T56.7: the layout of the Learn area while a LIVE scene is decoded (the measure of T51.9 was taken before decoding): in windows of
// 800x600, 900x600, 1280x720 and 1200x800 the field of the rows keeps its minimal height, the newest row is inside it (the field follows it),
// the field is inside the window, and it is so with a question of the quiz over it too. Chromium's fake microphone plays the contest scene in a loop.
// usage: node tools/web/test-learn-layout.mjs   (after tools/web/build.sh; about 4 minutes)
import { fileURLToPath } from 'node:url';
import { start } from './harness.mjs';

const t = await start('learn-layout', { audioFile: 'testdata/web/scene-contest-8k.wav' });
const { check } = t;
const MIN_ROWS = 120;
const MIN_ROWS_LOW = 64; // below 640 px of height the field may shrink to two rows (T57.1 D2: with a playing file and the note about the sound the status bar was covered)
const minRows = (h) => (h < 640 ? MIN_ROWS_LOW : MIN_ROWS);
const measure = (page) =>
  page.evaluate(() => {
    const r = document.getElementById('learn-rows');
    const b = r.getBoundingClientRect();
    const last = r.lastElementChild ? r.lastElementChild.getBoundingClientRect() : null;
    return {
      h: Math.round(b.height),
      inWindow: b.bottom <= window.innerHeight + 1 && b.top >= 0,
      count: r.children.length,
      // the newest row is inside the field (its lower edge not under the field, its upper edge not above it)
      lastInside: last ? last.bottom <= b.bottom + 2 && last.bottom > b.top : false,
      atEnd: r.scrollHeight - r.scrollTop - r.clientHeight < 8,
      quiz: !document.getElementById('learn-quiz').hidden,
      // the bar of the stations (the current station and its light) is not squeezed away by the field
      stationsH: Math.round(document.getElementById('learn-stations').getBoundingClientRect().height),
    };
  });
try {
  // T56.7 review: both panels stored open (and the card of the stations open) in a low window: the sound panel folds (the window has room for one), the text
  // area is never lower than 120 px, and the two panel buttons stay in one line at 800 px in every language that was seen to wrap
  for (const [w, h, lang] of [[800, 600, 'pl'], [800, 600, 'es'], [800, 600, 'nl'], [800, 600, 'de'], [900, 600, 'en'], [1366, 640, 'pl']]) {
    const page = await t.open({ width: w, height: h, lang, theme: 'light' }); // the harness opens both panels and the card by default
    await page.click('#ws-learn-btn');
    await page.waitForTimeout(300);
    const m = await page.evaluate(() => {
      const r = document.getElementById('learn-rows').getBoundingClientRect();
      const a = document.getElementById('learn-aids-btn').getBoundingClientRect();
      const s = document.getElementById('learn-sound-btn').getBoundingClientRect();
      return { h: Math.round(r.height), top: Math.round(r.top + window.scrollY), low: window.innerHeight < 720, aOpen: !document.getElementById('learn-aids').hidden, sOpen: !document.getElementById('learn-sound').hidden, oneLine: Math.abs(a.top - s.top) < 4 };
    });
    check(`${w}x${h} ${lang} with both panels stored open: the text area is at least ${minRows(h)} px and the low window shows one panel (the aids)`, m.aOpen && (m.low ? !m.sOpen : m.sOpen) && m.h >= minRows(h), JSON.stringify(m));
    check(`${w}x${h} ${lang}: the two panel buttons are in one line`, m.oneLine, JSON.stringify(m));
    await page.close();
  }
  for (const [w, h] of [[800, 600], [900, 600], [1280, 720], [1200, 800]]) {
    const page = await t.open({ width: w, height: h, lang: 'pl', theme: 'light', panelsDefault: true });
    await page.click('#ws-learn-btn');
    await page.click('#run-btn');
    // wait for the first rows of the scene (live decoding, so no fixed time)
    await page.waitForFunction(() => document.getElementById('learn-rows').children.length >= 2, null, { timeout: 60000 });
    const samples = [];
    for (let i = 0; i < 6; i++) {
      await page.waitForTimeout(1500);
      samples.push(await measure(page));
    }
    const bad = samples.filter((m) => m.h < minRows(h) || m.stationsH < 26 || !m.inWindow || !m.lastInside || !m.atEnd);
    check(`${w}x${h} after decoding started: the field has at least ${minRows(h)} px, is in the window and the newest row is in view (6 samples)`, bad.length === 0, JSON.stringify(bad[0] || samples[0]));
    // the same with a question of the quiz over the rows (the page's own shape: options and no answer yet)
    await page.click('#learn-aids-btn');
    await page.click('#learn-quiz-on');
    await page.click('#learn-aids-btn'); // set once, the panel is folded again
    await page.evaluate(() => window.__cwTest.workerMessage({ type: 'quiz', json: JSON.stringify({ options: ['DL1ABC', 'OK1ABC', 'SP9ABC', 'S52AB'], answer: null, correct: null }) }));
    await page.waitForTimeout(300);
    const q = await measure(page);
    check(`${w}x${h} with the quiz: the question is shown, the field keeps ${minRows(h)} px and the newest row`, q.quiz && q.h >= minRows(h) && q.stationsH >= 26 && q.inWindow && q.lastInside, JSON.stringify(q));
    check(`${w}x${h}: no page errors`, page.errors.length === 0, page.errors.join(' | '));
    await page.close();
  }
  // T57.1 D2: a WAV file plays in the Learn area of a low window (the bar of the file and the note that the file has no sound of the monitor): the field of
  // the rows gives way and the status bar is not covered
  for (const [w, h] of [[1024, 600], [800, 600]]) {
    const page = await t.open({ width: w, height: h, lang: 'pl', theme: 'light', panelsDefault: true });
    await page.click('#ws-learn-btn');
    await page.setInputFiles('#open-wav-input', fileURLToPath(new URL('../../testdata/web/scene-contest-8k.wav', import.meta.url)));
    await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.wavRun, null, { timeout: 30000 });
    await page.waitForFunction(() => document.getElementById('learn-rows').children.length >= 1, null, { timeout: 60000 });
    await page.waitForTimeout(800);
    const m = await page.evaluate(() => {
      const box = (id) => document.getElementById(id).getBoundingClientRect();
      const bar = document.querySelector('#file-progress');
      const status = document.querySelector('footer, #status-bar, .status-bar');
      const panel = document.getElementById('learn-panel');
      return { rows: Math.round(box('learn-rows').height), rowsBottom: Math.round(box('learn-rows').bottom), panelBottom: Math.round(box('learn-panel').bottom), panelOverflow: panel.scrollHeight - panel.clientHeight, statusTop: status ? Math.round(status.getBoundingClientRect().top) : null, fileBar: !bar.hidden, mainBottom: Math.round(document.querySelector('main').getBoundingClientRect().bottom), scrollY: window.scrollY, docH: document.documentElement.scrollHeight };
    });
    check(`${w}x${h} a file plays in the Learn area: the field keeps ${MIN_ROWS_LOW} px, the file bar shows and the status bar is not covered`, m.fileBar && m.rows >= MIN_ROWS_LOW && m.statusTop !== null && m.panelBottom <= m.statusTop + 1 && m.mainBottom <= m.statusTop + 1 && (w < 1024 || m.panelOverflow <= 8), JSON.stringify(m));
    check(`${w}x${h} the page does not scroll`, m.docH <= h + 1, JSON.stringify(m));
    await page.close();
  }
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
