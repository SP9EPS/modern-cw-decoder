// M49 T49.16: the automatic pace on the page (Chromium's fake microphone): with a fast station the sound is slowed from the live edge to the
// speed the learner reads, the speed buttons are inactive, and switching "Auto" off gives the stored speed back. usage: node tools/web/test-learn-auto.mjs
import { start } from './harness.mjs';

const t = await start('learn-auto', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the pace is off by default', !(await page.isChecked('#learn-auto-on')));
  await page.evaluate(() => window.__cwTest.start());
  await page.waitForFunction(() => window.__cw.worker, null, { timeout: 15000 });
  // the fake microphone's own session also reports channels (its beep, at its own speed) and learn rows; the pace takes the first three readings as the speed of
  // the station, so a reading of the beep between two of ours made the speed 0.9 instead of 0.6 (1 run in 6). The test is the only source of these two messages.
  await page.evaluate(() => {
    window.__cw.worker.onmessage = (e) => { if (e.data.type !== 'channels' && e.data.type !== 'learn') window.__cwTest.workerMessage(e.data); };
  });
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.monitor && window.__cw.monitor.view, null, { timeout: 15000 });
  check('the speed buttons work without it', !(await page.isDisabled('.learn-speed-btn[data-speed="0.5"]')));
  await page.click('#learn-auto-on');
  check('the switch is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_auto'))) === '1');
  await page.waitForFunction(() => document.querySelector('.learn-speed-btn').disabled, null, { timeout: 5000 });
  check('the speed buttons are inactive with it', true);
  // a station at 30 WPM on channel 0 for a learner at 18 WPM (the default level): 0.60
  await page.evaluate(() => {
    window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify({ channel: 0, rows: [{ t_start: 0, raw: [], terms: [], origins: [], repeat: null, held: false }] }) });
    // the session of the fake microphone reports its own channels too: ours is given again and again
    window.__injectTimer = setInterval(() => {
      window.__cwTest.channelsJson(JSON.stringify([{ channel: 0, freq_hz: 600, wpm: 30, snr_db: 20 }]));
      window.__cwTest.workerMessage({ type: 'learn', json: JSON.stringify({ channel: 0, rows: [{ t_start: 0, raw: [], terms: [], origins: [], repeat: null, held: false }] }) });
    }, 100);
  });
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay' && Math.abs(window.__cw.monitor.view.speed - 0.6) < 0.02, null, { timeout: 15000 });
  const v = await page.evaluate(() => window.__cw.monitor.view);
  check('the sound is slowed to 0.60 from just before the live edge', v.mode === 'replay' && v.lagS < 3, JSON.stringify(v));
  check('the shown speed is the pace speed', (await page.textContent('#learn-auto-speed')).includes('60'), await page.textContent('#learn-auto-speed'));
  await page.evaluate(() => clearInterval(window.__injectTimer));
  // off: the stored speed (100 %) comes back; the sound stays where it is (a replay) until "Live"
  await page.click('#learn-auto-on');
  await page.waitForFunction(() => Math.abs(window.__cw.monitor.view.speed - 1) < 0.02, null, { timeout: 5000 });
  check('with the pace off the stored speed is back and the buttons work', !(await page.isDisabled('.learn-speed-btn[data-speed="0.5"]')));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
