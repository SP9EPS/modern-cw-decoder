// M49 T49.12: the quiz after an exchange in the Learn area: off by default, a question about the callsign (3-4 answers), the keys 1-4 and Esc, the verdict
// in words, nothing while the sound is not live, and a real question from the contest scene. usage: node tools/web/test-quiz.mjs
import { start } from './harness.mjs';

const t = await start('quiz', { fakeAudio: true });
const { check } = t;

try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the quiz is off by default', !(await page.isChecked('#learn-quiz-on')));
  check('no question is on the screen', !(await page.isVisible('#learn-quiz')));

  // keys: the page keeps its own app.worker; a stub records what the keys send
  // what the page sends at its start is not of the keys: the answer to the last of it, the catalogue, is waited for
  await page.waitForFunction(() => window.__cw.catalogue.length > 0, null, { timeout: 15000 });
  await page.evaluate(() => {
    window.__posted = [];
    window.__cw.worker = { postMessage: (m) => window.__posted.push(m) };
  });
  const press = (key, opts = {}) =>
    page.evaluate(([k, o]) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    }, [key, opts]);
  const posted = () => page.evaluate(() => window.__posted.splice(0));
  const question = { options: ['DL1ABC', 'DL1ABD', 'OL1ABC', 'DL2ABC'], answer: null, correct: null };
  const send = (q) => page.evaluate((j) => window.__cwTest.workerMessage({ type: 'quiz', json: j }), JSON.stringify(q));

  check('1 passes without a question', (await press('1')) === false);
  await send(question);
  check('the question is shown with four answers', (await page.isVisible('#learn-quiz')) && (await page.$$('#learn-quiz .learn-quiz-opt')).length === 4);
  const labels = await page.$$eval('#learn-quiz .learn-quiz-opt', (els) => els.map((e) => e.textContent.replace(/\s+/g, ' ').trim()));
  check('each answer has its number and its callsign', labels.join('|') === '1 DL1ABC|2 DL1ABD|3 OL1ABC|4 DL2ABC', labels.join('|'));
  check('the title asks for the callsign', (await page.textContent('#learn-quiz-title')).length > 10);
  check('there is no verdict before the answer', (await page.textContent('#learn-quiz-result')) === '');

  check('the key 3 is taken', (await press('3')) === true);
  check('and asks the session for answer 3 (index 2)', JSON.stringify(await posted()) === JSON.stringify([{ type: 'quizanswer', i: 2 }]));
  check('the key 5 is not an answer', (await press('5')) === false && (await posted()).length === 0);
  await page.click('#learn-quiz .learn-quiz-opt[data-index="1"]');
  check('a click asks for the answer too', JSON.stringify(await posted()) === JSON.stringify([{ type: 'quizanswer', i: 1 }]));

  // a wrong answer: the verdict is in words and names the right callsign; the right answer is marked
  await send({ ...question, answer: 1, correct: 0 });
  const wrong = await page.textContent('#learn-quiz-result');
  check('a wrong answer says so and names the callsign', wrong.includes('DL1ABC') && wrong.length > 10, wrong);
  check('and names the callsign that was chosen (T56.3)', wrong.includes('DL1ABD'), wrong);
  check('the wrong choice is marked too', await page.$eval('#learn-quiz .learn-quiz-opt[data-index="1"]', (e) => e.classList.contains('chosen') && e.getAttribute('aria-pressed') === 'true'));
  check('the answers are closed after the answer', await page.$$eval('#learn-quiz .learn-quiz-opt', (els) => els.every((e) => e.disabled)));
  check('the right answer is marked (not by colour alone)', await page.$eval('#learn-quiz .learn-quiz-opt[data-index="0"]', (e) => e.classList.contains('right') && e.getAttribute('aria-pressed') === 'true'));
  check('after the answer the keys 1-4 pass', (await press('2')) === false);
  await send({ ...question, answer: 0, correct: 0 });
  check('a right answer says so', (await page.textContent('#learn-quiz-result')).length > 0 && !(await page.textContent('#learn-quiz-result')).includes('DL1ABC'));

  // Esc closes, the button too; a replay, a pause or a loop hides the question without closing it
  await send(question);
  check('Esc is taken while a question is open', (await press('Escape')) === true);
  check('and closes it in the session', JSON.stringify(await posted()) === JSON.stringify([{ type: 'quizdismiss' }]));
  await page.click('#learn-quiz-close');
  check('the close button does the same', JSON.stringify(await posted()) === JSON.stringify([{ type: 'quizdismiss' }]));
  await page.evaluate(() => window.__cw.quizView.setSuspended(true));
  check('the question waits while the sound is not live', !(await page.isVisible('#learn-quiz')) && (await press('1')) === false);
  await page.evaluate(() => window.__cw.quizView.setSuspended(false));
  check('and comes back with the live sound', await page.isVisible('#learn-quiz'));
  await send(null);
  check('null takes the question away', !(await page.isVisible('#learn-quiz')));

  // in another area the question is not drawn and the keys pass
  await send(question);
  await page.click('#ws-ragchew-btn');
  check('in another area: no panel and 1 passes', !(await page.isVisible('#learn-quiz')) && (await press('1')) === false);
  await page.click('#ws-learn-btn');
  await send(null);

  // the switch is kept and goes to the session
  await page.click('#learn-quiz-on');
  check('the switch is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_quiz'))) === '1');

  // a real question: the contest scene with no mask (everything revealed) asks about a finished exchange of the scene
  await page.click('#learn-mask');
  await page.evaluate(() => {
    window.__cw.worker = null;
  });
  await page.reload();
  await page.click('#ws-learn-btn');
  check('the switch survives a reload', await page.isChecked('#learn-quiz-on'));
  check('the mask is off', !(await page.isChecked('#learn-mask')));
  await page.feed('contest');
  const q = await page.evaluate(() => window.__cw.lastQuiz);
  check('the contest scene gave a question', !!q && q.options.length >= 3 && q.options.length <= 4, JSON.stringify(q));
  check('the answers are all different callsigns', !!q && new Set(q.options).size === q.options.length && q.options.every((o) => /^[A-Z0-9/]{3,14}$/.test(o)), JSON.stringify(q));
  check('no question is left on the screen after the session ended', !(await page.isVisible('#learn-quiz')));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
