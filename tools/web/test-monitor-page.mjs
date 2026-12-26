// T49.4: the monitor on the page with a running capture (Chromium's fake microphone): the sound row comes alive, a replay and a pause move the
// play position, the text of the Learn area follows the sound, "Live" brings it back, and stopping ends the monitor. usage: node tools/web/test-monitor-page.mjs
import { start } from './harness.mjs';

const t = await start('monitor-page', { fakeAudio: true });
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  await page.evaluate(() => window.__cwTest.start());
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.monitor && window.__cw.monitor.view, null, { timeout: 15000 });
  check('with a capture the sound controls are enabled', !(await page.isDisabled('#learn-pause-btn')) && !(await page.isDisabled('#learn-monitor-on')));
  check('"Live" is off while the sound is live', await page.isDisabled('#learn-live-btn'));
  check('the listening is off by default and the warning is not shown', !(await page.isChecked('#learn-monitor-on')) && (await page.isHidden('#learn-monitor-note')));
  await page.click('#learn-monitor-on');
  check('switching the listening on shows the warning about the feedback', await page.isVisible('#learn-monitor-note'));
  await page.waitForTimeout(3000); // some seconds of sound in the buffer
  await page.click('.learn-replay[data-secs="5"]');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay', null, { timeout: 5000 });
  const lag = await page.evaluate(() => window.__cw.monitor.view.lagS);
  check('a replay of the last 5 s starts as far back as the buffer reaches', lag > 2 && lag <= 5.2, String(lag));
  check('the lag is shown and "Live" can be used', (await page.isVisible('#learn-behind')) && !(await page.isDisabled('#learn-live-btn')), await page.textContent('#learn-behind'));
  const pauseLabel = await page.textContent('#learn-pause-btn');
  await page.click('#learn-pause-btn');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'paused', null, { timeout: 5000 });
  check('the pause button says "Resume" while paused', (await page.textContent('#learn-pause-btn')) !== pauseLabel);
  const p1 = await page.evaluate(() => window.__cw.monitor.view.heardS);
  await page.waitForTimeout(800);
  const p2 = await page.evaluate(() => window.__cw.monitor.view.heardS);
  check('a pause keeps its place', Math.abs(p1 - p2) < 0.05, `${p1} ${p2}`);
  check('the lag grows during the pause', (await page.evaluate(() => window.__cw.monitor.view.lagS)) > lag, '');
  await page.click('#learn-pause-btn');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay', null, { timeout: 5000 });
  await page.click('#learn-live-btn');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'live', null, { timeout: 5000 });
  check('Live goes back to the live sound', await page.isDisabled('#learn-live-btn'));
  // the speed of a replay (T49.5): the buttons and the key S; the slow replay is stretched by the decoder worker over a port
  check('100 % is the speed at the start', (await page.getAttribute('.learn-speed-btn[data-speed="1"]', 'aria-pressed')) === 'true');
  await page.click('.learn-speed-btn[data-speed="0.5"]');
  await page.waitForFunction(() => window.__cw.monitor.view.speed === 0.5, null, { timeout: 5000 });
  check('a click on 50 % chooses it', (await page.getAttribute('.learn-speed-btn[data-speed="0.5"]', 'aria-pressed')) === 'true');
  await page.click('.learn-replay[data-secs="5"]');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay', null, { timeout: 5000 });
  const h0 = await page.evaluate(() => window.__cw.monitor.view.heardS);
  await page.waitForTimeout(2000);
  const h1 = await page.evaluate(() => window.__cw.monitor.view.heardS);
  check('at 50 % the sound heard moves at half the time (1 s in 2 s)', h1 - h0 > 0.5 && h1 - h0 < 1.5, String(h1 - h0));
  const sev = () => page.evaluate(() => {
    const e = new KeyboardEvent('keydown', { key: 's', bubbles: true, cancelable: true });
    document.body.dispatchEvent(e);
    return e.defaultPrevented;
  });
  check('the key S takes the next speed (35 %)', (await sev()) === true);
  await page.waitForFunction(() => window.__cw.monitor.view.speed === 0.35, null, { timeout: 5000 });
  await sev();
  await page.waitForFunction(() => window.__cw.monitor.view.speed === 1, null, { timeout: 5000 });
  check('and from the slowest back to 100 %', (await page.getAttribute('.learn-speed-btn[data-speed="1"]', 'aria-pressed')) === 'true');
  await page.click('#learn-live-btn');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'live', null, { timeout: 5000 });
  // the keys of the area act on the monitor
  const press = (key) =>
    page.evaluate((k) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    }, key);
  check('the key , replays', (await press(',')) === true);
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay', null, { timeout: 5000 });
  check('the key L goes live', (await press('l')) === true);
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'live', null, { timeout: 5000 });
  // Farnsworth (T49.20): the buttons choose the factor, the worker and the worklet take it, a replay goes through the stretch client
  check('1x is the factor at the start', (await page.getAttribute('.learn-farns-btn[data-farns="1"]', 'aria-pressed')) === 'true');
  await page.click('.learn-farns-btn[data-farns="2"]');
  check('a click on 2x chooses it', (await page.getAttribute('.learn-farns-btn[data-farns="2"]', 'aria-pressed')) === 'true' && (await page.evaluate(() => localStorage.getItem('cw.learn_farns'))) === '2');
  await page.click('.learn-replay[data-secs="5"]');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay', null, { timeout: 5000 });
  const f0 = await page.evaluate(() => window.__cw.monitor.view.heardS);
  await page.waitForTimeout(1500);
  const f1 = await page.evaluate(() => window.__cw.monitor.view.heardS);
  check('a replay with Farnsworth goes on (the place heard moves forward, never back)', f1 >= f0 && f1 - f0 < 2, `${f0} -> ${f1}`);
  await page.click('#learn-live-btn');
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'live', null, { timeout: 5000 });
  await page.click('.learn-farns-btn[data-farns="1"]');
  check('and 1x switches it off again', (await page.getAttribute('.learn-farns-btn[data-farns="1"]', 'aria-pressed')) === 'true');
  await page.evaluate(() => window.__cwTest.stop());
  await page.waitForFunction(() => window.__cw.state === 'idle' && !window.__cw.monitor, null, { timeout: 15000 });
  check('stopping ends the monitor and disables the row', await page.isDisabled('#learn-pause-btn'));
  // in a low window the trace gives its room to the warning at once, not with its next message: the row of the replays is never under the status line
  const low = await t.open({ width: 1200, height: 600, panelsDefault: true });
  await low.click('#ws-learn-btn');
  await low.evaluate(() => window.__cwTest.start());
  await low.waitForFunction(() => window.__cw.state === 'running' && window.__cw.monitor && window.__cw.monitor.view, null, { timeout: 15000 });
  const [off, trace, on, warning] = await low.evaluate((d) => {
    const height = (id) => document.getElementById(id).getBoundingClientRect().height;
    const past = () => Math.round(document.querySelector('#learn-monitor > .learn-bar').getBoundingClientRect().bottom - document.getElementById('status').getBoundingClientRect().top);
    window.__cwTest.workerMessage({ type: 'trace', json: JSON.stringify(d) });
    const free = [past(), height('learn-trace')];
    document.getElementById('learn-monitor-on').click();
    return [...free, past(), height('learn-monitor-note')];
  }, { channel: 0, t0: 0, t1: 10, points: [[0, 18, 12], [5, 19, 13], [10, 18, 12]] });
  check('1200 x 600: the warning of the listening does not push the replays under the status line', trace > 40 && off <= 0 && warning > 10 && on <= 0, `${off} px without the warning, ${on} px with it (${trace} px of the trace, ${warning} px of the warning)`);
  await low.context().close();
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
