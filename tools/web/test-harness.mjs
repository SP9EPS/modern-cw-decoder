// The harness of the browser tests itself (harness.mjs): a loop over several pages at once keeps the order of its lines and loses no failure and no error,
// a page opened with stored settings has them once, and the clips come from the server of the test.
// usage: node tools/web/test-harness.mjs   (after tools/web/build.sh)
import { start, eachOf } from './harness.mjs';

const t = await start('harness');
const { check } = t;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
try {
  // the first item ends last, and the check of the third one fails
  const lines = [];
  let running = 0;
  let most = 0;
  const results = await eachOf([120, 20, 60, 1, 40], async (ms, inner) => {
    most = Math.max(most, ++running);
    inner(`${ms} begins`, true);
    await wait(ms);
    inner(`${ms} ends`, ms !== 60, 'detail');
    running--;
    return ms * 2;
  }, (...args) => lines.push(args.join(' ')), 3);
  check('each: the results are in the order of the items', results.join() === '240,40,120,2,80', results.join());
  const want = [120, 20, 60, 1, 40].flatMap((ms) => [`${ms} begins true`, `${ms} ends ${ms !== 60} detail`]);
  check('each: every line comes once, in the order of the items, with its verdict (a failure too) and its detail', lines.join('|') === want.join('|'), lines.join('|') === want.join('|') ? '' : lines.join('|'));
  check('each: as many items at once as asked', most === 3, String(most));

  // the second item ends with an error while the first one still runs
  const shown = [];
  const ended = [];
  const error = await eachOf([1, 2, 3, 4], async (n, inner) => {
    inner(`item ${n}`, true);
    await wait(n === 2 ? 5 : 60);
    if (n === 2) throw new Error('the second');
    ended.push(n);
  }, (name) => shown.push(name), 2).then(() => null, (e) => e);
  check('each: an error is thrown, after the items that had begun have ended; the others do not begin', error?.message === 'the second' && ended.join() === '1' && shown.join() === 'item 1,item 2', `${error?.message}; ended ${ended.join()}; lines ${shown.join()}`);
  const late = [];
  await eachOf([1], async (n, inner) => { setTimeout(() => inner('late', false), 5); }, (...args) => late.push(args.join(' ')), 1);
  await wait(60);
  check('each: a line that comes after the end of its item is not lost', late.join() === 'late false', late.join());
  check('each: no items, no pages', (await eachOf([], () => { throw new Error('called'); }, check)).length === 0);

  // the stored settings: there before the page first loads, and not written again
  const page = await t.open({ width: 1200, height: 700, lang: 'en', storage: { ws: 'contest', mycall: 'SP9XYZ' } });
  const state = () => page.evaluate(() => ({ ws: localStorage.getItem('cw.ws'), area: document.querySelector('[data-ws][aria-pressed="true"]').dataset.ws, call: window.__cw.myCall }));
  const first = await state();
  check('storage: the page starts with the stored area and callsign', first.ws === 'contest' && first.area === 'contest' && first.call === 'SP9XYZ', JSON.stringify(first));
  await page.click('#ws-dx-btn');
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  const second = await state();
  check('storage: what the page stored later is still there after a reload', second.ws === 'dx' && second.area === 'dx' && second.call === 'SP9XYZ', JSON.stringify(second));

  // the clips
  const got = await page.evaluate(async () => {
    const samples = new Float32Array(await (await fetch('/clip/cq.f32')).arrayBuffer());
    return { n: samples.length, sum: samples.reduce((s, x) => s + Math.abs(x), 0) };
  });
  const sum = t.clips.cq.reduce((s, x) => s + Math.abs(x), 0);
  check('clip: the page gets the samples of the clip', got.n === t.clips.cq.length && got.n > 48000 && Math.abs(got.sum - sum) < 1e-6 * sum, JSON.stringify({ ...got, want: t.clips.cq.length }));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
