// UX38-4: the callsign chips keep the keyboard focus. A focus on a chip freezes the list as the pointer does (a moment after
// the focus leaves the card), and when the list is built again the focus stays on the same chip (by its key).
// usage: node tools/web/test-chip-focus.mjs (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('chip-focus');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 800, lang: 'en' });
  // a pointer at rest on the empty list: the first callsign comes all the same
  const place = await page.locator('#calls-list').boundingBox();
  await page.mouse.move(place.x + 40, place.y + place.height / 2);
  const over = () => page.evaluate(() => window.__cw.sideCards.pointerIn === true);
  check('the pointer is on the empty list', await over());
  await page.feed('contest', { config: { mode: 'fixed', freq_hz: 600 } });
  await page.waitForSelector('#calls-list button.chip', { timeout: 10000 });
  check('the pointer is still there', await over());
  await page.mouse.move(0, 0);
  await page.waitForTimeout(1700);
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
  // a mouse at rest on the list holds it for 3 s after its last movement, then the list goes on; a movement holds it again
  const chip = await page.locator('#calls-list button.chip').first().boundingBox();
  await page.mouse.move(chip.x + 5, chip.y + 5);
  await page.waitForTimeout(2200);
  check('a mouse that rests holds the list at first', (await frozen()) === true);
  await page.evaluate(() => {
    const c = window.__cw.sideCards;
    const call = { ...c.data.calls[0], id: 990, call: 'SP9NEW' };
    c.data = { ...c.data, calls: [call, ...c.data.calls] };
    c.renderCalls();
  });
  const named = () => page.$$eval('#calls-list button.chip', (els) => els.some((e) => e.textContent.includes('SP9NEW')));
  check('the new callsign waits', (await named()) === false);
  await page.waitForTimeout(1500);
  const rest = { frozen: await frozen(), named: await named(), over: await over() };
  check('at rest for 3 s: the list goes on', !rest.frozen && rest.named && rest.over, JSON.stringify(rest));
  await page.mouse.move(chip.x + 8, chip.y + 5);
  check('a movement holds it again', (await frozen()) === true);
  await page.mouse.down();
  await page.waitForTimeout(3300);
  check('a pressed button holds it', (await frozen()) === true);
  await page.mouse.up();
  await page.waitForTimeout(3200);
  check('a click with the mouse does not hold the list for good', (await frozen()) === false);
  await page.mouse.wheel(0, 1);
  await page.waitForTimeout(100);
  check('the wheel holds it as a movement does', (await frozen()) === true);
  // a menu took the end of the press
  await page.mouse.down();
  await page.evaluate(() => document.querySelector('#calls-list button.chip').dispatchEvent(new PointerEvent('contextmenu', { bubbles: true, pointerType: 'mouse' })));
  await page.waitForTimeout(3200);
  check('a press whose end is not told does not hold it for good', (await frozen()) === false);
  await page.mouse.up();
  // pressed on a chip, let go elsewhere: the focus stays on the chip, but it is not the focus of the keyboard
  await page.mouse.move(chip.x + 12, chip.y + 5);
  await page.mouse.down();
  await page.mouse.move(0, 0);
  await page.mouse.up();
  await page.waitForTimeout(1700);
  check('the focus is on the chip', (await focused()).chip === true);
  await page.evaluate(() => window.__cw.sideCards.renderCalls());
  check('also when the list is built again', (await focused()).chip === true);
  check('it thaws after the mouse left', (await frozen()) === false);
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
