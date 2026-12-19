// M49 T49.13: "where from" in the Learn area: the line under a callsign (country, CQ zone, prefix + suffix), the switch and the hint of the country
// (which names the country and no letter). usage: node tools/web/test-learn-origin.mjs
import { start } from './harness.mjs';

const t = await start('learn-origin', { fakeAudio: true });
const { check } = t;
const { originText } = await import('../../web/learn.js');

// pure: the two lines
const tr = (key, ...args) => `${key}(${args.join(',')})`;
check('the line of a callsign has all five parts', originText({ call: 'SP9ABC', country: 'Poland', cq_zone: 15, prefix: 'SP9', suffix: 'ABC', hint: false }, tr) === 'learn_origin_line(SP9ABC,Poland,15,SP9,ABC)');
check('the hint line has the country only', originText({ call: '', country: 'Poland', cq_zone: 15, prefix: 'SP9', suffix: 'ABC', hint: true }, tr) === 'learn_origin_hint_line(Poland)');

const item = (text, revealed) => ({ text, confidence: 0.95, revealed });
const word = (text, revealed) => [...text].map((c) => item(c, revealed));

try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the line is on by default and the hint is off', (await page.isChecked('#learn-origin-on')) && !(await page.isChecked('#learn-origin-hint')));
  const send = (rows) => page.evaluate((s) => window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify({ channel: 0, rows: s }) }), rows);
  const origin = { from: 3, to: 9, call: 'SP9ABC', country: 'Poland', cq_zone: 15, prefix: 'SP9', suffix: 'ABC', hint: false };
  await send([{ t_start: 0, raw: [...word('DE ', true), ...word('SP9ABC', true)], terms: [], origins: [origin] }]);
  const lines = async () => page.$$eval('#learn-rows .learn-origin', (els) => els.map((e) => e.textContent));
  const l1 = await lines();
  check('a revealed callsign has its line', l1.length === 1 && l1[0].startsWith('SP9ABC: Poland') && l1[0].includes('15') && l1[0].includes('SP9') && l1[0].includes('ABC'), JSON.stringify(l1));
  // the hint: the country and no letter of the hidden callsign anywhere in the document
  await send([{ t_start: 0, raw: [...word('DE ', true), ...word('SP9ABC', false)], terms: [], origins: [{ ...origin, call: '', hint: true }] }]);
  const l2 = await lines();
  check('the hint names the country', l2.length === 1 && l2[0].includes('Poland'), JSON.stringify(l2));
  check('the hint has no letter of the callsign', !(await page.textContent('#learn-rows')).includes('SP9ABC') && !l2[0].includes('SP9'), l2[0]);
  // the switch and the hint switch are in the session's settings
  await page.click('#learn-origin-on');
  check('the switch is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_origin'))) === '0');
  check('the hint switch is off while the line is off', await page.isDisabled('#learn-origin-hint'));
  await page.click('#learn-origin-on');
  await page.click('#learn-origin-hint');
  check('the hint is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_origin_hint'))) === '1');
  await page.click('#learn-unit-blind');
  check('the hint is off in the blind mode', await page.isDisabled('#learn-origin-hint'));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
