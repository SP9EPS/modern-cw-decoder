// T38.19: the swap of the run station and the caller on the exchange card. The contest scene gives a card with both areas filled.
// A swap needs a running decoder (the cards live in its session); a feed ends its session, so after the feed the button is off and
// the key X does nothing: the card keeps its words. The running swap itself is covered by the unit tests of cw-lang and cw-web.
// usage: node tools/web/test-exchange-swap.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('exchange-swap');
const { check } = t;
const areas = (page) =>
  page.evaluate(() => {
    const read = (w) => {
      const x = document.querySelector(`#exchange-fields .xarea.${w}`);
      return x ? [...x.querySelectorAll('.big')].map((e) => e.textContent).join(',') : null;
    };
    return { run: read('run'), caller: read('caller') };
  });
const press = (page, key, opts = {}) =>
  page.evaluate(
    ([k, o]) => {
      const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...o });
      document.body.dispatchEvent(e);
      return e.defaultPrevented;
    },
    [key, opts],
  );

try {
  const page = await t.open({ width: 1200, height: 800, lang: 'en' });
  await page.evaluate(() => localStorage.setItem('cw.ws', 'contest'));
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  // UX38-9: before the first cards the button has its words and is off (not an empty bar); UX38-6: not swapped, no note
  const empty = await page.evaluate(() => {
    const b = document.getElementById('exchange-swap');
    const note = document.getElementById('exchange-swapped');
    return { text: b.textContent, disabled: b.disabled, pressed: b.getAttribute('aria-pressed'), noteHidden: note.hidden };
  });
  check('UX38-9: the button says Swap and is off before any card', empty.text === 'Swap' && empty.disabled === true, JSON.stringify(empty));
  check('UX38-6: not pressed and no swapped note before a swap', empty.pressed === 'false' && empty.noteHidden === true, JSON.stringify(empty));
  await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  const before = await areas(page);
  check('the contest card has both areas filled (the swap has something to trade)', before.run !== null && before.caller !== null && before.run !== before.caller, JSON.stringify(before));
  const btn = await page.evaluate(() => {
    const b = document.getElementById('exchange-swap');
    return { text: b.textContent, title: b.title, disabled: b.disabled };
  });
  check('the button says Swap and tells the key (X)', btn.text === 'Swap' && btn.title.includes('(key X)'), JSON.stringify(btn));
  check('the button is off after the feed (the session has stopped, nothing to swap)', btn.disabled === true, JSON.stringify(btn));
  check('UX38-6: a stopped session shows no swapped note', await page.evaluate(() => document.getElementById('exchange-swapped').hidden === true));

  await page.click('#exchange-swap', { force: true });
  await page.waitForTimeout(200);
  check('the disabled button changes nothing', JSON.stringify(await areas(page)) === JSON.stringify(before));
  check('X does nothing without a running decoder (not taken over)', (await press(page, 'x')) === false);
  await page.waitForTimeout(150);
  check('the card keeps its words', JSON.stringify(await areas(page)) === JSON.stringify(before));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
