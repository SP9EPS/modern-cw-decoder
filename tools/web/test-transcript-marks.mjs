// T59.1, T59.3, T59.4, T59.5: the order of marks over sessions, the rest of a transmission cut by Clear, the repeated marks, the buttons without
// text, the mark button of the touch screen, the leaving guard, the UTC name of the .txt, the mark in the rows of the Learn area.
// usage: node tools/web/test-transcript-marks.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { root, start } from './harness.mjs';

const t = await start('transcript-marks', { fakeAudio: true });
const { check } = t;
const LANGS = ['pl', 'en', 'cs', 'de', 'es', 'fr', 'it', 'ja', 'ko', 'nl', 'pt', 'pt-BR', 'ru', 'sv', 'uk', 'zh'];
const say = (page, channel, t0, word, clock) =>
  page.evaluate(
    ({ channel, t0, word, clock }) => {
      const ch = (time, text) => ({ type: 'char', channel, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
      window.__cwTest.inject([...(clock ? [{ type: 'paragraph', channel, t_start: t0, clock }] : []), ...[...word].map((c, i) => ch(t0 + i * 0.1, c))]);
    },
    { channel, t0, word, clock },
  );
const lines = (page) => page.evaluate(() => window.__cw.transcript.plainText().split('\n'));
const mark = (page, time, clock = '12:00:00') => page.evaluate(({ time, clock }) => window.__cw.transcript.addMark({ t: time, clock, text: `MARK ${clock}`, mergeable: true }), { time, clock });
try {
  const page = await t.open({ width: 1200, height: 700 });

  // T59.1: a second session restarts the stream time at 0; its rows and marks come after those of the first
  await say(page, 3, 10, 'AAA', '10:00:10');
  await mark(page, 30, '10:00:30');
  await page.evaluate(() => window.__cw.transcript.beginSession());
  await say(page, 3, 5, 'BBB', '10:05:05');
  await mark(page, 8, '10:05:08');
  let got = await lines(page);
  check('T59.1: two sessions give the rows and marks in the order of the screen', got.length === 4 && got[0].includes('AAA') && got[1] === 'MARK 10:00:30' && got[2].includes('BBB') && got[3] === 'MARK 10:05:08', JSON.stringify(got));
  const dom = await page.$$eval('#decoded-text > *', (els) => els.map((e) => (e.classList.contains('mark-line') ? 'M' : 'R')).join(''));
  check('T59.1: the screen has the same order', dom === 'RMRM', dom);

  // Clear -> a new session -> Undo: the old text and its mark come first
  await page.click('#clear-btn');
  await page.evaluate(() => window.__cw.transcript.beginSession());
  await say(page, 3, 2, 'CCC', '10:09:02');
  await mark(page, 4, '10:09:04');
  await page.click('#undo-clear-btn');
  got = await lines(page);
  check('T59.1: Clear, a new session, Undo: the old text and marks stay before the new ones', got.length === 6 && got[0].includes('AAA') && got[1] === 'MARK 10:00:30' && got[3] === 'MARK 10:05:08' && got[4].includes('CCC') && got[5] === 'MARK 10:09:04', JSON.stringify(got));

  // T59.3: Clear in the middle of a transmission: the rest has its time and sender; two channels at once
  await page.click('#clear-btn');
  await page.evaluate(() => window.__cw.transcript.beginSession());
  await say(page, 3, 100, 'DL1', '12:00:00');
  await say(page, 4, 100.05, 'G3X', '12:00:01');
  await page.evaluate(() => {
    window.__cw.transcript.setSender({ channel: 3, t_start: 100, label: 'DL1ABC', mine: false });
    window.__cw.transcript.setSender({ channel: 4, t_start: 100.05, label: 'G3XYZ', mine: true }, 'moje');
  });
  await page.click('#clear-btn'); // the undo of the first Clear is replaced by this one (the text is not empty)
  await say(page, 3, 100.5, 'ABC');
  await say(page, 4, 100.55, 'YZ');
  got = await lines(page);
  check('T59.3: the rest of a cut transmission is a row with the time of the cut one (two channels)', got.length === 2 && got.some((l) => l.startsWith('12:00:00') && l.includes('ABC')) && got.some((l) => l.startsWith('12:00:01') && l.includes('YZ')), JSON.stringify(got));
  check('T59.3: no line of the copy starts with a space', got.every((l) => l === l.trimStart()), JSON.stringify(got));
  const senders = await page.$$eval('#decoded-text .row .sender', (els) => els.map((e) => e.textContent));
  check('T59.3: the continuation has the sender of the cut row', senders.join('|') === 'DL1ABC|moje', senders.join('|'));
  await page.evaluate(() => window.__cw.transcript.beginSession());
  await say(page, 9, 1, 'XY'); // no paragraph, no cut row: a row without a time, and still no leading space
  got = await lines(page);
  check('T59.3: a row that has no time (nothing to continue) has no leading space either', got.every((l) => l === l.trimStart()) && got.some((l) => l.includes('XY')), JSON.stringify(got));

  // FUNC6.3: a correction by the context takes the marks only from the letters it changed (as the program and the letters of the waterfall)
  /** Reads `signs` ([text, confidence], every 0.1 s from `t0`) in a new row, applies the correction and gives the row: text, the marks of each letter. */
  const correct = (signs, raw, ctx, { t0 = 20, words = [], limits = null } = {}) =>
    page.evaluate(
      ({ signs, raw, ctx, t0, words, limits }) => {
        const tr = window.__cw.transcript;
        tr.beginSession();
        const chars = signs.map(([text, conf], i) => ({ type: 'char', channel: 5, time_s: t0 + i * 0.1, text, conf, alt: null, alt_prob: 0 }));
        window.__cwTest.inject([{ type: 'paragraph', channel: 5, t_start: t0, clock: '12:00:00' }, ...chars]);
        const before = tr.rows.at(-1).text;
        const ok = tr.applyRevision({ channel: 5, t_start: t0, t_end: t0 + 0.1 * (signs.length - 1), raw, ctx, alternatives: [] });
        if (words.length) tr.applyWords(words.map((w) => ({ channel: 5, ...w })));
        if (limits) tr.setThresholds(limits);
        const row = tr.rows.at(-1);
        const marks = row.chars.map((c) => c.span.textContent + [...c.span.classList].filter((k) => ['q', 'u', 'rev', 'k-call'].includes(k)).sort().map((k) => `.${k}`).join('')).join(' ');
        return { ok, before, text: row.text, marks };
      },
      { signs, raw, ctx, t0, words, limits },
    );
  const unsure = [['S', 0.9], ['P', 0.5], ['9', 0.2], ['A', 0.9], ['8', 0.4], ['C', 0.9]];
  let c = await correct(unsure, 'SP9A8C', 'SP9ABC');
  check('FUNC6.3: a corrected letter is certain, the others keep their marks', c.ok && c.before === 'SP?A8C' && c.text === 'SP?ABC' && c.marks === 'S P.u ?.q A B.rev C', JSON.stringify(c));
  c = await correct(unsure, 'SP9A8C', 'SP9ABC', { limits: { uncertain: 0, unreadable: 0 } });
  check('FUNC6.3: they follow the limits of the setting', c.text === 'SP9ABC' && c.marks === 'S P 9 A B.rev C', JSON.stringify(c));
  await page.evaluate(() => window.__cw.transcript.setThresholds({ uncertain: 0.6, unreadable: 0.3 }));
  c = await correct([...'TU '].map((x) => [x, 0.9]).concat([['<SK>', 0.5], [' ', 1]], [...'DL1AB8'].map((x) => [x, 0.9])), 'TU <SK> DL1AB8', 'TU <SK> DL1ABC', { words: [{ t_start: 20.5, t_end: 21, text: 'DL1ABC', kind: 'call' }] });
  check('FUNC6.3: a prosign is one letter, and the callsign after it has its colour', c.ok && c.marks === 'T U   <SK>.u   D.k-call L.k-call 1.k-call A.k-call B.k-call C.k-call.rev', JSON.stringify(c));
  // the decoder may begin a transmission with the space of the pause: the text has no such space, the correction does
  const late = [[' ', 1], ...[...'DL1AB8'].map((x) => [x, 0.9])];
  for (const ctx of [' DL1ABC', 'DL1ABC']) {
    c = await correct(late, ' DL1AB8', ctx);
    check(`FUNC6.3: a correction that begins with a space is applied (${JSON.stringify(ctx)})`, c.ok && c.before === 'DL1AB8' && c.text === 'DL1ABC' && c.marks === 'D L 1 A B C.rev', JSON.stringify(c));
  }
  c = await correct([['K', 0.9], ...late], 'K DL1AB8', 'K DL1ABC');
  check('FUNC6.3: a space inside the text stays', c.ok && c.text === 'K DL1ABC', JSON.stringify(c));
  c = await correct(late, ' DL1XYZ', ' DL1ABC');
  check('FUNC6.3: a correction of another text is not applied', !c.ok && c.text === 'DL1AB8', JSON.stringify(c));

  // T67.33e: the corrections of parts that begin inside of a run of T, as the engine reports them (the program has the same cases)
  const runs = JSON.parse(fs.readFileSync(path.join(root, 'testdata/ui/run-of-t.json'), 'utf8')).cases;
  for (const late of [false, true]) {
    for (const one of runs) {
      const got = await page.evaluate(({ one, late }) => {
        const tr = window.__cw.transcript;
        tr.beginSession();
        const s = (ms) => 20 + ms / 1000;
        const chars = one.chars.map(([text, ms]) => ({ type: 'char', channel: 5, time_s: s(ms), text, conf: 0.9, alt: null, alt_prob: 0 }));
        window.__cwTest.inject([{ type: 'paragraph', channel: 5, t_start: 20, clock: '12:00:00' }, ...(late ? chars : [])]);
        const applied = one.revisions.map((r) => {
          // the characters of the part, unless all are there
          if (!late) window.__cwTest.inject(chars.filter((c) => c.time_s >= s(r.t_start) - 1e-6 && c.time_s <= s(r.t_end) + 1e-6));
          return tr.applyRevision({ channel: 5, t_start: s(r.t_start), t_end: s(r.t_end), raw: r.raw, ctx: r.ctx, second: true, alternatives: [] });
        });
        return { applied, text: tr.rows.at(-1).text };
      }, { one, late });
      // (no row begins with a space)
      const all = got.applied.every((ok) => ok);
      check(`T67.33e: ${JSON.stringify(one.raw)} becomes ${JSON.stringify(one.ctx)}${late ? ' (all is there)' : ''}`, all && got.text.trimStart() === one.last.trimStart(), JSON.stringify(got));
    }
  }

  // a correction of a part whose characters were all dropped comes after "Clear": the text before it is gone, and it does not come back
  const gone = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    tr.beginSession();
    const say = (text, t0) => window.__cwTest.inject([...text].map((c, i) => ({ type: 'char', channel: 5, time_s: t0 + i * 0.2, text: c, conf: 0.9, alt: null, alt_prob: 0 })));
    say('TTTTT', 20);
    document.getElementById('clear-btn').click();
    const rev = { channel: 5, t_start: 21.2, t_end: 21.8, raw: '', ctx: 'K1ABC', second: true, alternatives: [] };
    const empty = tr.applyRevision(rev);
    say('CQ', 23);
    return { empty, later: tr.applyRevision(rev), text: tr.rows.at(-1).text };
  });
  check('T67.33e: a cleared text does not come back with a correction that has no raw text', !gone.empty && !gone.later && gone.text === 'CQ', JSON.stringify(gone));

  // T59.5: twelve marks within a second are one line with a count; a mark later is a new line
  await page.click('#clear-btn');
  await page.evaluate(() => window.__cw.transcript.beginSession());
  await say(page, 3, 1, 'QQ', '13:00:01');
  for (let i = 0; i < 12; i++) await mark(page, 50 + i * 0.1);
  await mark(page, 60);
  got = await lines(page);
  const marks = got.filter((l) => l.startsWith('MARK'));
  check('T59.5: 12 marks within 2 s are one line with the count, a later mark is another line', marks.length === 2 && marks[0].endsWith('×12') && marks[1] === 'MARK 12:00:00', JSON.stringify(marks));
  await page.evaluate(() => window.__cw.transcript.addMark({ t: 60.5, clock: '12:00:00', text: 'MARK typed', mergeable: false }));
  check('T59.5: a mark with typed text is a line of its own', (await lines(page)).filter((l) => l.startsWith('MARK')).length === 3);
  await page.evaluate(() => { const m = window.__cw.transcript.marks; m.pop().el.remove(); });
  check('T59.5: the screen has two mark lines', (await page.$$('#decoded-text .mark-line')).length === 2);

  // T59.5: the buttons are off without text, with the reason as the tooltip
  await page.click('#clear-btn');
  const off = await page.evaluate(() => ['copy-btn', 'download-btn'].map((id) => { const b = document.getElementById(id); return [b.disabled, b.title, b.getAttribute('aria-description')]; }));
  check('T59.5: Copy all and Download .txt are off without text and say why', off.every(([d, title, desc]) => d && title.length > 0 && title === desc), JSON.stringify(off));
  await page.click('#undo-clear-btn');
  const on = await page.evaluate(() => ['copy-btn', 'download-btn'].map((id) => document.getElementById(id).disabled));
  check('T59.5: they are on again after Undo', on.every((d) => !d), JSON.stringify(on));

  // T59.3: the page asks before it is left while there is text or a decoder runs
  check('T59.3: with text on the screen leaving the page would lose something', await page.evaluate(() => window.__cwTest.unloadWouldLose()));
  await page.click('#clear-btn');
  check('T59.3: with no text and no decoder it would not', !(await page.evaluate(() => window.__cwTest.unloadWouldLose())));
  await page.close();

  // T59.5: the .txt is named by the UTC time like the journal (the local getters are shifted by 5 h in this page)
  const shifted = await t.open({ width: 1200, height: 700, init: () => { Date.prototype.getHours = function () { return (this.getUTCHours() + 5) % 24; }; } });
  await say(shifted, 3, 1, 'AAA', '10:00:01');
  const [dl] = await Promise.all([shifted.waitForEvent('download', { timeout: 10000 }), shifted.click('#download-btn')]);
  const name = dl.suggestedFilename();
  const now = new Date();
  const p = (n) => String(n).padStart(2, '0');
  const expect = `cw-decoded-${now.getUTCFullYear()}${p(now.getUTCMonth() + 1)}${p(now.getUTCDate())}-${p(now.getUTCHours())}${p(now.getUTCMinutes())}`;
  check('T59.5: the .txt is named by the UTC time', name.startsWith(expect) || name.startsWith(`cw-decoded-${now.getUTCFullYear()}${p(now.getUTCMonth() + 1)}${p(now.getUTCDate())}-${p((now.getUTCHours() + (now.getUTCMinutes() === 0 ? 23 : 0)) % 24)}`), `${name} vs ${expect}`);
  await shifted.close();

  // T59.4: the mark button on a phone: 44 px, off while no decoder runs, a tap marks, a long press opens the window
  const phone = await t.open({ width: 390, height: 844, touch: true });
  const box = await phone.evaluate(() => { const b = document.getElementById('mark-btn').getBoundingClientRect(); return [Math.round(b.width), Math.round(b.height), document.getElementById('mark-btn').disabled]; });
  check('T59.4: the button is 44 x 44 px or more on a phone and off while the decoder does not run', box[0] >= 44 && box[1] >= 44 && box[2] === true, JSON.stringify(box));
  await phone.keyboard.press('Control+Shift+Enter');
  await phone.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  await phone.waitForFunction(() => !document.getElementById('mark-btn').disabled);
  await phone.click('#mark-btn');
  check('T59.4: a tap marks the last 15 s (as Ctrl+B)', (await phone.$$('#decoded-text .mark-line')).length === 1 && (await phone.evaluate(() => document.getElementById('mark-dialog').hidden)));
  const b = await phone.locator('#mark-btn').boundingBox();
  await phone.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
  await phone.mouse.down();
  await phone.waitForTimeout(700);
  await phone.mouse.up();
  check('T59.4: a long press opens the window of Ctrl+Shift+B and does not mark again', !(await phone.evaluate(() => document.getElementById('mark-dialog').hidden)) && (await phone.$$('#decoded-text .mark-line')).length === 1);
  await phone.keyboard.press('Escape');
  // review: Enter on the button after a long press is a mark (a release that the window covered must not swallow it), and the menu of a press
  // while the window is open does not open it again (which would drop the typed text)
  const markCount = () => phone.evaluate(() => [...document.querySelectorAll('#decoded-text .mark-line')].reduce((n, el) => n + Number(/×(\d+)$/u.exec(el.textContent)?.[1] ?? 1), 0));
  await phone.evaluate(() => document.getElementById('mark-btn').dispatchEvent(new PointerEvent('pointerdown', { button: 0, bubbles: true })));
  await phone.waitForTimeout(700);
  await phone.evaluate(() => document.getElementById('mark-btn').dispatchEvent(new PointerEvent('pointercancel', { bubbles: true })));
  check('review: a long press without a release on the button opens the window', !(await phone.evaluate(() => document.getElementById('mark-dialog').hidden)));
  await phone.keyboard.press('Escape');
  await phone.focus('#mark-btn');
  await phone.keyboard.press('Enter');
  check('review: Enter on the button after that long press marks', (await markCount()) === 2 && (await phone.evaluate(() => document.getElementById('mark-dialog').hidden)), String(await markCount()));
  await phone.evaluate(() => document.getElementById('mark-btn').dispatchEvent(new PointerEvent('pointerdown', { button: 0, bubbles: true })));
  await phone.waitForTimeout(700);
  await phone.fill('#mark-input', 'TEST');
  await phone.evaluate(() => document.getElementById('mark-btn').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })));
  check('review: the menu of the same press keeps the open window and its text', (await phone.inputValue('#mark-input')) === 'TEST');
  await phone.evaluate(() => document.getElementById('mark-btn').dispatchEvent(new PointerEvent('pointercancel', { bubbles: true })));
  await phone.keyboard.press('Escape');
  check('T59.3: with a running decoder leaving the page would lose something', await phone.evaluate(() => window.__cwTest.unloadWouldLose()));
  await phone.keyboard.press('Control+Shift+Enter');
  await phone.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  check('no page errors on the phone', phone.errors.length === 0, phone.errors.join(' | '));
  await phone.close();

  // T59.4: the label and the tooltip in 16 languages, the target of 44 px on 360 px
  const bad = [];
  await t.each(LANGS, async (lang) => {
    const pg = await t.open({ width: 360, height: 740, lang, touch: true });
    const r = await pg.evaluate(() => { const b = document.getElementById('mark-btn'); const r = b.getBoundingClientRect(); return { text: b.textContent.trim(), title: b.title, w: r.width, h: r.height, scrollX: document.documentElement.scrollWidth > innerWidth }; });
    if (!r.text || r.text.startsWith('mark_') || r.title.length < 20 || r.w < 43.5 || r.h < 43.5 || r.scrollX) bad.push(`${lang}: ${JSON.stringify(r)}`);
    await pg.close();
  });
  check('T59.4: the label, the tooltip and the 44 px target in 16 languages (no sideways scrolling)', bad.length === 0, bad.join(' | '));

  // T59.5: the Learn area shows a mark in the rows it covers
  const learn = await t.open({ width: 1200, height: 800 });
  await learn.click('[data-ws="learn"]');
  const rowsOf = (rows) => ({ type: 'learn', json: JSON.stringify({ channel: 1, rows: rows.map((t0) => ({ t_start: t0, raw: [{ text: 'CQ', confidence: 0.9, revealed: true, alt: null }] })) }) });
  await learn.evaluate((m) => window.__cwTest.workerMessage(m), rowsOf([10, 40, 80]));
  await learn.evaluate(() => { window.__cw.transcript.addMark({ t: 45, clock: '12:00:00', text: 'M' }); window.__cw.learnView.render(); });
  const markedRows = await learn.$$eval('.learn-row', (els) => els.map((e) => !!e.querySelector('.learn-mark')));
  check('T59.5: a mark shows in the rows of the Learn area that it covers', markedRows.join() === 'true,true,false', markedRows.join());
  // the line says what the mark is in words (the page showed the raw key "mark_margin_tip", which was in the program's table only)
  const markText = await learn.$eval('.learn-row .learn-mark', (e) => e.textContent);
  check('T59.5: the mark line under a row says it was decoded wrongly', /decoded wrongly|źle zdekodowane/.test(markText) && !markText.includes('_'), markText);
  await learn.close();
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
