// A page at rest does no work: the frame loop of the meter (60 times a second) changes nothing in the page while nothing changes. It wrote the text of the meter
// at every frame, the observer of the bar took that for a change, and the bar was fitted anew each time: about 200 layouts a second on an idle page. What the
// constant fit gave besides stays: a part of the bar that gets wider without a change of its content (a font that comes late, a theme with other letters)
// still starts the fit.
// usage: node tools/web/test-idle-frames.mjs   (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('idle-frames');
const { check } = t;
const FRAMES = 60;
try {
  const page = await t.open({ width: 1000, height: 700, lang: 'ru' }); // a tight bar: the fit goes through all its steps here
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Performance.enable');
  const layouts = async () => (await cdp.send('Performance.getMetrics')).metrics.find((m) => m.name === 'LayoutCount').value;
  /** The layouts of the page in its next FRAMES frames, and the seconds these took. */
  const work = async () => {
    const before = await layouts();
    const ms = await page.evaluate(async (n) => {
      const from = performance.now();
      for (let i = 0; i < n; i++) await new Promise(requestAnimationFrame);
      return performance.now() - from;
    }, FRAMES);
    return { layouts: (await layouts()) - before, seconds: ms / 1000 };
  };
  // far from one a frame; what the page does by the clock (about two a second) may come more often between two frames on a busy computer
  const atRest = (w) => w.layouts < FRAMES / 4 + 4 * w.seconds;
  await page.waitForTimeout(500); // the end of the start: the model, the fonts
  const idle = await work();
  check(`an idle page has no layout at every frame (${FRAMES} frames)`, atRest(idle), JSON.stringify(idle));
  await page.feed('cq', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.waitForTimeout(300);
  const after = await work();
  check(`nor has the page after the end of the decoding (${FRAMES} frames)`, atRest(after), JSON.stringify(after));
  check('the speed and the level of the bar are written all the same', (await page.evaluate(() => {
    const read = () => [document.getElementById('wpm-readout').textContent, document.getElementById('level-db').textContent];
    return /^(\d+|--)$/.test(read()[0]) && /dBFS$/.test(read()[1]);
  })) === true);
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close();

  // a part of the bar changes its width and nothing in its content
  const wide = await t.open({ width: 1400, height: 700, lang: 'en' });
  const form = (minWidth) => wide.evaluate(async (px) => {
    document.getElementById('settings-btn').style.minWidth = px;
    for (let i = 0; i < 6; i++) await new Promise(requestAnimationFrame);
    return document.getElementById('open-wav-btn').dataset.form;
  }, minWidth);
  // so wide that the bar still has one row (with more it takes two, and the button has its whole name again)
  const forms = [await form(''), await form('440px'), await form('')];
  check('the bar is fitted when a part of it gets wider by its style alone, and when it gets narrower again', forms[0] === 'full' && forms[1] !== 'full' && forms[2] === 'full', forms.join());
  check('no page errors (the wide window)', wide.errors.length === 0, wide.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
