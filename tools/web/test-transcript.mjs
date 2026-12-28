// T18.2: paragraphs with a UTC time, following the end of the text only at the bottom, the
// "new" button, text size. usage: node tools/web/test-transcript.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode, withSettings, openSettings, closeSettings, showNotes } from './ui.mjs';

const t = await start('transcript');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  await setMode(page, 'fixed');
  await showNotes(page); // the QSO notes card (off by default) narrows the text: the sizes below were made with it

  // two transmissions with a pause over 3 s: two paragraphs, each with a UTC time.
  // The pause carries the clip's own noise (its first 0.25 s, before the keying starts), as a
  // receiver would deliver it; `zeros` leaves digital silence instead (checked separately below).
  const feedTwo = (gapS, zeros = false) =>
    page.evaluate(
      async ({ gap, zeros }) => {
        const clip = new Float32Array(await (await fetch('/clip/cq.f32')).arrayBuffer());
        const gapN = Math.round(gap * 48000);
        const two = new Float32Array(clip.length * 2 + gapN);
        two.set(clip, 0);
        if (!zeros) {
          const noise = clip.subarray(0, 12000);
          for (let i = 0; i < gapN; i++) two[clip.length + i] = noise[i % noise.length];
        }
        two.set(clip, clip.length + gapN);
        return window.__cwTest.feedPcm(two, 48000, { config: { mode: 'fixed', freq_hz: 600 } });
      },
      { gap: gapS, zeros },
    );
  await feedTwo(5);
  const rows = await page.$$eval('#decoded-text .row', (els) => els.map((e) => ({ time: e.querySelector('.time').textContent, text: e.querySelector('.txt').textContent.trim() })));
  check('a pause of 5 s gives two paragraphs', rows.length === 2, JSON.stringify(rows));
  check('each paragraph has the text of its transmission', rows.every((r) => r.text.includes('SP9ABC')), JSON.stringify(rows));
  check('the time is UTC HH:MM:SS', rows.every((r) => /^\d\d:\d\d:\d\d$/.test(r.time)), rows.map((r) => r.time).join(' '));
  const utcNow = await page.evaluate(() => new Date().toISOString().slice(11, 19));
  const secs = (s) => s.split(':').reduce((a, v) => a * 60 + Number(v), 0);
  check('the stamps come from the page clock (UTC, within a minute of now)', rows.every((r) => Math.abs(secs(utcNow) - secs(r.time)) < 60), `${utcNow} vs ${rows[0].time}`);
  check('the second stamp is later by about the length of clip and pause', secs(rows[1].time) - secs(rows[0].time) >= 17, `${rows[0].time} -> ${rows[1].time}`);
  // U5: the CR and LF of RTTY are spaces at the end of a line: the copy and the .txt have no spaces at the end of a line
  await page.evaluate(() => {
    const ch = (time, text) => ({ type: 'char', channel: 7, time_s: time, text, conf: 0.99, alt: null, alt_prob: 0 });
    window.__cwTest.inject([{ type: 'paragraph', channel: 7, t_start: 100, clock: '12:00:00' }, ch(100.0, 'K'), ch(100.1, ' '), ch(100.2, ' '),
      { type: 'paragraph', channel: 7, t_start: 101, clock: '12:00:01' }, ch(101.0, 'T'), ch(101.1, 'U'), ch(101.2, ' '), ch(101.3, ' ')]);
  });
  const lines = (await page.evaluate(() => window.__cw.transcript.plainText({ clock: false }))).split('\n');
  check('U5: no line of the copy or the .txt ends with a space', lines.length >= 2 && lines.every((l) => l === l.trimEnd()) && lines.includes('K') && lines.includes('TU'), JSON.stringify(lines));
  // T67.41, the scene of the simulator with the seed 1062 (as `a_transmission_that_is_over_ends_its_word_on_the_screen` of the program): a station ends
  // without a space, the next one begins 2.4 s later, and the final text has two words there
  const joined = await page.evaluate(() => {
    const type = (text, times, channel) => [...text].map((c, i) => ({ type: 'char', channel, time_s: times[i], text: c, conf: 0.99, alt: null, alt_prob: 0 }));
    const revision = (channel, t_start, t_end, raw, ctx) => ({ type: 'revision', channel, t_start, t_end, raw, ctx, alternatives: [], second: true });
    const over = (channel, t) => ({ type: 'wordend', channel, t });
    const shown = (channel) => window.__cw.transcript.rows.filter((r) => r.channel === channel).map((r) => r.text);
    const out = [];
    for (const late of [false, true]) {
      const c = late ? 9 : 8;
      const next = type('K2', [24.951, 25.479], c);
      window.__cwTest.inject([{ type: 'paragraph', channel: c, t_start: 21.143, clock: '12:00:00' }, ...type('J3WO', [21.143, 21.783, 22.119, 22.551], c), ...(late ? [] : next)]);
      window.__cwTest.inject([revision(c, 20.935, 24.055, 'J3WO', 'JE3A'), over(c, 24.055), ...(late ? next : []), ...type('5', [25.911], c)]);
      window.__cwTest.inject([revision(c, 24.951, 27.415, 'K25', '5NN 25'), ...type('7 ', [27.8, 28.0], c), over(c, 28.5), ...type('TU', [29.863, 30.1], c)]);
      out.push(shown(c));
    }
    return { out, copy: window.__cw.transcript.plainText({ clock: false }).split('\n') };
  });
  check('T67.41: a transmission that is over ends its word on the page and in the copy, a space that is there is not doubled', joined.out.every((r) => r.length === 1 && r[0] === 'JE3A 5NN 257 TU') && joined.copy.filter((l) => l === 'JE3A 5NN 257 TU').length === 2, JSON.stringify(joined));
  await page.click('#clear-btn');
  await feedTwo(5);
  const copied = await page.evaluate(() => window.__cw.transcript.plainText());
  check('the copied text has a time and the text, a paragraph per line', copied.split('\n').length === 2 && /^\d\d:\d\d:\d\d 600 Hz {2}.*SP9ABC/.test(copied), JSON.stringify(copied));
  // digital silence in the pause: the comfort noise (SPEC 8.7) switches on there and may move the
  // frequency estimate by about 1 Hz. Without it the
  // second transmission lost its first characters ("Q DE ..." instead of "CQ CQ DE ...")
  await page.click('#clear-btn');
  await feedTwo(5, true);
  const zrows = await page.$$eval('#decoded-text .row', (els) => els.map((e) => e.querySelector('.txt').textContent.trim()));
  check('digital silence in the pause: two paragraphs, each with the whole text', zrows.length === 2 && zrows.every((r) => r === 'CQ CQ DE SP9ABC SP9ABC K'), JSON.stringify(zrows));
  const zcopied = await page.evaluate(() => window.__cw.transcript.plainText());
  const zhz = zcopied.split('\n').map((l) => Number(/^\d\d:\d\d:\d\d (\d+) Hz/.exec(l)?.[1]));
  check('digital silence in the pause: the frequency stays within 2 Hz of 600', zhz.length === 2 && zhz.every((h) => Math.abs(h - 600) <= 2), JSON.stringify(zcopied));
  await page.click('#clear-btn');
  await feedTwo(-2.2); // the clips carry about 3.7 s of silence between the letters: 1.5 s remain
  check('a pause of 1.5 s keeps one paragraph', (await page.$$('#decoded-text .row')).length === 1);

  // scrolling: the view follows only at the bottom
  await page.click('#clear-btn');
  await page.evaluate(() => {
    document.getElementById('decoded-text').style.maxHeight = '70px';
    document.getElementById('decoded-text').style.minHeight = '0';
  });
  const feedScene = () => page.feed('ragchew', { config: { mode: 'fixed', freq_hz: 600 } });
  await feedScene();
  const atEnd = await page.evaluate(() => {
    const c = document.getElementById('decoded-text');
    return { overflow: c.scrollHeight > c.clientHeight + 40, bottom: c.scrollHeight - c.scrollTop - c.clientHeight < 40 };
  });
  check('the text overflows and the view follows the end', atEnd.overflow && atEnd.bottom, JSON.stringify(atEnd));
  check('no "new" button at the bottom', await page.isHidden('#new-btn'));
  await page.evaluate(() => (document.getElementById('decoded-text').scrollTop = 0));
  await page.waitForTimeout(100);
  const before = await page.evaluate(() => document.querySelectorAll('#decoded-text .row').length);
  await feedScene();
  const after = await page.evaluate(() => ({ top: document.getElementById('decoded-text').scrollTop, rows: document.querySelectorAll('#decoded-text .row').length }));
  check('scrolled up: new text does not move the view', after.top === 0 && after.rows > before, JSON.stringify({ before, ...after }));
  const label = await page.textContent('#new-btn');
  const n = Number(/\d+/.exec(label)?.[0]);
  check('the "new" button counts the new paragraphs', (await page.isVisible('#new-btn')) && n === after.rows - before, `${label} (rows added ${after.rows - before})`);
  await page.keyboard.press('End');
  await page.waitForTimeout(100);
  const back = await page.evaluate(() => {
    const c = document.getElementById('decoded-text');
    return c.scrollHeight - c.scrollTop - c.clientHeight < 40;
  });
  check('End returns to the bottom and hides the button', back && (await page.isHidden('#new-btn')));
  await page.evaluate(() => (document.getElementById('decoded-text').scrollTop = 0));
  await page.waitForTimeout(100);
  await feedScene();
  await page.click('#new-btn');
  check(
    'the button returns to the bottom',
    await page.evaluate(() => {
      const c = document.getElementById('decoded-text');
      return c.scrollHeight - c.scrollTop - c.clientHeight < 40;
    }),
  );

  // text size: Ctrl +/-/0, limits 12..48; Ragchew starts at 24 (T39.51: per work area)
  const size = () => page.evaluate(() => parseFloat(getComputedStyle(document.getElementById('decoded-text')).fontSize));
  check('default size 24 in Ragchew', (await size()) === 24, `${await size()}`);
  await page.keyboard.press('Control+=');
  check('Ctrl + enlarges', (await size()) === 26, `${await size()}`);
  await page.keyboard.press('Control+-');
  await page.keyboard.press('Control+-');
  check('Ctrl - reduces', (await size()) === 22, `${await size()}`);
  for (let i = 0; i < 20; i++) await page.keyboard.press('Control+-');
  check('the lower limit is 12', (await size()) === 12, `${await size()}`);
  for (let i = 0; i < 20; i++) await page.keyboard.press('Control+=');
  check('the upper limit is 48', (await size()) === 48, `${await size()}`);
  await page.keyboard.press('Control+0');
  check('Ctrl 0 restores the Ragchew 24', (await size()) === 24, `${await size()}`);
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close();

  // screenshot: the setup folded away so the work area fills the page
  const shot = await t.open({ width: 1200, height: 700 });
  await setMode(shot, 'fixed');
  await shot.feed('ragchew', { config: { mode: 'fixed', freq_hz: 600 } });
  await shot.waitForTimeout(300);
  await shot.shot('t182-paragraphs.png');
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
