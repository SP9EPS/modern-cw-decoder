// T67.50 b4: on a phone a report and its number stand on one line of the text wherever the line ends, and the copy, the file and a text selected by hand
// are the text as it is. usage: node tools/web/test-report-pairs.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { reportSpaces } from '../../web/lines.js';

const t = await start('report-pairs');
const { check } = t;
try {
  const told = (text, kinds = {}) => reportSpaces(text.split(' ').flatMap((w, i) => [...(i ? [[' ', undefined]] : []), ...[...w].map((c) => [c, kinds[w] ?? (/^[5E]NN$|^599$/.test(w) ? 'report' : undefined)])])).join();
  check('the space after a report, before a number, a cut one and one that is still being sent',
    told('TU 5NN 014 TU') === '6' && told('5NN TT7') === '3' && told('599 1') === '3' && told('5NN TT', { TT: 'number' }) === '3' && told('5NN 5NN 14') === '7');
  check('... no other one', ['5NN TU', '5NN SP9ABC', 'ABC 014', '5NN', '014 5NN', '5NN 599', '5NN T'].every((x) => told(x) === ''));

  await t.each([[390, 844], [360, 640], [1200, 700]], async ([width, height], check) => {
    const page = await t.open({ width, height, lang: 'en', touch: width < 600, storage: { ws: 'ragchew' } });
    const r = await page.evaluate(() => {
      const texts = [];
      let now = 1;
      for (let n = 1; n <= 24; n++) texts.push(`${'E'.repeat(n)} 5NN ${n % 2 ? '014' : 'TT7'} TU`);
      for (const text of texts) {
        now += 5;
        window.__cwTest.inject([{ type: 'paragraph', channel: 0, t_start: now, clock: '12:00:00' }]);
        for (const word of text.split(' ')) {
          const from = now;
          for (const ch of word) window.__cwTest.inject([{ type: 'char', channel: 0, time_s: (now += 0.1), text: ch, conf: 0.95, alt: null, alt_prob: 0 }]);
          const end = now;
          window.__cwTest.inject([{ type: 'char', channel: 0, time_s: (now += 0.1), text: ' ', conf: 0.95, alt: null, alt_prob: 0 }]);
          const kind = word === '5NN' ? 'report' : /\d/.test(word) ? 'number' : 'plain';
          window.__cwTest.inject([{ type: 'words', words: [{ channel: 0, t_start: from + 0.05, t_end: end, text: word, kind }] }]);
        }
      }
      const rows = [...document.querySelectorAll('#decoded-text .row .txt')];
      const top = (e) => Math.round(e.getBoundingClientRect().top);
      let [apart, tight, two] = [0, 0, 0];
      rows.forEach((row, i) => {
        const letters = [...row.children].filter((e) => e.textContent !== '');
        const at = texts[i].indexOf('5NN');
        if (top(letters[at]) !== top(letters[at + 6])) apart++;
        if (top(letters[0]) !== top(letters.at(-2))) two++;
        if (row.scrollWidth > row.clientWidth + 1) tight++;
      });
      const range = document.createRange();
      range.selectNodeContents(rows[4]);
      getSelection().removeAllRanges();
      getSelection().addRange(range);
      return { rows: rows.length, apart, two, tight, copy: window.__cwTest.text(), want: texts.join('\n'), hand: getSelection().toString().trim(), fifth: texts[4] };
    });
    const flat = (s) => s.split('\n').map((l) => l.trim()).filter(Boolean).join('\n');
    if (width < 600) check(`${width} px: a report and its number on one line, wherever it ends`, r.rows === 24 && r.two >= 5 && r.apart === 0 && r.tight === 0, JSON.stringify([r.rows, r.two, r.apart, r.tight]));
    check(`${width} px: the copy and a selection by hand have the text alone`, flat(r.copy) === r.want && r.hand === r.fifth, JSON.stringify([r.copy.slice(0, 80), r.hand]));
    await page.close();
  });
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
