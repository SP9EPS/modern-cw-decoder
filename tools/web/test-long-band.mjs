// T67.35: two days in the mode with many signals. The page forgets the channels that closed first when the text of all of them gets long, and a letter
// costs the same however much text there is. usage: node tools/web/test-long-band.mjs (after tools/web/build.sh)
import fs from 'node:fs';
import path from 'node:path';
import { root, start } from './harness.mjs';

const t = await start('long-band');
const { check } = t;
try {
  const css = fs.readFileSync(path.join(root, 'web', 'style.css'), 'utf8').replace(/\/\*[^]*?\*\//g, '');
  const wide = css.match(/(?:^|[\s,{}])(?:body|html|:root)[^\s{},]*:has\([^{]*/g) ?? [];
  check('no style asks the whole page with :has (every letter would restyle all of the text)', wide.length === 0, wide.join(' | '));

  const page = await t.open({ width: 1200, height: 700 });
  await page.click('#mode-many-btn');
  const got = await page.evaluate(() => {
    const { inject } = window.__cwTest;
    const tr = window.__cw.transcript;
    const say = (channel, t0) => [
      { type: 'opened', channel, time_s: t0, freq_hz: 400 + channel },
      { type: 'paragraph', channel, t_start: t0, clock: '12:00:00' },
      ...[...`CQ CQ DE N${channel}`].map((text, i) => ({ type: 'char', channel, time_s: t0 + i * 0.1, text, conf: 0.99, alt: null, alt_prob: 0 })),
    ];
    const close = (channel, time_s) => ({ type: 'closed', channel, time_s });
    const state = () => ({ channels: [...new Set(tr.rows.map((r) => r.channel))], options: [...document.getElementById('channel-select').options].slice(1).map((o) => Number(o.value)), freq: tr.freq.size, inPage: tr.container.querySelectorAll('.row').length, text: window.__cwTest.text() });
    // channel 10 never closes; 11 to 20 close one after the other; 30 has no text
    inject(say(10, 0));
    for (let c = 11; c <= 20; c++) inject([...say(c, c * 10), close(c, c * 10 + 5)]);
    inject([{ type: 'opened', channel: 30, time_s: 210, freq_hz: 3000 }, close(30, 212)]);
    const first = state();
    tr.filterChannel(12); // (12 letters in each)
    tr.forgetClosed(50);
    tr.filterChannel(null);
    const chosen = state();
    tr.setNow(5000);
    tr.forgetClosed(40);
    const last = state();
    inject(say(21, 5001));
    return { first, chosen, last, after: state() };
  });
  const list = (x) => JSON.stringify(x);
  check('nothing is forgotten while the text is short', list(got.first.channels) === list([10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]) && got.first.options.length === 12, list(got.first));
  check('the channels that closed first go, not the open one and not the chosen one', list(got.chosen.channels) === list([10, 12, 19, 20]), list(got.chosen.channels));
  check('they leave the list of channels, the frequencies and the page too', list(got.chosen.options) === list([10, 12, 19, 20, 30]) && got.chosen.freq === 5 && got.chosen.inPage === 4, list(got.chosen));
  check('a closed channel without text goes after an hour', list(got.last.options) === list([10, 19, 20]), list(got.last.options));
  check('the text goes on', got.after.text.includes('N10') && got.after.text.includes('N20') && got.after.text.trim().endsWith('N21') && !got.after.text.includes('N11'), list(got.after.text));

  // more rows than the page shows (3000): forgetting a channel must not take away rows that can be seen
  const rows = await page.evaluate(() => {
    const { inject } = window.__cwTest;
    const tr = window.__cw.transcript;
    const row = (channel, t0) => [{ type: 'paragraph', channel, t_start: t0, clock: '12:00:00' }, { type: 'char', channel, time_s: t0, text: 'E', conf: 0.99, alt: null, alt_prob: 0 }];
    inject([{ type: 'opened', channel: 50, time_s: 6000, freq_hz: 700 }]);
    for (let i = 0; i < 3500; i++) inject(row(50, 6000 + i * 10));
    tr.scrollToEnd();
    const inPage = () => tr.container.querySelectorAll('.row').length;
    const before = inPage();
    const seen = [];
    for (let c = 100; c < 130; c++) {
      inject([{ type: 'opened', channel: c, time_s: 41000 + c, freq_hz: 900 }, ...row(c, 41000 + c), { type: 'closed', channel: c, time_s: 41000 + c }]);
      tr.forgetClosed(3500);
      inject(row(50, 41000 + c + 0.5));
      seen.push(inPage());
    }
    return { before, least: Math.min(...seen), most: Math.max(...seen), kept: tr.rows.length, lastShown: tr.rows.at(-1).el.isConnected };
  });
  check('forgetting channels leaves the rows that can be seen', rows.kept > 3500 && rows.before > 2700 && rows.least > 2700 && rows.most <= 3001 && rows.lastShown, list(rows));

  // the same after the history length cut a channel
  const cut = await page.evaluate(() => {
    const tr = window.__cw.transcript;
    const inPage = () => tr.container.querySelectorAll('.row').length;
    const seen = [];
    for (let i = 0; i < 20; i++) {
      tr.setHistory(tr.rows.filter((r) => r.channel === 50).length - 2);
      window.__cwTest.inject([{ type: 'paragraph', channel: 50, t_start: 42000 + i, clock: '12:00:00' }, { type: 'char', channel: 50, time_s: 42000 + i, text: 'E', conf: 0.99, alt: null, alt_prob: 0 }]);
      seen.push(inPage());
    }
    tr.setHistory(0);
    return { rows: tr.rows.length, least: Math.min(...seen) };
  });
  check('and so does the cut by the history length', cut.rows > 3000 && cut.least > 2700, list(cut));

  // text from before Stop and Start, and text that came back after its channel was forgotten
  const later = await page.evaluate(() => {
    const { inject } = window.__cwTest;
    const tr = window.__cw.transcript;
    tr.clear();
    tr.beginSession();
    const say = (channel, t0) => [{ type: 'opened', channel, time_s: t0, freq_hz: 700 }, { type: 'paragraph', channel, t_start: t0, clock: '12:00:00' }, ...[...'0123456789'].map((text, i) => ({ type: 'char', channel, time_s: t0 + i * 0.1, text, conf: 0.99, alt: null, alt_prob: 0 }))];
    const closed = (channel, time_s) => ({ type: 'closed', channel, time_s });
    const left = () => tr.rows.map((r) => r.channel);
    for (const c of [1, 2, 3]) inject(say(c, c));
    tr.beginSession();
    for (const c of [4, 5, 6]) inject([...say(c, c), closed(c, c + 1)]);
    inject(say(7, 9));
    tr.forgetClosed(50);
    const sessions = left();
    tr.setNow(9000);
    const taken = tr.clear();
    tr.forgetClosed();
    tr.restore(taken);
    const back = left();
    tr.forgetClosed(20);
    return { sessions, back, end: left() };
  });
  check('the oldest text of earlier sessions goes first', list(later.sessions) === list([3, 4, 5, 6, 7]), list(later));
  check('text that came back with Undo is forgotten in its turn', list(later.back) === list([3, 4, 5, 6, 7]) && list(later.end) === list([6, 7]), list(later));

  // a reader who scrolled up keeps the text until the view is at the bottom again, or until it is twice the limit
  const reader = await page.evaluate(() => {
    const { inject } = window.__cwTest;
    const tr = window.__cw.transcript;
    tr.clear();
    tr.beginSession();
    const say = (channel, t0) => [{ type: 'opened', channel, time_s: t0, freq_hz: 700 }, { type: 'paragraph', channel, t_start: t0, clock: '12:00:00' }, { type: 'char', channel, time_s: t0, text: 'E', conf: 0.99, alt: null, alt_prob: 0 }];
    for (let c = 1; c <= 100; c++) inject([...say(c, c), { type: 'closed', channel: c, time_s: c + 0.5 }]);
    const left = (max) => (tr.forgetClosed(max), tr.rows.length);
    tr.container.scrollTop = 0;
    const got = { up: !tr.atBottom(), waits: left(60), twice: left(45) };
    tr.scrollToEnd();
    got.bottom = left(45);
    // Clear and Undo twice while a channel is silent: when it writes again it is not a closed one
    inject(say(200, 200));
    tr.restore(tr.clear());
    tr.restore(tr.clear());
    tr.forgetClosed(1000);
    inject(say(200, 210).slice(1));
    got.open = !tr.closed.has(200);
    return got;
  });
  check('a reader who scrolled up keeps the text, up to twice the limit', reader.up && reader.waits === 100 && reader.twice === 90 && reader.bottom === 45, list(reader));
  check('a channel that writes again after Clear and Undo is open', reader.open, list(reader));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
