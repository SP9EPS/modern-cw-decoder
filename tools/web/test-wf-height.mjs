// T67.26: the height of the waterfall is set by its lower edge: dragged, or moved with the arrow keys. Each work area and each direction of the picture keeps a
// height of its own (60-400 px of the panel, as the program), at most half of the window, over a reload too. A phone has no such edge.
// usage: node tools/web/test-wf-height.mjs   (after tools/web/build.sh)
import { start } from './harness.mjs';

const t = await start('wf-height');
const { check } = t;
const canvas = async (page) => Math.round((await page.locator('#waterfall').boundingBox()).height);
const kept = (page, key) => page.evaluate((k) => localStorage.getItem(`cw.wf.h.${k}`), key);
/** Drags the edge by `dy` pixels (0 = a press and a release in one place). */
async function drag(page, dy) {
  const b = await page.locator('#wf-split').boundingBox();
  const [x, y] = [b.x + b.width / 3, b.y + b.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  if (dy !== 0) await page.mouse.move(x, y + dy / 2);
  if (dy !== 0) await page.mouse.move(x, y + dy);
  await page.mouse.up();
}
const direction = (page, v) => page.evaluate((to) => { const s = document.getElementById('wf-orient'); s.value = to; s.dispatchEvent(new Event('change')); }, v);
try {
  const page = await t.open({ width: 1200, height: 900, storage: { ws: 'contest' } });
  const wf = await page.locator('#waterfall').boundingBox();
  const edge = await page.locator('#wf-split').boundingBox();
  const panel = await page.locator('#wf-panel').boundingBox();
  const bottom = panel.y + panel.height;
  check('the edge lies over the lower line of the panel and is as wide as the picture', edge.y < bottom && edge.y + edge.height > bottom && edge.width === wf.width, JSON.stringify({ edge, panel }));
  const label = await page.evaluate(() => { const e = document.getElementById('wf-split'); return [e.getAttribute('aria-label'), e.getAttribute('aria-valuenow'), getComputedStyle(e).cursor]; });
  check('it says what it is, has the height of the panel and the cursor of a resize', label[0] === 'Zmień wysokość waterfalla' && label[1] === '150' && label[2] === 'row-resize', label.join());
  check('the buttons under the picture are not covered by it', await page.evaluate(() => [...document.querySelectorAll('#wf-panel .wf-bar button')].filter((b) => !b.hidden).every((b) => {
    const r = b.getBoundingClientRect();
    return [0.25, 0.5, 0.75].every((f) => document.elementFromPoint(r.x + r.width / 2, r.y + r.height * f) === b);
  })));
  await drag(page, 0);
  check('a mere click on it sets nothing', (await canvas(page)) === 124 && (await kept(page, 'contest.vertical')) === null, `${await canvas(page)}`);
  await drag(page, 100);
  const after = await page.evaluate(async () => {
    for (let i = 0; i < 3; i++) await new Promise(requestAnimationFrame);
    return [document.getElementById('waterfall').height, document.getElementById('wf-split').getAttribute('aria-valuenow'), document.getElementById('decoded-text').getBoundingClientRect().height];
  });
  check('100 px down: the picture is 100 px higher, drawn at that size, and the height is kept', (await canvas(page)) === 224 && after[0] === 224 && after[1] === '250' && (await kept(page, 'contest.vertical')) === '250', `${await canvas(page)} ${after.join()}`);
  check('the text has less room, and room enough', after[2] > 150, String(after[2]));
  await page.click('[data-ws="ragchew"]');
  check('the other areas have their own height', (await canvas(page)) === 84, String(await canvas(page)));
  await page.click('[data-ws="contest"]');
  check('back in the area its height is there again', (await canvas(page)) === 224, String(await canvas(page)));
  await direction(page, 'horizontal');
  check('the horizontal picture has a height of its own', (await canvas(page)) === 124, String(await canvas(page)));

  // the keyboard: 10 px, with Shift 50 px, and the arrows do not tune at the same time
  const tone = () => page.evaluate(() => document.getElementById('freq-input').value);
  const before = await tone();
  await page.focus('#wf-split');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Shift+ArrowDown');
  await page.keyboard.press('ArrowUp');
  check('the arrow keys: +10, +50 with Shift, -10', (await canvas(page)) === 174 && (await kept(page, 'contest.horizontal')) === '200', `${await canvas(page)} ${await kept(page, 'contest.horizontal')}`);
  check('they do not tune the receiver', (await tone()) === before, `${before} ${await tone()}`);
  await direction(page, 'vertical');
  check('the vertical one is as it was left', (await canvas(page)) === 224, String(await canvas(page)));

  // the limits
  await drag(page, 600);
  check('at most 400 px of the panel, as in the program', (await canvas(page)) === 374 && (await kept(page, 'contest.vertical')) === '400', String(await canvas(page)));
  await drag(page, -600);
  check('at least 60 px of the panel', (await canvas(page)) === 34 && (await kept(page, 'contest.vertical')) === '60', String(await canvas(page)));
  await drag(page, 216);
  check('from the lowest height it goes back up', (await canvas(page)) === 250, String(await canvas(page)));
  await page.click('#mode-rtty-btn');
  check('RTTY has the height set for the area', (await canvas(page)) === 250, String(await canvas(page)));
  await page.click('#mode-one-btn');
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  check('the height is there after a reload', (await canvas(page)) === 250, String(await canvas(page)));

  // a short window: the default is low there, a height the person set is not cut to it and leaves half of the window
  await page.setViewportSize({ width: 1200, height: 420 });
  check('a short window: the height that was set takes at most half of it', (await canvas(page)) === 210, String(await canvas(page)));
  await drag(page, 100);
  check('dragged there it stays at the half, and what is seen is what is kept', (await canvas(page)) === 210 && (await kept(page, 'contest.vertical')) === '236', `${await canvas(page)} ${await kept(page, 'contest.vertical')}`);
  await page.click('[data-ws="ragchew"]');
  check('an area without a height of its own has the low default', (await canvas(page)) === 84, String(await canvas(page)));
  await page.click('[data-ws="dx"]');
  check('the default of the DX area is cut to 26% of a short window', Math.abs((await canvas(page)) - 109) <= 1, String(await canvas(page)));
  await page.setViewportSize({ width: 1200, height: 900 });
  check('a taller window has its default back', (await canvas(page)) === 164, String(await canvas(page)));
  check('no page errors', page.errors.length === 0, page.errors.join(' | '));
  await page.context().close();

  // a phone: the picture keeps its share of the screen, the edge is not there; what was set in a wide window does not count
  const phone = await t.open({ width: 390, height: 800, touch: true, storage: { ws: 'contest', 'wf.h.contest.vertical': 400 } });
  check('a phone: 14% of the screen and no edge to drag', Math.abs((await canvas(phone)) - 112) <= 1 && !(await phone.locator('#wf-split').isVisible()), String(await canvas(phone)));
  await phone.context().close();

  // a tablet: a finger has a wider strip, and what the storage holds is brought into the range
  const tablet = await t.open({ width: 1024, height: 768, touch: true, storage: { ws: 'contest', 'wf.h.contest.vertical': 5000, 'wf.h.dx.vertical': 'x' } });
  const strip = await tablet.locator('#wf-split').boundingBox();
  check('a finger screen: the strip is 16 px high; a height out of the range is brought into it', strip.height === 16 && (await canvas(tablet)) === 374, `${strip.height} ${await canvas(tablet)}`);
  await tablet.click('[data-ws="dx"]');
  check('a value that is no number counts as none', (await canvas(tablet)) === 164, String(await canvas(tablet)));
  check('no page errors (phone, tablet)', phone.errors.concat(tablet.errors).length === 0, phone.errors.concat(tablet.errors).join(' | '));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
