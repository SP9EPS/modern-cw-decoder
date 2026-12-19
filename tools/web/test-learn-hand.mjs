// M49 T49.17: the class of the hand of the operator under the rows of the Learn area: the line for each class, the switch, and the line is gone
// when the session sends `null`. usage: node tools/web/test-learn-hand.mjs
import { start } from './harness.mjs';

const t = await start('learn-hand', { fakeAudio: true });
const { check } = t;
const { handText } = await import('../../web/hand.js');

const echo = (key, ...a) => `${key}|${a.join(',')}`;
check('an even key names its class and the variation of the dots', handText({ class: 'even', dot_cv: 0.0412, dots: 30 }, echo) === 'learn_hand_even_line|4');
check('a manual key names its class', handText({ class: 'manual', dot_cv: 0.1849, dots: 30 }, echo) === 'learn_hand_manual_line|18');

try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the switch is on by default', await page.isChecked('#learn-hand-on'));
  check('there is no line before the data', await page.isHidden('#learn-hand'));
  await page.evaluate(() => window.__cwTest.start());
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  // the session of the fake microphone may send its own `null`: ours is given again and again
  await page.evaluate(() => {
    const send = () => window.__cwTest.workerMessage({ type: 'hand', json: JSON.stringify({ channel: 0, class: 'manual', dot_cv: 0.15, dots: 40 }) });
    send();
    window.__handTimer = setInterval(send, 50);
  });
  await page.waitForSelector('#learn-hand:not([hidden])');
  const line = await page.textContent('#learn-hand');
  check('the line says the class and the number in words', /15/.test(line) && line.length > 10, line);
  check('the line is a status for a screen reader', (await page.getAttribute('#learn-hand', 'role')) === 'status');
  await page.evaluate(() => {
    clearInterval(window.__handTimer);
    window.__cwTest.workerMessage({ type: 'hand', json: JSON.stringify({ channel: 0, class: 'even', dot_cv: 0.03, dots: 40 }) });
  });
  const even = await page.textContent('#learn-hand');
  check('an even key gets another line', even !== line && /3/.test(even), even);
  // the switch is stored; `null` takes the line away
  await page.click('#learn-hand-on');
  check('the switch is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_hand'))) === '0');
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'hand', json: 'null' }));
  check('null takes the line away', await page.isHidden('#learn-hand'));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
