// T67.38r: a callsign sent at 8 WPM stands in one row of the text with its sender (finding 3 of docs/results/ux-v005-2026-12-27.md); another station
// after a pause still gets a row of its own, also after Clear and Undo and in a file played again.
// usage: node tools/web/test-slow-rows.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';
import { setMode } from './ui.mjs';

const CALL = 'CQ CQ DE SP9ABC SP9ABC K';
const ANSWER = 'SP9ABC DE DL1XYZ K';

const t = await start('slow-rows');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  await setMode(page, 'fixed');
  // both overs at 8 WPM with the spaces a hand makes (letters 3.6 dots, words 6.5), 4 s apart, in noise that is there all the time
  const feed = (texts) =>
    page.evaluate(async (texts) => {
      const MORSE = { A: '.-', B: '-...', C: '-.-.', D: '-..', E: '.', K: '-.-', L: '.-..', P: '.--.', Q: '--.-', S: '...', X: '-..-', Y: '-.--', Z: '--..', 1: '.----', 9: '----.' };
      const rate = 8000;
      const dot = 1.2 / 8;
      const keyed = [];
      const run = (secs, on) => {
        for (let i = 0, n = Math.round(secs * rate); i < n; i++) keyed.push(on);
      };
      run(2, 0);
      for (const text of texts) {
        for (const word of text.split(' ')) {
          for (const ch of word) {
            for (const sym of MORSE[ch]) {
              run(sym === '.' ? dot : 3 * dot, 1);
              run(dot, 0);
            }
            run(2.6 * dot, 0);
          }
          run(2.9 * dot, 0);
        }
        run(4 - 6.5 * dot, 0);
      }
      const audio = new Float32Array(keyed.length);
      let seed = 6738;
      const noise = () => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        return seed / 2 ** 32 - 0.5;
      };
      for (let i = 0, y = 0; i < audio.length; i++) {
        y += (keyed[i] - y) * 0.03;
        audio[i] = 0.3 * y * Math.sin((2 * Math.PI * 600 * i) / rate) + 0.05 * noise();
      }
      return window.__cwTest.feedPcm(audio, rate, { config: { mode: 'fixed', freq_hz: 600 } });
    }, texts);
  const rows = () => page.$$eval('#decoded-text .row', (els) => els.map((e) => ({ sender: e.querySelector('.sender').textContent.trim(), text: e.querySelector('.txt').textContent.trim() })));
  const both = (r) => r.length === 2 && r[0].text === CALL && r[1].text === ANSWER;
  await feed([CALL, ANSWER]);
  let got = await rows();
  check('two stations at 8 WPM are two rows, no callsign is cut', both(got), JSON.stringify(got));
  check('each row has its sender', got.length === 2 && got[0].sender === 'SP9ABC' && got[1].sender === 'DL1XYZ', JSON.stringify(got));
  const lines = (await page.evaluate(() => window.__cwTest.text())).split('\n');
  check('the copied text has the same two lines', lines.length === 2, JSON.stringify(lines));

  // Clear and Undo give the same rows back
  await page.click('#clear-btn');
  check('Clear takes the rows away', (await rows()).length === 0);
  await page.click('#undo-clear-btn');
  got = await rows();
  check('Undo gives the same rows back', both(got), JSON.stringify(got));

  // the same sound again from a clear text: the same rows
  await page.click('#clear-btn');
  await feed([CALL, ANSWER]);
  got = await rows();
  check('the same sound played again gives the same rows', both(got), JSON.stringify(got));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
