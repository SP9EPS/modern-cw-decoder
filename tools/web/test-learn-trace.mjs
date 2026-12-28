// M49 T49.15: the trace of speed and strength under the rows of the Learn area: the pure helpers, the picture with its legend, the switch, and
// a click that plays from exactly the clicked point (Chromium's fake microphone). usage: node tools/web/test-learn-trace.mjs
import { start } from './harness.mjs';

const t = await start('learn-trace', { fakeAudio: true });
const { check } = t;
const { timeAt, rangeOf, nearest } = await import('../../web/trace.js');

const tr = { channel: 0, t0: 30, t1: 150, points: [[30, 12, 10], [31, 12, 11], [32, 24, null], [150, 24, 14]] };
check('the click at the edges and the middle gives their times', timeAt(tr, 0) === 30 && timeAt(tr, 1) === 150 && timeAt(tr, 0.5) === 90 && timeAt(tr, -3) === 30 && timeAt(tr, 7) === 150);
check('a pixel of a 400 px wide trace is within half a second of its time', Math.abs(timeAt(tr, 100.5 / 400) - (30 + (100.5 / 400) * 120)) < 1e-9 && 120 / 400 <= 0.5);
check('the range is widened for a flat line and skips missing readings', JSON.stringify(rangeOf(tr, 2, 6)) === JSON.stringify([9, 15]) && rangeOf({ points: [[0, 18, null]] }, 1, 6)[1] - rangeOf({ points: [[0, 18, null]] }, 1, 6)[0] === 6 && rangeOf({ points: [[0, 18, null]] }, 2, 6) === null);
check('the nearest point is found', nearest(tr, 31.6)[0] === 32 && nearest(tr, 149)[0] === 150);

try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the switch is on by default', await page.isChecked('#learn-trace-on'));
  check('there is no trace before the data', await page.isHidden('#learn-trace'));
  await page.evaluate(() => window.__cwTest.start());
  await page.waitForFunction(() => window.__cw.state === 'running' && window.__cw.monitor && window.__cw.monitor.view, null, { timeout: 15000 });
  await page.waitForTimeout(6000); // some seconds of sound in the buffer
  const st = await page.evaluate(() => window.__cw.monitor.view.headS - (window.__cw.monitor.offsetS || 0));
  const t0 = st - 5;
  const t1 = st - 1;
  const points = [];
  for (let i = 0; i <= 8; i++) points.push([t0 + (i * (t1 - t0)) / 8, 18, 12 + (i % 3)]);
  // the session of the fake microphone sends its own (empty) trace now and then: ours is given again and again
  await page.evaluate((d) => {
    const send = () => window.__cwTest.workerMessage({ type: 'trace', json: JSON.stringify(d) });
    send();
    window.__traceTimer = setInterval(send, 50);
  }, { channel: 0, t0, t1, points });
  check('the trace is shown', await page.isVisible('#learn-trace'));
  const handle = await page.waitForFunction(() => {
    const l = document.getElementById('learn-trace').getAttribute('aria-label') || '';
    return /WPM/.test(l) ? l : false;
  }, null, { timeout: 5000 });
  const label = await handle.jsonValue();
  check('the picture says in words what the lines are', /WPM/.test(label) && /dB/.test(label), label);
  // a click in the middle plays from exactly there: the position of the sound is the clicked time, not 0.4 s before it
  await page.waitForSelector('#learn-trace:not([hidden])');
  const box = await page.locator('#learn-trace').boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await page.waitForFunction(() => window.__cw.monitor.view.mode === 'replay', null, { timeout: 5000 });
  const heard = await page.evaluate(() => window.__cw.monitor.view.heardS - (window.__cw.monitor.offsetS || 0));
  const want = (t0 + t1) / 2;
  check('the sound plays from the clicked point (no lead before it)', heard >= want - 0.1 && heard <= want + 1.2, `${heard} vs ${want}`);
  await page.click('#learn-live-btn');
  await page.evaluate(() => clearInterval(window.__traceTimer));
  // the switch is stored and `null` takes the trace away
  await page.click('#learn-trace-on');
  check('the switch is stored', (await page.evaluate(() => localStorage.getItem('cw.learn_trace'))) === '0');
  await page.evaluate(() => window.__cwTest.workerMessage({ type: 'trace', json: 'null' }));
  check('null takes the trace away', await page.isHidden('#learn-trace'));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  // T67.38p: the lines stay under the legend: in the strip over the plot there is nothing but its words, which start at the left
  const quiet = await t.open({ width: 1366, height: 768, lang: 'en' });
  const ink = await quiet.evaluate(async () => {
    document.getElementById('ws-learn-btn').click();
    const points = Array.from({ length: 120 }, (_, i) => [i, 18 + 6 * Math.sin(i / 9), 14 + 9 * Math.sin(i / 5)]);
    window.__cwTest.workerMessage({ type: 'trace', json: JSON.stringify({ channel: 0, t0: 0, t1: 119, points }) });
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const c = document.getElementById('learn-trace');
    const g = c.getContext('2d');
    const count = (x, y, w, h) => { const d = g.getImageData(x, y, w, h).data; let n = 0; for (let i = 3; i < d.length; i += 4) n += d[i] > 0; return n; };
    const half = Math.round(c.width / 2);
    return { words: count(0, 0, half, 14), strip: count(half, 0, half, 14), plot: count(half, 14, half, c.height - 14) };
  });
  await quiet.close();
  check('the lines do not cross the legend (T67.38p)', ink.words > 0 && ink.strip === 0 && ink.plot > 0, JSON.stringify(ink));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
