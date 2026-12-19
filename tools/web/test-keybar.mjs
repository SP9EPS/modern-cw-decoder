// M49 T49.6: the dots-and-dashes bar of the Learn area: the window arithmetic (the same as `cw_lang::keybar`), the checkbox that hides the bar,
// and the runs the decoder worker sends reach the bar. usage: node tools/web/test-keybar.mjs
import { start } from './harness.mjs';

const t = await start('keybar', { fakeAudio: true });
const { check } = t;
const { KeyRuns, KEY_BAR_LAG_S } = await import('../../web/keybar.js');
const near = (a, b) => Math.abs(a - b) < 1e-9;

// pure: the window cuts the runs and counts from its left edge
const kr = new KeyRuns();
kr.add([[3, 10.0, 10.06], [3, 10.12, 10.3], [3, 10.36, 10.42], [3, NaN, 1], [3, 2, 1]]);
let w = kr.window(3, 10.3, 0.3);
check('two runs are inside the window', w.length === 2 && near(w[0][0], 0) && near(w[0][1], 0.06) && near(w[1][0], 0.12) && near(w[1][1], 0.3), JSON.stringify(w));
w = kr.window(3, 10.25, 0.2);
check('the edges are cut', w.length === 2 && near(w[0][1], 0.01) && near(w[1][0], 0.07) && near(w[1][1], 0.2), JSON.stringify(w));
check('another channel has nothing', kr.window(4, 10.4, 6).length === 0);
check('the heard moment is the right edge', kr.rightEdge(3, 7, 99) === 7);
check('live: a little behind the stream, not before the newest run', near(kr.rightEdge(3, null, 11), 11 - KEY_BAR_LAG_S) && near(kr.rightEdge(3, null, 10.5), 10.42));

try {
  const page = await t.open({ width: 1200, height: 800 });
  await page.click('#ws-learn-btn');
  check('the bar is shown in the Learn area by default', await page.isVisible('#learn-keybar'));
  check('the checkbox is on by default', await page.isChecked('#learn-keybar-on'));
  await page.click('#learn-keybar-on');
  check('the checkbox hides the bar', !(await page.isVisible('#learn-keybar')));
  await page.click('#learn-keybar-on');
  check('and shows it again', await page.isVisible('#learn-keybar'));
  // the runs of the worker are taken by the page, and the bar is drawn from them (a pixel of the text colour in the strip)
  const painted = await page.evaluate(async () => {
    const app = window.__cw;
    app.stats.streamTime = 12;
    app.learnView.snap = { channel: 0, rows: [] };
    app.keyRuns.add([[0, 11.0, 11.5], [0, 11.6, 11.65]]);
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const c = document.getElementById('learn-keybar');
    const px = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
    let n = 0;
    for (let i = 3; i < px.length; i += 4) if (px[i] > 0) n++;
    return n;
  });
  check('the bar is drawn from the runs', painted > 100, String(painted));
  // end to end: a file played through the decoder worker brings runs of the key mask to the page
  await page.feed('ragchew');
  await page.waitForTimeout(500);
  const n = await page.evaluate(() => [...window.__cw.keyRuns.chans.values()].reduce((a, q) => a + q.length, 0));
  check('the runs of a played file reach the page', n > 50, String(n));
  await page.click('#ws-ragchew-btn');
  check('the bar is not shown in another area', !(await page.isVisible('#learn-keybar')));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
