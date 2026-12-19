// M49 T49.14: repeats in the Learn area: the line "this is the Nth time", the text held (dots) until Show all, the switch.
// usage: node tools/web/test-learn-repeats.mjs
import { start } from './harness.mjs';

const t = await start('learn-repeats', { fakeAudio: true });
const { check } = t;

const item = (text, revealed) => ({ text, confidence: 0.95, revealed });
const word = (text, revealed) => [...text].map((c) => item(c, revealed));

try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the switch is on by default', await page.isChecked('#learn-repeats-on'));
  const send = (rows) => page.evaluate((s) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify({ channel: 0, rows: s }) }), rows);
  await send([
    { t_start: 0, raw: word('CQ DE SP9ABC', true), terms: [], origins: [], repeat: null, held: false },
    { t_start: 10, raw: word('CQ DE SP9ABC', false), terms: [], origins: [], repeat: 2, held: true },
  ]);
  const lines = async () => page.$$eval('#learn-rows .learn-repeat', (els) => els.map((e) => e.textContent));
  const l1 = await lines();
  check('a held repeat says its count and that R reveals', l1.length === 1 && l1[0].includes('2') && /R/.test(l1[0]), JSON.stringify(l1));
  const txt = await page.textContent('#learn-rows');
  check('the held text is dots: the callsign is shown once only (the first over)', txt.split('SP9ABC').length === 2, txt);
  await send([
    { t_start: 0, raw: word('CQ DE SP9ABC', true), terms: [], origins: [], repeat: null, held: false },
    { t_start: 10, raw: word('CQ DE SP9ABC', true), terms: [], origins: [], repeat: 3, held: false },
  ]);
  const l2 = await lines();
  check('a released repeat keeps the count without the hint', l2.length === 1 && l2[0].includes('3') && !/R /.test(l2[0].slice(-3)), JSON.stringify(l2));
  await page.click('#learn-repeats-on');
  check('the switch is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_repeats'))) === '0');
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
