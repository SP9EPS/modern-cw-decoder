// The simplified settings of the page: marking presets, thresholds in Advanced, the old page
// storage still loads. usage: node tools/web/test-settings.mjs
import { start } from './harness.mjs';
import { openSettings, closeSettings, openAdvanced, choose } from './ui.mjs';

const t = await start('settings');
const { check } = t;
try {
  const page = await t.open({ width: 1200, height: 700 });
  const add = (text, conf, time) =>
    page.evaluate(([x, c, tm]) => window.__cw.transcript.addChar({ channel: 0, text: x, conf: c, time_s: tm }), [text, conf, time]);
  await add('A', 0.95, 1);
  await add('B', 0.5, 2);
  await add('C', 0.25, 3);
  const row = () => page.evaluate(() => window.__cw.transcript.rows.at(-1).text);
  const classes = () => page.$$eval('#decoded-text .row:last-child .txt span', (els) => els.map((e) => e.className));
  check('the default is the clear preset: grey below 0.6, ? below 0.3', (await row()) === 'AB?' && (await classes()).join() === ',u,q', `${await row()} ${await classes()}`);
  check('the select shows "wyraźne" at first', (await page.inputValue('#marking-select')) === 'strong');
  await openSettings(page, 'text');
  check('the marking choice is in the Wygląd tab', await page.isVisible('#marking-select-seg'));
  check('the thresholds are not visible: they are in Advanced', !(await page.isVisible('#unc-input')));
  await choose(page, '#marking-select', 'soft');
  check('gentle: grey below 0.45 and ? below 0.2, the text already shown follows', (await row()) === 'ABC' && (await classes()).join() === ',,u', `${await row()} ${await classes()}`);
  await choose(page, '#marking-select', 'off');
  check('off: nothing is marked', (await row()) === 'ABC' && (await classes()).join() === ',,', `${await row()} ${await classes()}`);
  await choose(page, '#marking-select', 'strong');
  check('clear again: ? comes back', (await row()) === 'AB?');
  await openAdvanced(page, 'text');
  await page.fill('#unc-input', '0.52');
  await page.dispatchEvent('#unc-input', 'change');
  check('typed thresholds that match no preset are "own thresholds"', (await page.inputValue('#marking-select')) === 'custom');
  check('the typed threshold is used (0.5 is grey below 0.52)', (await classes()).join() === ',u,q', await classes());
  await closeSettings(page);
  // a stored preset survives a reload (the page storage), an old page without the key is "clear"
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await openSettings(page, 'text');
  check('the own thresholds are remembered', (await page.inputValue('#marking-select')) === 'custom' && Number((await page.inputValue('#unc-input')).replace(',', '.')) === 0.52);
  await page.evaluate(() => {
    for (const k of ['marking', 'unc', 'unr', 'altmin', 'altmax']) localStorage.removeItem(`cw.${k}`);
  });
  await page.reload();
  await page.waitForFunction(() => window.__cw && window.__cw.loaded, null, { timeout: 30000 });
  await openSettings(page, 'text');
  check('storage from before the presets loads as the clear preset', (await page.inputValue('#marking-select')) === 'strong' && Number((await page.inputValue('#unc-input')).replace(',', '.')) === 0.6);
  await closeSettings(page);
  check('no page errors', page.errors.length === 0, page.errors.join('|'));
} catch (e) {
  check('test ran to the end', false, String(e.stack || e));
}
await t.finish();
