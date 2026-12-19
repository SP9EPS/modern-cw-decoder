// T38.12: the pile-up's `CQ UP` with no DX callsign in it, a pause, then `DL1ABC 5NN 14` and `TU 5NN 15` (scene
// `testdata/web/scene-dxup-8k.wav`, scene `DxUp`). The caller is not the run station: the run row is empty, the caller row shows
// (the page's decode of this scene: the exchange `5NN 14` of the DX station lands in the run row as `?` without an addressee,
// the test checks only what the rule must give: DL1ABC is not the run station). The waiting line stands under the two areas and before the list of previous exchanges (the page's
// place, the program draws it there too).
// usage: node tools/web/test-run-up.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('run-up');
const { check } = t;
const area = (page, which) =>
  page.evaluate((w) => {
    const x = document.querySelector(`#exchange-fields .xarea.${w}`);
    if (!x) return null;
    return {
      big: [...x.querySelectorAll('.big')].map((e) => e.textContent),
      addressee: x.querySelector('.addressee') ? x.querySelector('.addressee').textContent : null,
    };
  }, which);

try {
  const page = await t.open({ width: 1200, height: 700, lang: 'pl' });
  await page.evaluate(() => {
    localStorage.setItem('cw.ws', 'contest');
    localStorage.setItem('cw.mycall', 'SP9XYZ');
  });
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await page.feed('dxup', { config: { mode: 'fixed', freq_hz: 600 } });
  const run = await area(page, 'run');
  check('T38.12: the caller DL1ABC is not the run station (the run row has no DL1ABC)', run !== null && !run.big.includes('DL1ABC') && run.addressee !== 'DL1ABC', JSON.stringify(run));
  const caller = await area(page, 'caller');
  check('T38.12: the caller DL1ABC is on the caller row', caller !== null && caller.big.includes('DL1ABC'), JSON.stringify(caller));
  const order = await page.evaluate(() => {
    const none = document.getElementById('exchange-none');
    const prev = document.getElementById('exchange-previous');
    const fields = document.getElementById('exchange-fields');
    const after = (a, b) => !!(a && b) && (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    return { noneAfterFields: after(fields, none), prevAfterNone: after(none, prev) };
  });
  check('T38.12: the waiting line stands under the areas and before the previous exchanges (the page and the program)', order.noneAfterFields && order.prevAfterNone, JSON.stringify(order));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
