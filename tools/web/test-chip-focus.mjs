// UX38-4: the callsign chips keep the keyboard focus. A focus on a chip freezes the list as the pointer does (a moment after
// the focus leaves the card), and when the list is built again the focus stays on the same chip (by its key).
// usage: node tools/web/test-chip-focus.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('chip-focus');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800, lang: 'en' });
  await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.waitForSelector('#calls-list button.chip', { timeout: 10000 });
  const chips = await page.$$eval('#calls-list button.chip', (els) => els.length);
  check('the contest clip gives callsign chips', chips >= 1, `${chips}`);

  await page.focus('#calls-list button.chip');
  const focused = () => page.evaluate(() => ({ key: document.activeElement?.dataset?.key ?? null, chip: document.activeElement?.classList?.contains('chip') === true }));
  const first = await focused();
  check('the chip has the keyboard focus', first.chip === true && first.key !== null, JSON.stringify(first));
  const frozen = () => page.evaluate(() => window.__cw.sideCards.freeze.isFrozen(performance.now()));
  check('a focus on a chip freezes the list', (await frozen()) === true);

  // a rebuild of the list (what a new card does) keeps the focus on the same chip
  await page.evaluate(() => {
    window.__cw.sideCards.forceCalls = true;
    window.__cw.sideCards.renderCalls();
  });
  const again = await focused();
  check('after a rebuild the focus is on the same chip', again.chip === true && again.key === first.key, `${JSON.stringify(first)} ${JSON.stringify(again)}`);

  // the focus leaves the card: the list thaws a moment later
  await page.evaluate(() => document.activeElement.blur());
  await page.waitForTimeout(300);
  check('still frozen just after the focus left (the hold)', (await frozen()) === true);
  await page.waitForTimeout(1700);
  check('thawed after the hold', (await frozen()) === false);
  // CR38-2: the focus on the sort button (or any other element of the card) does not freeze the list, only a chip does
  await page.focus('#calls-sort');
  await page.waitForTimeout(100);
  check('the focus on the sort button does not freeze the list (CR38-2)', (await frozen()) === false);
  await page.evaluate(() => document.activeElement.blur());
  await page.waitForTimeout(100);
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
