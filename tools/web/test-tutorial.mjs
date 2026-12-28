// The first-run tutorial of the page (the program's T24.7, eight steps since the Learn step), shown once, "Pokaż samouczek ponownie"
// in About. usage: node tools/web/test-tutorial.mjs
import { start } from './harness.mjs';

const t = await start('tutorial', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700, tutorial: true });
  check('the first visit opens the tutorial at step 1', (await page.isVisible('#tutorial-dialog')) && (await page.textContent('#tut-title')) === 'Pierwsze uruchomienie: krok 1 z 8');
  check('step 1 has the callsign field and no Back', (await page.isVisible('#tut-call')) && (await page.isHidden('#tut-back')));
  // T39.14: the tutorial is a modal dialog: Tab goes round its own controls and never reaches the page behind it
  const inside = [];
  for (let i = 0; i < 24; i++) {
    await page.keyboard.press('Tab');
    inside.push(await page.evaluate(() => Boolean(document.activeElement && document.activeElement.closest('#tutorial-dialog'))));
  }
  check('T39.14: Tab stays inside the tutorial (24 presses, also through its last control)', inside.every(Boolean), JSON.stringify(inside));
  await page.evaluate(() => document.activeElement && document.activeElement.blur());
  await page.keyboard.press('Tab');
  check('T39.14: with the focus lost, Tab comes back into the tutorial', await page.evaluate(() => Boolean(document.activeElement && document.activeElement.closest('#tutorial-dialog'))));

  // an invalid callsign keeps the step
  await page.fill('#tut-call', 'SP9 XYZ');
  await page.click('#tut-next');
  await page.waitForSelector('#tut-call-error', { state: 'visible' });
  check('an invalid callsign keeps the step and says so', (await page.textContent('#tut-title')).includes('krok 1'));
  await page.fill('#tut-call', 'sp9xyz');
  await page.click('#tut-next');
  await page.waitForFunction(() => document.getElementById('tut-title').textContent.includes('krok 2'));
  check('a valid callsign goes through the same check as the bar (upper case, saved)', (await page.evaluate(() => window.__cw.myCall)) === 'SP9XYZ' && (await page.textContent('#bar-call')) === 'SP9XYZ' && (await page.evaluate(() => localStorage.getItem('cw.mycall'))) === 'SP9XYZ');

  // step 2: the level check starts the sound card and the meter listens
  check('step 2: the audio input and the check', (await page.isVisible('#tut-device')) && (await page.isVisible('#tut-check')) && (await page.isVisible('#tut-back')));
  await page.click('#tut-check');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  check('step 2: the check listens (the button says how to stop it)', (await page.textContent('#tut-check')) === 'Zakończ sprawdzanie');
  await page.waitForFunction(() => document.querySelectorAll('#tut-meter .on, #tut-meter .hot').length > 0, null, { timeout: 8000 });
  check('step 2: the meter lights up on the fake microphone', true);
  // the check has decoded something (the fake microphone beeps): the text goes with the check (T67.38a)
  await page.waitForFunction(() => !window.__cw.transcript.isEmpty(), null, { timeout: 20000 });
  await page.evaluate(() => window.__cw.sideCards.update({ ...window.__cw.sideCards.data, workspace: window.__cw.ws, calls: [{ id: 1, call: 'SP9ABC', count: 2, exact: true, partial: false, country: 'Poland', prefix: 'SP', alts: [], min_conf: 0.9, t_last: 1 }] })); // a station that called CQ
  await page.click('#tut-next');
  await page.waitForFunction(() => window.__cw.state === 'idle' && document.getElementById('tut-title').textContent.includes('krok 3'), null, { timeout: 15000 });
  check('T67.38a: the text of the level check is gone, without an "Undo"', await page.evaluate(() => window.__cw.transcript.isEmpty() && document.getElementById('decoded-text').textContent === '' && document.getElementById('clear-notice').hidden));
  check('T67.38a: and so are its callsigns', await page.evaluate(() => window.__cw.sideCards.data?.calls.length === 0 && !document.getElementById('calls-card').textContent.includes('SP9ABC')));
  check('going on ends the check', (await page.textContent('#tut-title')).includes('krok 3'));

  // step 3: the mode, the map
  await page.click('#tut-many');
  check('step 3: Wiele sets the many-signals mode as the bar does', (await page.getAttribute('#mode-many-btn', 'aria-pressed')) === 'true');
  await page.click('#tut-one');
  check('step 3: and Jeden sets it back', (await page.getAttribute('#mode-one-btn', 'aria-pressed')) === 'true');
  await page.click('#tut-next');
  check('step 4: the work areas (Ragchew, Contest, DX)', (await page.textContent('#tut-title')).includes('krok 4'));
  await page.click('#tut-next');
  check('step 5: the uncertain marks; the next step follows', (await page.textContent('#tut-title')).includes('krok 5') && (await page.textContent('#tut-next')) === 'Dalej');
  await page.click('#tut-next');
  check('step 6: the settings panel of the waterfall; the next step follows', (await page.textContent('#tut-title')).includes('krok 6') && (await page.textContent('#tut-next')) === 'Dalej' && (await page.isVisible('#tut-step-6')));
  check('T39.26: step 6 marks the Waterfall button of the waterfall', (await page.evaluate(() => document.getElementById('wf-panel-btn').classList.contains('tut-hl'))) === true);
  await page.click('#tut-next');
  // T39.53: step 7 says that RTTY is supported and how to switch it on, and marks the RTTY button
  check('T39.53: step 7 is RTTY and the next step follows', (await page.textContent('#tut-title')).includes('krok 7') && (await page.textContent('#tut-next')) === 'Dalej' && (await page.isVisible('#tut-step-7')) && (await page.textContent('#tut-step-7')).includes('Ctrl+Y'));
  check('T39.53: step 7 does not mark the Waterfall button', (await page.evaluate(() => document.getElementById('wf-panel-btn').classList.contains('tut-hl'))) === false);
  check('S-8: step 7 marks the RTTY button', (await page.evaluate(() => document.getElementById('mode-rtty-btn').classList.contains('tut-hl'))) === true);
  await page.click('#tut-next');
  // step 8 describes the Learn area; the last step says "Gotowe" and clears the mark
  check('T67.38a: the last step says how to begin', (await page.isVisible('#tut-begin')) && /naciśnij Start, a potem kliknij sygnał/.test(await page.textContent('#tut-begin')));
  await page.shot('tutorial-last.png');
  check('step 8 is the Learn area, the last step says "Gotowe"', (await page.textContent('#tut-title')).includes('krok 8') && (await page.textContent('#tut-next')) === 'Gotowe' && (await page.isVisible('#tut-step-8')) && (await page.textContent('#tut-step-8')).includes('Ctrl+4'));
  await page.click('#tut-next');
  check('the RTTY mark is gone after Gotowe', (await page.evaluate(() => document.getElementById('mode-rtty-btn').classList.contains('tut-hl'))) === false);
  check('Gotowe closes it and it does not come back', (await page.isHidden('#tutorial-dialog')) && (await page.evaluate(() => localStorage.getItem('cw.setup'))) === '1');
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('after a reload there is no tutorial', await page.isHidden('#tutorial-dialog'));

  // again from About, and Skip keeps what was entered
  await page.click('#settings-btn');
  await page.click('#tab-btn-about');
  await page.click('#tutorial-btn');
  check('"Pokaż samouczek ponownie" opens it again, Settings are closed', (await page.isVisible('#tutorial-dialog')) && !(await page.isVisible('#settings-dialog')));
  check('the callsign is in the field', (await page.inputValue('#tut-call')) === 'SP9XYZ');
  await page.click('#tut-skip');
  check('"Pomiń samouczek" closes it; the callsign stays', (await page.isHidden('#tutorial-dialog')) && (await page.evaluate(() => window.__cw.myCall)) === 'SP9XYZ');
  // S-8 regression: skipping the tutorial on step 7 must clear the mark of the RTTY button, as Gotowe does
  await page.click('#settings-btn');
  await page.click('#tab-btn-about');
  await page.click('#tutorial-btn');
  for (let i = 1; i < 7; i++) {
    await page.click('#tut-next');
    await page.waitForFunction((n) => document.getElementById('tut-title').textContent.includes('krok ' + n), i + 1);
  }
  check('S-8: the RTTY button is marked on step 7', (await page.evaluate(() => document.getElementById('mode-rtty-btn').classList.contains('tut-hl'))) === true);
  await page.click('#tut-skip');
  check('S-8: Skip on step 7 clears the mark of the RTTY button', (await page.isHidden('#tutorial-dialog')) && (await page.evaluate(() => document.getElementById('mode-rtty-btn').classList.contains('tut-hl'))) === false);
  // R6: reopening the tutorial while a live session runs and closing it does not stop that session
  await page.evaluate(() => {
    void window.__cwTest.start();
  });
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  await page.click('#settings-btn');
  await page.click('#tab-btn-about');
  await page.click('#tutorial-btn');
  await page.click('#tut-next');
  await page.click('#tut-next');
  await page.click('#tut-back');
  check('R6: with a session running the level check is not offered', await page.isDisabled('#tut-check'));
  await page.click('#tut-skip');
  check('R6: closing the tutorial leaves the running session alone', (await page.evaluate(() => window.__cw.state)) === 'running' && (await page.evaluate(() => window.__cw.wavFile)) === null);
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  // but the capture of the level check itself is stopped when the tutorial closes
  await page.click('#settings-btn');
  await page.click('#tab-btn-about');
  await page.click('#tutorial-btn');
  await page.click('#tut-next');
  await page.click('#tut-next');
  await page.click('#tut-back');
  await page.evaluate(() => window.__cwTest.inject([{ type: 'opened', channel: 0, freq_hz: 600, time_s: 0 }, { type: 'paragraph', channel: 0, t_start: 1, clock: '12:00:01' }, ...[...'SP9XYZ'].map((text, i) => ({ type: 'char', channel: 0, time_s: 1 + i * 0.1, text, conf: 0.99, alt: null, alt_prob: 0 }))]));
  await page.click('#tut-check');
  await page.waitForFunction(() => window.__cw.state === 'running', null, { timeout: 15000 });
  await page.click('#tut-skip');
  await page.waitForFunction(() => window.__cw.state === 'idle', null, { timeout: 15000 });
  check('T67.38a: a text that was there before the level check stays', (await page.evaluate(() => window.__cwTest.text())).includes('SP9XYZ'), await page.evaluate(() => window.__cwTest.text()));
  check('R6: closing the tutorial ends the capture of its own level check', true);

  // R10: a visitor of the page from before the tutorial (stored settings, no cw.setup) does not get it; a first visit does,
  // and it comes again after a reload until it was closed
  const old = await t.open({ width: 1200, height: 700, tutorial: true, init: () => { try { localStorage.setItem('cw.mycall', 'SP9XYZ'); localStorage.setItem('cw.watch', '3Y0J'); } catch {} } });
  check('R10: a returning visitor with stored settings gets no tutorial', await old.isHidden('#tutorial-dialog'));
  check('R10: and it is marked as done', (await old.evaluate(() => localStorage.getItem('cw.setup'))) === '1');
  await old.context().close();
  const fresh = await t.open({ width: 1200, height: 700, tutorial: true });
  check('R10: a first visit gets the tutorial', await fresh.isVisible('#tutorial-dialog'));
  await fresh.reload();
  await fresh.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('R10: a reload before it was closed shows it again (what the first visit wrote itself does not count)', await fresh.isVisible('#tutorial-dialog'));
  // English
  const en = await t.open({ width: 1200, height: 700, lang: 'en', tutorial: true });
  check('English: the same words as the program', (await en.textContent('#tut-title')) === 'First start: step 1 of 8' && (await en.textContent('#tut-skip')) === 'Skip the tutorial');
  await en.keyboard.press('Escape');
  check('Esc closes it', await en.isHidden('#tutorial-dialog'));
  // T67.51: Next with a callsign, then Skip at once: the answer of the callsign check came to a closed tutorial and threw an error
  const quick = await t.open({ width: 1200, height: 700, tutorial: true });
  await quick.evaluate(() => {
    document.getElementById('tut-call').value = 'SP0ABC';
    document.getElementById('tut-next').click();
    document.getElementById('tut-skip').click();
  });
  await quick.waitForFunction(() => window.__cwTest.config().my_call === 'SP0ABC').catch(() => {});
  await quick.waitForTimeout(500);
  check('Skip right after Next closes the tutorial without an error, the callsign stays', (await quick.isHidden('#tutorial-dialog')) && quick.errors.length === 0 && (await quick.evaluate(() => localStorage.getItem('cw.mycall'))) === 'SP0ABC', quick.errors.join('|'));
  check('no page errors', page.errors.length === 0 && en.errors.length === 0, [...page.errors, ...en.errors].join('|'));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
